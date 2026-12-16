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
// memory the program mapped, and the like.
//
// syzkaller describes a system call in variants (`ioctl$TIOCGPTPEER`,
// `mount$tmpfs`, ...): a step the plain call cannot say (its result used as a
// resource, a string of a set) takes the variant whose constants and strings
// are those of the step, the most of them; so the result of
// `ioctl(fd, TIOCGPTPEER, ...)` is a resource, as in syzkaller. Should the
// program that comes out not lower to the steps, the first description of each
// call is tried alone.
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
	"os"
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
	target   *prog.Target
	env      map[string]kval
	cursor   uint64
	bytes    map[uint64]byte
	res      map[uint64]string // a resource written to memory
	vars     int
	loads    map[uint64]KStep // the loads after the current call
	dropped  Dropped
	recs     []callRec
	outLen   uint64          // the length argument after a pointer to an output buffer
	variants bool            // the variants of a system call, not only the plain call
	kernel   map[uint64]bool // memory the kernel may have written that the program did not write since
	emit     map[uint64]bool // the memory the syzkaller program writes for the argument at hand
	synced   map[uint64]byte // what the syzkaller program wrote and the kernel did not overwrite
	score    int             // the constants and strings of the variant that the step has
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
	outs   [][3]uint64       // the memory it may write: address, size, only where the program did not write
	emits  map[uint64]bool   // the memory the syzkaller program writes for it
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
	if size > 8 {
		size = 8 // only for values of up to 8 bytes
	}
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
		if s, ok := f.special(v); ok {
			return s, nil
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
		if f.variants && t.ElemDir != prog.DirOut {
			if !f.constsHold(t.Elem, addr) {
				return "", fmt.Errorf("unsupported: the constants of %v are not in memory", t.Elem.Name())
			}
			f.score++
		}
		return fmt.Sprintf("&(%#x)=%v", f.text(addr), inner), nil
	case *prog.VmaType:
		if s, ok := f.special(v); ok {
			return s, nil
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
		if !t.Varlen() {
			// A buffer of fixed size: all of its bytes, those the program
			// did not write zero.
			data = make([]byte, t.Size())
			for k := range data {
				data[k] = f.bytes[addr+uint64(k)]
			}
		}
		if t.Kind == prog.BufferString || t.Kind == prog.BufferFilename {
			for k, b := range data {
				if b == 0 {
					data = data[:k+1]
					break
				}
			}
		}
		if f.variants && t.Kind == prog.BufferString && len(t.Values) != 0 {
			found := false
			for _, v := range t.Values {
				found = found || v == string(data)
			}
			if !found {
				return "", fmt.Errorf("unsupported: the string %q, which is none of %v", data, t.Name())
			}
			f.score++
		}
		if err := f.emitted(addr, uint64(len(data))); err != nil {
			return "", err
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
		if t.Elem.Varlen() || t.Elem.Size() == 0 {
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
		if err := f.emitted(addr, t.Size()); err != nil {
			return "", err
		}
		if r, ok := f.res[addr]; ok {
			return r, nil
		}
		return fmt.Sprintf("%#x", f.read(addr, t.Size(), false)), nil
	case *prog.PtrType:
		if err := f.emitted(addr, 8); err != nil {
			return "", err
		}
		v := f.read(addr, 8, false)
		if s, ok := f.special(kval{kind: 'n', n: v}); ok {
			return s, nil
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
			var emit map[uint64]bool
			if f.emit != nil {
				emit = map[uint64]bool{}
				for a := range f.emit {
					emit[a] = true
				}
			}
			s, err := f.pointee(field.Type, field.Dir(dir), addr)
			if err == nil && f.constsHold(field.Type, addr) {
				return "@" + field.Name + "=" + s, nil
			}
			if os.Getenv("SYZ2KMIRI_DEBUG") != "" {
				fmt.Fprintf(os.Stderr, "  %v@%v: %v (constants hold: %v)\n", t.Name(), field.Name, err, err == nil)
			}
			f.loads, f.vars, f.emit = loads, vars, emit
		}
		return "", fmt.Errorf("unsupported: the union %v, none of whose options fits the memory", t.Name())
	}
	if dir == prog.DirOut {
		return "0x0", nil
	}
	if t.IsBitfield() {
		if t.Format() != prog.FormatNative {
			return "", fmt.Errorf("unsupported: the bitfield %v, not in the native format", t.Name())
		}
		if err := f.emitted(addr-t.UnitOffset(), t.UnitSize()); err != nil {
			return "", err
		}
		return fmt.Sprintf("%#x", f.bitfield(t, addr)), nil
	}
	if err := f.emitted(addr, t.Size()); err != nil {
		return "", err
	}
	return fmt.Sprintf("%#x", f.read(addr, t.Size(), t.Format() == prog.FormatBigEndian)), nil
}

// constsHold tells whether the constants of t (at its start) are in memory.
func (f *fromSteps) constsHold(t prog.Type, addr uint64) bool {
	switch t := t.(type) {
	case *prog.ConstType:
		if t.IsBitfield() {
			return t.Format() == prog.FormatNative && f.bitfield(t, addr) == t.Val
		}
		return f.read(addr, t.Size(), t.Format() == prog.FormatBigEndian) == t.Val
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

// emitted notes that the syzkaller program writes n bytes at addr; they must
// not be bytes the kernel wrote: syzkaller cannot pass those back.
func (f *fromSteps) emitted(addr, n uint64) error {
	for a := addr; a < addr+n; a++ {
		if f.kernel[a] {
			return fmt.Errorf("unsupported: passing back what the kernel wrote at %#x", a)
		}
		if f.emit != nil {
			f.emit[a] = true
		}
	}
	return nil
}

// extent is how much memory a system call reads or writes through the
// pointer argument k: the size of a fixed type, else the length argument
// that describes it, else, for a string, what the program wrote, else 0
// (not known).
func extent(meta *prog.Syscall, vals []kval, k int, t *prog.PtrType, data uint64) uint64 {
	if meta.CallName == "ioctl" && k == 2 {
		// The size the command says (_IOC_SIZE), whatever the variant:
		// ioctl numbers are not unique.
		if vals[1].kind == 'n' {
			return vals[1].n >> 16 & 0x3fff
		}
		return 0
	}
	if !t.Elem.Varlen() {
		return t.Elem.Size()
	}
	for j, field := range meta.Args {
		l, ok := field.Type.(*prog.LenType)
		if !ok || len(l.Path) != 1 || l.Path[0] != meta.Args[k].Name || vals[j].kind != 'n' {
			continue
		}
		unit := uint64(1)
		if l.BitSize != 0 {
			unit = l.BitSize / 8
		} else if a, ok := t.Elem.(*prog.ArrayType); ok && !a.Elem.Varlen() {
			unit = a.Elem.Size()
		}
		if n := vals[j].n * unit; n <= 0x10000 {
			return n
		}
		return 0
	}
	if b, ok := t.Elem.(*prog.BufferType); ok && (b.Kind == prog.BufferString || b.Kind == prog.BufferFilename) {
		return data
	}
	return 0
}

// bitfield is the value of the bitfield t of the field at addr.
func (f *fromSteps) bitfield(t prog.Type, addr uint64) uint64 {
	unit := f.read(addr-t.UnitOffset(), t.UnitSize(), false)
	return unit >> t.BitfieldOffset() & (1<<t.BitfieldLength() - 1)
}

// special is a pointer that is one of syzkaller's special pointers (NULL,
// -1, ...), as the text format writes it: the negated index.
func (f *fromSteps) special(v kval) (string, bool) {
	if v.kind != 'n' {
		return "", false
	}
	for k, p := range f.target.SpecialPointers {
		if p == v.n {
			return fmt.Sprintf("%#x", -uint64(k)), true
		}
	}
	return "", false
}

func (f *fromSteps) newVar(name string) string {
	v := fmt.Sprintf("r%v", f.vars)
	f.vars++
	f.env[name] = kval{kind: 'r', r: v}
	return v
}

// syscalls are the descriptions of system call nr to try: with variants, all
// of them, the plain call first; else the plain call (or the first variant).
func (f *fromSteps) syscalls(nr uint64) ([]*prog.Syscall, error) {
	var plain, other []*prog.Syscall
	for _, c := range f.target.Syscalls {
		if c.NR == nr && !strings.HasPrefix(c.CallName, "syz_") && c.Attrs.Disabled == false {
			if c.Name == c.CallName {
				plain = append(plain, c)
			} else {
				other = append(other, c)
			}
		}
	}
	all := append(plain, other...)
	if len(all) == 0 {
		return nil, fmt.Errorf("unsupported: the system call %v, which syzkaller does not describe", nr)
	}
	if !f.variants {
		return all[:1], nil
	}
	return all, nil
}

// FromSteps converts a step program (JSON) to a syzkaller program.
func FromSteps(data []byte) (string, Dropped, error) {
	text, dropped, err := fromStepsWith(data, true)
	if err == nil {
		return text, dropped, nil
	}
	if text2, dropped2, err2 := fromStepsWith(data, false); err2 == nil {
		return text2, dropped2, nil
	}
	return text, dropped, err
}

func fromStepsWith(data []byte, variants bool) (string, Dropped, error) {
	var steps []KStep
	if err := json.Unmarshal(data, &steps); err != nil {
		return "", Dropped{}, err
	}
	target, err := Target()
	if err != nil {
		return "", Dropped{}, err
	}
	f := &fromSteps{target: target, env: map[string]kval{}, bytes: map[uint64]byte{}, res: map[uint64]string{}, variants: variants,
		kernel: map[uint64]bool{}, synced: map[uint64]byte{}}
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
	var calls []int              // the index of each system call step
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
						delete(f.kernel, addr+k)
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
				delete(f.kernel, addr+uint64(k))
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
	metas, err := f.syscalls(*s.Nr)
	if err != nil {
		return "", err
	}
	// The plain call if it can say the step, else the variant that fits the
	// step with the most constants and strings.
	type state struct {
		env   map[string]kval
		loads map[uint64]KStep
		vars  int
		cur   uint64
	}
	save := func() state {
		st := state{map[string]kval{}, map[uint64]KStep{}, f.vars, f.cursor}
		for k, v := range f.env {
			st.env[k] = v
		}
		for k, v := range f.loads {
			st.loads[k] = v
		}
		return st
	}
	restore := func(st state) {
		f.env, f.loads, f.vars, f.cursor = st.env, st.loads, st.vars, st.cur
	}
	start := save()
	var best *state
	var bestLine string
	var bestRec callRec
	bestScore, bestErr := -1, error(nil)
	for k, meta := range metas {
		if k == 1 && best != nil && metas[0].Name == metas[0].CallName {
			break // the plain call says the step
		}
		restore(start)
		start = save()
		f.score = 0
		line, rec, err := f.callAs(s, meta)
		if err == nil && len(f.loads) != 0 {
			err = fmt.Errorf("unsupported: a load from memory that is no resource the call returns")
		}
		if err != nil {
			// The error to tell: of a description whose constants fit.
			if bestErr == nil || strings.Contains(bestErr.Error(), " is not 0x") {
				bestErr = err
			}
			if os.Getenv("SYZ2KMIRI_DEBUG") != "" {
				fmt.Fprintf(os.Stderr, "%v: %v\n", meta.Name, err)
			}
			continue
		}
		if f.score > bestScore {
			st := save()
			best, bestLine, bestRec, bestScore = &st, line, rec, f.score
		}
	}
	if best == nil {
		restore(start)
		return "", bestErr
	}
	restore(*best)
	bestRec.mem, bestRec.res = map[uint64]byte{}, map[uint64]string{}
	for a, b := range f.bytes {
		bestRec.mem[a] = b
	}
	for a, r := range f.res {
		bestRec.res[a] = r
	}
	f.recs = append(f.recs, bestRec)
	for e := range bestRec.emits {
		if b, ok := f.bytes[e]; ok {
			f.synced[e] = b
		}
	}
	// What the kernel may write, the program's values gone.
	for _, o := range bestRec.outs {
		for a := o[0]; a < o[0]+o[1]; a++ {
			if _, ok := f.bytes[a]; o[2] == 1 && (ok || f.res[a] != "") {
				continue
			}
			delete(f.bytes, a)
			delete(f.res, a)
			delete(f.synced, a)
			f.kernel[a] = true
		}
	}
	return bestLine, nil
}

func (f *fromSteps) callAs(s KStep, meta *prog.Syscall) (string, callRec, error) {
	nr := *s.Nr
	if len(s.Args) > len(meta.Args) {
		for _, a := range s.Args[len(meta.Args):] {
			if v, err := f.eval(a); err != nil || v.kind != 'n' || v.n != 0 {
				return "", callRec{}, fmt.Errorf("unsupported: %v arguments to %v, which has %v", len(s.Args), meta.Name, len(meta.Args))
			}
		}
	}
	vals := make([]kval, len(meta.Args))
	var err error
	for k := range vals {
		vals[k] = kval{kind: 'n'}
		if k < len(s.Args) {
			if vals[k], err = f.eval(s.Args[k]); err != nil {
				return "", callRec{}, err
			}
		}
		if c, ok := meta.Args[k].Type.(*prog.ConstType); ok && f.variants {
			if vals[k].kind != 'n' || vals[k].n != c.Val {
				return "", callRec{}, fmt.Errorf("unsupported: argument %v of %v is not %#x", k, meta.Name, c.Val)
			}
			f.score++
		}
	}
	// Memory the program maps, at no address: in the data area.
	isMmap := meta.CallName == "mmap"
	var name string
	if isMmap && vals[0].kind == 'n' && vals[0].n == 0 && s.Name != nil {
		size := (vals[1].n + f.target.PageSize - 1) &^ (f.target.PageSize - 1)
		if f.cursor+size > f.target.NumPages*f.target.PageSize {
			return "", callRec{}, fmt.Errorf("unsupported: more memory than syzkaller's data area")
		}
		vals[0] = kval{kind: 'a', n: f.target.DataOffset + f.cursor}
		vals[3].n |= f.target.GetConst("MAP_FIXED")
		f.cursor += size
		f.env[*s.Name] = vals[0]
	} else if s.Name != nil {
		if _, ok := meta.Ret.(*prog.ResourceType); !ok {
			return "", callRec{}, fmt.Errorf("unsupported: the result of %v, which is no resource", meta.Name)
		}
		name = *s.Name
	}
	var args []string
	var outs [][3]uint64
	emits := map[uint64]bool{}
	var reads [][3]uint64 // what the call reads: address, size, argument
	for k, field := range meta.Args {
		size := uint64(0)
		if k+1 < len(vals) && vals[k+1].kind == 'n' {
			size = vals[k+1].n
		}
		pt, isPtr := field.Type.(*prog.PtrType)
		isPtr = isPtr && vals[k].kind == 'a'
		isIoctl := meta.CallName == "ioctl" && k == 2
		if isPtr {
			f.emit = map[uint64]bool{}
		}
		a, err := f.arg(field.Type, vals[k], size)
		emit := f.emit
		f.emit = nil
		if err != nil {
			return "", callRec{}, fmt.Errorf("%v: argument %v: %v", meta.Name, k, err)
		}
		if isPtr {
			addr := vals[k].n
			data := uint64(0)
			for e := range emit {
				if e >= addr && e-addr+1 > data {
					data = e - addr + 1
				}
			}
			n := extent(meta, vals, k, pt, data)
			if pt.ElemDir != prog.DirOut || isIoctl {
				// The memory the call reads (checked below): not known how
				// much, what syzkaller writes, or for an ioctl a page.
				m := n
				if m == 0 && isIoctl {
					m = f.target.PageSize
				} else if m == 0 {
					m = data
				}
				reads = append(reads, [3]uint64{addr, m, uint64(k)})
			}
			for e := range emit {
				emits[e] = true
			}
			// The kernel may write there: so says the type, and so may an
			// ioctl, whatever the variant says.
			switch {
			case (pt.ElemDir != prog.DirIn || isIoctl) && n != 0:
				outs = append(outs, [3]uint64{addr, n, 0})
			case isIoctl:
				outs = append(outs, [3]uint64{addr, f.target.PageSize, 1}) // only where the program did not write
			}
		}
		args = append(args, a)
	}
	// What the step program wrote, in the memory the call reads, the
	// syzkaller program must have there too: it writes it for the call, or
	// wrote it before (and the kernel did not write there since), or it is
	// zero, as the memory was.
	for _, r := range reads {
		for w, b := range f.bytes {
			if w < r[0] || w >= r[0]+r[1] || emits[w] {
				continue
			}
			if v, ok := f.synced[w]; v != b || (!ok && b != 0) {
				return "", callRec{}, fmt.Errorf("%v: argument %v: unsupported: the steps wrote %#x at %#x, which the call reads and the syzkaller program cannot write", meta.Name, r[2], b, w)
			}
		}
	}
	line := fmt.Sprintf("%v(%v)", meta.Name, strings.Join(args, ", "))
	rec := callRec{nr: nr, vals: vals, outs: outs, emits: emits}
	if name != "" {
		rec.name = f.newVar(name)
		line = rec.name + " = " + line
	}
	return line, rec, nil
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
