// Copyright 2026 The KMiri Authors.

package main

// The other way, for the step programs written before `.syz` (`-from-steps`):
// a KMiri step program, as JSON (`[{"nr": 2, "args": [...]}, ...]`, the
// `[[user.step]]` or `[[step]]` tables), becomes a syzkaller program, typed
// with syzkaller's descriptions of the system calls. What syzkaller cannot
// say is dropped and counted: the checks of results (`expect`), of memory
// (`check`), the time the program computes (`run`), and writes to memory
// that no system call reads. A program that needs more fails: results used
// as anything but resources, arithmetic on resources, pointers outside the
// memory the program mapped, unions, and the like.
//
// The memory the program maps (`mmap` with no address) is placed in
// syzkaller's data area, at fixed addresses (MAP_FIXED), in order. Then the
// syzkaller program is lowered again (as `.syz` programs are) and compared
// with the step program: the same system calls with the same arguments
// (addresses moved to the data area), every byte the syzkaller program
// writes is the one the step program has there, and the same loads.

import (
	"encoding/binary"
	"encoding/json"
	"fmt"
	"strconv"
	"strings"

	"github.com/google/syzkaller/prog"
)

// KStep is a step of a KMiri step program.
type KStep struct {
	Nr      *uint64  `json:"nr"`
	Args    []string `json:"args"`
	Name    *string  `json:"name"`
	Expect  any      `json:"expect"`
	Write   *string  `json:"write"`
	Check   *string  `json:"check"`
	Data    *string  `json:"data"`
	Hex     *string  `json:"hex"`
	Mask    *string  `json:"mask"`
	Value   *string  `json:"value"`
	Size    *uint64  `json:"size"`
	Load    *string  `json:"load"`
	Run     *string  `json:"run"`
	Default *string  `json:"default"`
}

// Dropped counts what the syzkaller program leaves out.
type Dropped struct {
	Expect, Check, Run, WriteBytes int
}

const textBase = 0x7f0000000000 // where syzkaller's text format puts the data area

type kval struct {
	kind byte // 'n' number, 'a' address in the data area, 'r' resource
	n    uint64
	r    string
}

type fromSteps struct {
	target  *prog.Target
	env     map[string]kval
	cursor  uint64
	bytes   map[uint64]byte
	res     map[uint64]string // a resource written to memory
	vars    int
	loads   map[uint64]KStep // the loads after the current call
	dropped Dropped
	recs    []callRec
	outLen  uint64 // the length argument after a pointer to an output buffer
}

// callRec is a system call of the step program, for the comparison.
type callRec struct {
	nr     uint64
	vals   []kval
	name   string            // the variable of its result
	mem    map[uint64]byte   // the memory the program wrote, at the call
	res    map[uint64]string // resources the program wrote to memory
	writes map[uint64]byte   // what it wrote since the call before
	loads  map[uint64]string // its copyouts: address to variable
}

func parseNum(s string) (uint64, error) {
	s = strings.TrimSpace(s)
	neg := strings.HasPrefix(s, "-")
	s = strings.TrimPrefix(strings.TrimPrefix(s, "-"), "+")
	var v uint64
	var err error
	switch {
	case strings.HasPrefix(s, "0x"):
		v, err = strconv.ParseUint(s[2:], 16, 64)
	case strings.HasPrefix(s, "0o"):
		v, err = strconv.ParseUint(s[2:], 8, 64)
	default:
		v, err = strconv.ParseUint(s, 10, 64)
	}
	if neg {
		v = -v
	}
	return v, err
}

func (f *fromSteps) eval(expr string) (kval, error) {
	expr = strings.TrimSpace(expr)
	if !strings.HasPrefix(expr, "$") {
		n, err := parseNum(expr)
		return kval{kind: 'n', n: n}, err
	}
	name, off := expr[1:], uint64(0)
	if i := strings.IndexAny(name, "+-"); i >= 0 {
		o, err := parseNum(name[i:])
		if err != nil {
			return kval{}, err
		}
		name, off = name[:i], o
	}
	v, ok := f.env[name]
	if !ok {
		return kval{}, fmt.Errorf("unsupported: `$%v`, which is not a result that syzkaller has", name)
	}
	if off != 0 {
		if v.kind != 'a' {
			return kval{}, fmt.Errorf("unsupported: arithmetic on the result `$%v`", name)
		}
		v.n += off
	}
	return v, nil
}

// phys is the address of a value in the data area.
func (f *fromSteps) phys(v kval) (uint64, bool) {
	return v.n, v.kind == 'a'
}

func (f *fromSteps) text(addr uint64) uint64 { return addr - f.target.DataOffset + textBase }

func (f *fromSteps) read(addr, size uint64, be bool) uint64 {
	var buf [8]byte
	for k := uint64(0); k < size; k++ {
		buf[k] = f.bytes[addr+k]
	}
	if be {
		var v uint64
		for k := uint64(0); k < size; k++ {
			v = v<<8 | uint64(buf[k])
		}
		return v
	}
	return binary.LittleEndian.Uint64(buf[:])
}

// run is the bytes written from addr on, without a gap.
func (f *fromSteps) run(addr uint64) []byte {
	var out []byte
	for {
		b, ok := f.bytes[addr+uint64(len(out))]
		if !ok {
			return out
		}
		out = append(out, b)
	}
}

func (f *fromSteps) arg(t prog.Type, v kval, size uint64) (string, error) {
	switch t := t.(type) {
	case *prog.ResourceType:
		switch v.kind {
		case 'r':
			return v.r, nil
		case 'n':
			return fmt.Sprintf("%#x", v.n), nil
		}
		return "", fmt.Errorf("unsupported: an address as the resource %v", t.Name())
	case *prog.PtrType:
		if v.kind == 'n' && v.n == 0 {
			return "0x0", nil
		}
		addr, ok := f.phys(v)
		if !ok {
			return "", fmt.Errorf("unsupported: the pointer %#x outside the memory the program mapped", v.n)
		}
		f.outLen = size
		inner, err := f.pointee(t.Elem, t.ElemDir, addr)
		f.outLen = 0
		if err != nil {
			return "", err
		}
		return fmt.Sprintf("&(%#x)=%v", f.text(addr), inner), nil
	case *prog.VmaType:
		if v.kind == 'n' && v.n == 0 {
			return "0x0", nil
		}
		addr, ok := f.phys(v)
		if !ok {
			return "", fmt.Errorf("unsupported: the address %#x outside the memory the program mapped", v.n)
		}
		if size == 0 {
			size = f.target.PageSize
		}
		return fmt.Sprintf("&(%#x/%#x)=nil", f.text(addr), size), nil
	}
	if v.kind == 'r' {
		return "", fmt.Errorf("unsupported: the result %v as a %v, not a resource", v.r, t.Name())
	}
	return fmt.Sprintf("%#x", v.n), nil
}

func (f *fromSteps) pointee(t prog.Type, dir prog.Dir, addr uint64) (string, error) {
	switch t := t.(type) {
	case *prog.BufferType:
		if dir == prog.DirOut {
			n := f.outLen
			if n > 0x10000 {
				n = 0
			}
			return fmt.Sprintf(`""/%v`, n), nil
		}
		data := f.run(addr)
		if t.Kind == prog.BufferString || t.Kind == prog.BufferFilename {
			for k, b := range data {
				if b == 0 {
					data = data[:k+1]
					break
				}
			}
		}
		return quoteData(data), nil
	case *prog.StructType:
		var parts []string
		off := uint64(0)
		for _, field := range t.Fields {
			ft := field.Type
			if ft.Varlen() {
				return "", fmt.Errorf("unsupported: the field %v of variable size in %v", field.Name, t.Name())
			}
			if !prog.IsPad(ft) {
				s, err := f.pointee(ft, field.Dir(dir), addr+off)
				if err != nil {
					return "", err
				}
				parts = append(parts, s)
			}
			off += ft.Size()
		}
		return "{" + strings.Join(parts, ", ") + "}", nil
	case *prog.ArrayType:
		if t.Elem.Varlen() {
			return "", fmt.Errorf("unsupported: an array of %v, of variable size", t.Elem.Name())
		}
		n := uint64(len(f.run(addr))) / t.Elem.Size()
		if t.Kind == prog.ArrayRangeLen && t.RangeBegin == t.RangeEnd {
			n = t.RangeBegin
		}
		var parts []string
		for k := uint64(0); k < n; k++ {
			s, err := f.pointee(t.Elem, dir, addr+k*t.Elem.Size())
			if err != nil {
				return "", err
			}
			parts = append(parts, s)
		}
		return "[" + strings.Join(parts, ", ") + "]", nil
	case *prog.ResourceType:
		if l, ok := f.loads[addr]; ok && *l.Size == t.Size() {
			name := f.newVar(*l.Name)
			delete(f.loads, addr)
			init := f.read(addr, t.Size(), false)
			if dir == prog.DirOut {
				init = t.Default()
			}
			return fmt.Sprintf("<%v=>%#x", name, init), nil
		}
		if dir == prog.DirOut {
			return fmt.Sprintf("%#x", t.Default()), nil
		}
		if r, ok := f.res[addr]; ok {
			return r, nil
		}
		return fmt.Sprintf("%#x", f.read(addr, t.Size(), false)), nil
	case *prog.PtrType:
		v := f.read(addr, 8, false)
		if v == 0 {
			return "0x0", nil
		}
		if v < f.target.DataOffset || v >= f.target.DataOffset+f.target.NumPages*f.target.PageSize {
			return "", fmt.Errorf("unsupported: the pointer %#x in memory, outside the memory the program mapped", v)
		}
		inner, err := f.pointee(t.Elem, t.ElemDir, v)
		if err != nil {
			return "", err
		}
		return fmt.Sprintf("&(%#x)=%v", f.text(v), inner), nil
	case *prog.UnionType:
		// The first option whose constants are in memory.
		for _, field := range t.Fields {
			loads := map[uint64]KStep{}
			for a, l := range f.loads {
				loads[a] = l
			}
			vars := f.vars
			s, err := f.pointee(field.Type, field.Dir(dir), addr)
			if err == nil && f.constsHold(field.Type, addr) {
				return "@" + field.Name + "=" + s, nil
			}
			f.loads, f.vars = loads, vars
		}
		return "", fmt.Errorf("unsupported: the union %v, none of whose options fits the memory", t.Name())
	}
	if t.IsBitfield() {
		return "", fmt.Errorf("unsupported: the bitfield %v", t.Name())
	}
	if dir == prog.DirOut {
		return "0x0", nil
	}
	return fmt.Sprintf("%#x", f.read(addr, t.Size(), t.Format() == prog.FormatBigEndian)), nil
}

// constsHold tells whether the constants of t (at its start) are in memory.
func (f *fromSteps) constsHold(t prog.Type, addr uint64) bool {
	switch t := t.(type) {
	case *prog.ConstType:
		return !t.IsBitfield() && f.read(addr, t.Size(), t.Format() == prog.FormatBigEndian) == t.Val
	case *prog.StructType:
		off := uint64(0)
		for _, field := range t.Fields {
			if field.Type.Varlen() {
				return true
			}
			if !prog.IsPad(field.Type) && !f.constsHold(field.Type, addr+off) {
				return false
			}
			off += field.Type.Size()
		}
	}
	return true
}

func (f *fromSteps) newVar(name string) string {
	v := fmt.Sprintf("r%v", f.vars)
	f.vars++
	f.env[name] = kval{kind: 'r', r: v}
	return v
}

func (f *fromSteps) syscall(nr uint64) (*prog.Syscall, error) {
	var found *prog.Syscall
	for _, c := range f.target.Syscalls {
		if c.NR == nr && !strings.HasPrefix(c.CallName, "syz_") && c.Attrs.Disabled == false {
			if c.Name == c.CallName {
				return c, nil
			}
			if found == nil {
				found = c
			}
		}
	}
	if found == nil {
		return nil, fmt.Errorf("unsupported: the system call %v, which syzkaller does not describe", nr)
	}
	return found, nil
}

// FromSteps converts a step program (JSON) to a syzkaller program.
func FromSteps(data []byte) (string, Dropped, error) {
	var steps []KStep
	if err := json.Unmarshal(data, &steps); err != nil {
		return "", Dropped{}, err
	}
	target, err := Target()
	if err != nil {
		return "", Dropped{}, err
	}
	f := &fromSteps{target: target, env: map[string]kval{}, bytes: map[uint64]byte{}, res: map[uint64]string{}}
	// The results that steps use, but for their checks.
	used := map[string]bool{}
	for _, s := range steps {
		exprs := append([]string{}, s.Args...)
		for _, e := range []*string{s.Write, s.Value, s.Load} {
			if e != nil {
				exprs = append(exprs, *e)
			}
		}
		for _, e := range exprs {
			if strings.HasPrefix(strings.TrimSpace(e), "$") {
				name := strings.TrimSpace(e)[1:]
				if i := strings.IndexAny(name, "+-"); i >= 0 {
					name = name[:i]
				}
				used[name] = true
			}
		}
	}
	for i := range steps {
		if steps[i].Name != nil && !used[*steps[i].Name] {
			if steps[i].Load != nil {
				steps[i].Load = nil
				steps[i].Check = new(string) // a load for a check only
			}
			steps[i].Name = nil
		}
	}
	var lines []string
	written := map[uint64]bool{} // written by the step program since the call before
	var calls []int             // the index of each system call step
	for i, s := range steps {
		if s.Expect != nil {
			f.dropped.Expect++
		}
		switch {
		case s.Run != nil:
			f.dropped.Run++
		case s.Check != nil:
			f.dropped.Check++
		case s.Write != nil:
			v, err := f.eval(*s.Write)
			if err != nil {
				return "", f.dropped, fmt.Errorf("step %v: %v", i, err)
			}
			addr, ok := f.phys(v)
			if !ok {
				return "", f.dropped, fmt.Errorf("step %v: unsupported: a write outside the memory the program mapped", i)
			}
			var data []byte
			switch {
			case s.Value != nil:
				val, err := f.eval(*s.Value)
				if err != nil {
					return "", f.dropped, fmt.Errorf("step %v: %v", i, err)
				}
				if val.kind == 'r' {
					f.res[addr] = val.r
					for k := uint64(0); k < *s.Size; k++ {
						delete(f.bytes, addr+k)
					}
					continue
				}
				data = make([]byte, 8)
				binary.LittleEndian.PutUint64(data, val.n)
				data = data[:*s.Size]
			case s.Hex != nil:
				h := strings.Join(strings.Fields(*s.Hex), "")
				for k := 0; k+1 < len(h); k += 2 {
					b, _ := strconv.ParseUint(h[k:k+2], 16, 8)
					data = append(data, byte(b))
				}
			case s.Data != nil:
				data = []byte(*s.Data)
			}
			for k, b := range data {
				f.bytes[addr+uint64(k)] = b
				written[addr+uint64(k)] = true
				delete(f.res, addr+uint64(k))
			}
		case s.Load != nil:
			// Taken by the system call before it (below).
		case s.Nr != nil:
			calls = append(calls, i)
			// The loads after it are copyouts of it.
			f.loads = map[uint64]KStep{}
			for _, l := range steps[i+1:] {
				if l.Nr != nil {
					break
				}
				if l.Load != nil {
					v, err := f.eval(*l.Load)
					if err != nil {
						return "", f.dropped, fmt.Errorf("step %v: %v", i, err)
					}
					f.loads[v.n] = l
				}
			}
			loadAddrs := map[uint64]string{}
			for a, l := range f.loads {
				loadAddrs[a] = *l.Name
			}
			line, err := f.call(s)
			if err != nil {
				return "", f.dropped, fmt.Errorf("step %v: %v", i, err)
			}
			rec := &f.recs[len(f.recs)-1]
			rec.writes, rec.loads = map[uint64]byte{}, map[uint64]string{}
			for a := range written {
				rec.writes[a] = f.bytes[a]
			}
			for a, n := range loadAddrs {
				rec.loads[a] = f.env[n].r
			}
			if len(f.loads) != 0 {
				return "", f.dropped, fmt.Errorf("step %v: unsupported: a load from memory that is no resource the call returns", i)
			}
			lines = append(lines, line)
			written = map[uint64]bool{}
		default:
			return "", f.dropped, fmt.Errorf("step %v: unknown step", i)
		}
	}
	text := strings.Join(lines, "\n") + "\n"
	if err := f.check(text); err != nil {
		return text, f.dropped, fmt.Errorf("the syzkaller program differs from the steps: %v", err)
	}
	return text, f.dropped, nil
}

// check lowers the syzkaller program again and compares it with the steps.
func (f *fromSteps) check(text string) error {
	p, err := f.target.Deserialize([]byte(text), prog.StrictUnsafe)
	if err != nil {
		return err
	}
	gen, err := Lower(f.target, p)
	if err != nil {
		return err
	}
	prologue := len(f.target.MakeDataMmap())
	vars := map[string]string{} // $rN of the lowered program -> variable of the text
	genBytes := map[uint64]byte{}
	var pending []Step
	calls := 0
	var last *callRec
	for _, s := range gen {
		switch {
		case s.Nr < 0 && s.Write != "":
			pending = append(pending, s)
			continue
		case s.Nr < 0:
			addr, _ := parseNum(s.Load)
			if last == nil || last.loads[addr] == "" {
				return fmt.Errorf("a load at %#x that the steps do not have", addr)
			}
			vars["$"+s.Name] = last.loads[addr]
			continue
		}
		idx := calls - prologue
		calls++
		if idx < 0 || idx == len(f.recs) {
			continue // the data area and the exit at the end
		}
		if idx > len(f.recs) {
			return fmt.Errorf("more system calls than the steps")
		}
		rec := &f.recs[idx]
		last = rec
		for _, w := range pending {
			addr, _ := parseNum(w.Write)
			if w.Value != "" {
				if rec.res[addr] != vars[w.Value] {
					return fmt.Errorf("call %v: writes %v at %#x, the steps %q", idx, w.Value, addr, rec.res[addr])
				}
				continue
			}
			for k := 0; k+1 < len(w.Hex); k += 2 {
				b, _ := strconv.ParseUint(w.Hex[k:k+2], 16, 8)
				a := addr + uint64(k/2)
				if rec.mem[a] != byte(b) {
					return fmt.Errorf("call %v: writes %#x at %#x, where the steps have %#x", idx, b, a, rec.mem[a])
				}
				genBytes[a] = byte(b)
			}
		}
		pending = nil
		for a, b := range rec.writes {
			if genBytes[a] != b {
				f.dropped.WriteBytes++
			}
		}
		if uint64(s.Nr) != rec.nr {
			return fmt.Errorf("call %v: system call %v, the steps %v", idx, s.Nr, rec.nr)
		}
		for k, v := range rec.vals {
			got := "0x0"
			if k < len(s.Args) {
				got = s.Args[k]
			}
			if strings.HasPrefix(got, "$") {
				if v.kind != 'r' || vars[got] != v.r {
					return fmt.Errorf("call %v: argument %v is %v, the steps %+v", idx, k, got, v)
				}
				continue
			}
			n, _ := parseNum(got)
			if v.kind == 'r' || n != v.n {
				return fmt.Errorf("call %v: argument %v is %v, the steps %+v", idx, k, got, v)
			}
		}
		for k := len(rec.vals); k < len(s.Args); k++ {
			if s.Args[k] != "0x0" {
				return fmt.Errorf("call %v: argument %v is %v, the steps none", idx, k, s.Args[k])
			}
		}
		if s.Name != "" {
			vars["$"+s.Name] = rec.name
		}
	}
	if calls-prologue != len(f.recs)+1 {
		return fmt.Errorf("%v system calls, the steps %v", calls-prologue, len(f.recs))
	}
	return nil
}

func (f *fromSteps) call(s KStep) (string, error) {
	nr := *s.Nr
	meta, err := f.syscall(nr)
	if err != nil {
		return "", err
	}
	if len(s.Args) > len(meta.Args) {
		for _, a := range s.Args[len(meta.Args):] {
			if v, err := f.eval(a); err != nil || v.kind != 'n' || v.n != 0 {
				return "", fmt.Errorf("unsupported: %v arguments to %v, which has %v", len(s.Args), meta.Name, len(meta.Args))
			}
		}
	}
	vals := make([]kval, len(meta.Args))
	for k := range vals {
		vals[k] = kval{kind: 'n'}
		if k < len(s.Args) {
			if vals[k], err = f.eval(s.Args[k]); err != nil {
				return "", err
			}
		}
	}
	// Memory the program maps, at no address: in the data area.
	isMmap := meta.CallName == "mmap"
	var name string
	if isMmap && vals[0].kind == 'n' && vals[0].n == 0 && s.Name != nil {
		size := (vals[1].n + f.target.PageSize - 1) &^ (f.target.PageSize - 1)
		if f.cursor+size > f.target.NumPages*f.target.PageSize {
			return "", fmt.Errorf("unsupported: more memory than syzkaller's data area")
		}
		vals[0] = kval{kind: 'a', n: f.target.DataOffset + f.cursor}
		vals[3].n |= f.target.GetConst("MAP_FIXED")
		f.cursor += size
		f.env[*s.Name] = vals[0]
	} else if s.Name != nil {
		if _, ok := meta.Ret.(*prog.ResourceType); !ok {
			return "", fmt.Errorf("unsupported: the result of %v, which is no resource", meta.Name)
		}
		name = *s.Name
	}
	var args []string
	for k, field := range meta.Args {
		size := uint64(0)
		if k+1 < len(vals) && vals[k+1].kind == 'n' {
			size = vals[k+1].n
		}
		a, err := f.arg(field.Type, vals[k], size)
		if err != nil {
			return "", fmt.Errorf("%v: argument %v: %v", meta.Name, k, err)
		}
		args = append(args, a)
	}
	line := fmt.Sprintf("%v(%v)", meta.Name, strings.Join(args, ", "))
	rec := callRec{nr: nr, vals: vals, mem: map[uint64]byte{}, res: map[uint64]string{}}
	for a, b := range f.bytes {
		rec.mem[a] = b
	}
	for a, r := range f.res {
		rec.res[a] = r
	}
	if name != "" {
		rec.name = f.newVar(name)
		line = rec.name + " = " + line
	}
	f.recs = append(f.recs, rec)
	return line, nil
}

// quoteData is data in syzkaller's text format: text in single quotes, other
// bytes in hex.
func quoteData(data []byte) string {
	var b strings.Builder
	for _, c := range data {
		switch {
		case c == 0:
			b.WriteString(`\x00`)
		case c == '\n':
			b.WriteString(`\n`)
		case c == '\'' || c == '\\':
			b.WriteByte('\\')
			b.WriteByte(c)
		case c >= 0x20 && c < 0x7f:
			b.WriteByte(c)
		default:
			return fmt.Sprintf("\"%x\"", data)
		}
	}
	return "'" + b.String() + "'"
}
