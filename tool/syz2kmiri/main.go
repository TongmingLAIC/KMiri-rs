// Copyright 2026 The KMiri Authors.
//
// Command syz2kmiri converts a syzkaller program for linux/amd64, in
// syzkaller's text format, to the steps of a KMiri user program (`[[step]]`
// tables of TOML, see `src/shims/kmiri_user.rs` of KMiri), and prints them.
//
//	syz2kmiri [-nonstrict] prog.syz > prog.steps.toml
//
// KMiri runs it on the `.syz` file of `[user] program` (the environment
// variable KMIRI_SYZ2KMIRI names it). It parses the program with syzkaller's
// own `prog` package and lowers it as syz-executor runs it: the program
// syzkaller encodes for the executor (`prog.SerializeForExec`), decoded again
// (`Target.DeserializeExec`), is a list of calls, each with the copyins
// before it and the copyouts after it. A copyin is a `write` step, a call a
// system call step, a copyout a `load` step. A result is `$rN`, with the
// default that the executor uses when the call that makes it failed.
//
// As the executor, the program first maps syzkaller's data area
// (`Target.MakeDataMmap`), where its pointers point, and as the C program of
// syz-prog2c, it ends with exit_group(0).
//
// The executor's pseudo-calls (`syz_*`), checksums and the call properties
// (fail_nth, async, rerun) are not supported: syz2kmiri fails on them.
package main

import (
	"encoding/hex"
	"flag"
	"fmt"
	"os"
	"sort"
	"strings"

	"github.com/google/syzkaller/prog"
	_ "github.com/google/syzkaller/sys"
)

func main() {
	nonStrict := flag.Bool("nonstrict", false, "parse the program in syzkaller's non-strict mode, which repairs a malformed program instead of failing")
	prefault := flag.Bool("prefault", false, "touch every page of the data area up to the last address the program uses, after mapping it (for a kernel port that reaches user memory only on pages that are present, as DragonOS's)")
	fromSteps := flag.Bool("from-steps", false, "convert the other way: a step program as JSON to a syzkaller program (see fromsteps.go)")
	flag.Usage = func() {
		fmt.Fprintf(os.Stderr, "usage: syz2kmiri [-nonstrict] prog.syz > prog.steps.toml\n       syz2kmiri -from-steps prog.json > prog.syz\n")
		flag.PrintDefaults()
	}
	flag.Parse()
	if flag.NArg() != 1 {
		flag.Usage()
		os.Exit(2)
	}
	data, err := os.ReadFile(flag.Arg(0))
	if err != nil {
		fail("%v", err)
	}
	if *fromSteps {
		text, dropped, err := FromSteps(data)
		fmt.Fprintf(os.Stderr, "dropped: expect %v, check %v, run %v, written bytes %v\n", dropped.Expect, dropped.Check, dropped.Run, dropped.WriteBytes)
		if err != nil {
			if os.Getenv("SYZ2KMIRI_DEBUG") != "" {
				os.Stdout.WriteString(text)
			}
			fail("%v: %v", flag.Arg(0), err)
		}
		os.Stdout.WriteString(text)
		return
	}
	Prefault = *prefault
	out, err := Convert(data, *nonStrict)
	if err != nil {
		fail("%v: %v", flag.Arg(0), err)
	}
	os.Stdout.Write(out)
}

func fail(format string, args ...any) {
	fmt.Fprintf(os.Stderr, "syz2kmiri: "+format+"\n", args...)
	os.Exit(1)
}

// Target is the target of the programs.
func Target() (*prog.Target, error) {
	return prog.GetTarget("linux", "amd64")
}

// Convert converts a program in syzkaller's text format to steps.
func Convert(data []byte, nonStrict bool) ([]byte, error) {
	target, err := Target()
	if err != nil {
		return nil, err
	}
	mode := prog.StrictUnsafe
	if nonStrict {
		mode = prog.NonStrictUnsafe
	}
	p, err := target.Deserialize(data, mode)
	if err != nil {
		return nil, err
	}
	steps, err := Lower(target, p)
	if err != nil {
		return nil, err
	}
	return Render(target, steps), nil
}

// Prefault: after the data area is mapped, the program writes a zero byte to
// each of its pages up to the last address that it uses (as an argument or a
// copyin or copyout), so that they are present before any system call.
var Prefault bool

// Step is one step of a KMiri user program; empty fields are absent.
type Step struct {
	Comment string
	Nr      int64 // -1: not a system call
	Args    []string
	Name    string
	Default string
	Write   string
	Hex     string
	Value   string
	Load    string
	Size    uint64
}

// Render prints steps as `[[step]]` tables.
func Render(target *prog.Target, steps []Step) []byte {
	var b strings.Builder
	fmt.Fprintf(&b, "# Converted by syz2kmiri from a syzkaller program (linux/amd64).\n")
	fmt.Fprintf(&b, "# syzkaller's data area is at %#x, %#x bytes.\n", target.DataOffset, target.NumPages*target.PageSize)
	for _, s := range steps {
		if s.Comment != "" {
			fmt.Fprintf(&b, "\n# %v\n", s.Comment)
		}
		b.WriteString("[[step]]\n")
		switch {
		case s.Nr >= 0:
			fmt.Fprintf(&b, "nr = %v\nargs = [%v]\n", s.Nr, strings.Join(quote(s.Args), ", "))
		case s.Write != "" && s.Value != "":
			fmt.Fprintf(&b, "write = %q\nvalue = %q\nsize = %v\n", s.Write, s.Value, s.Size)
		case s.Write != "":
			fmt.Fprintf(&b, "write = %q\nhex = %q\n", s.Write, s.Hex)
		case s.Load != "":
			fmt.Fprintf(&b, "load = %q\nsize = %v\n", s.Load, s.Size)
		}
		if s.Name != "" {
			fmt.Fprintf(&b, "name = %q\n", s.Name)
		}
		if s.Default != "" {
			fmt.Fprintf(&b, "default = %q\n", s.Default)
		}
	}
	return []byte(b.String())
}

func quote(args []string) []string {
	var q []string
	for _, a := range args {
		q = append(q, fmt.Sprintf("%q", a))
	}
	return q
}

// Lower lowers a parsed program to steps. It puts the calls that map the
// data area first into p.
func Lower(target *prog.Target, p *prog.Prog) ([]Step, error) {
	texts := callTexts(p)
	for i, c := range p.Calls {
		if strings.HasPrefix(c.Meta.CallName, "syz_") {
			return nil, fmt.Errorf("call %v (%v): unsupported: the pseudo-call %v of syz-executor", i, c.Meta.Name, c.Meta.CallName)
		}
		if c.Props.FailNth != 0 || c.Props.Async || c.Props.Rerun != 0 {
			return nil, fmt.Errorf("call %v (%v): unsupported: the call properties fail_nth, async and rerun", i, c.Meta.Name)
		}
	}
	mmap := target.MakeDataMmap()
	p.Calls = append(mmap, p.Calls...)
	exec, err := p.SerializeForExec()
	if err != nil {
		return nil, err
	}
	ep, err := target.DeserializeExec(exec, nil)
	if err != nil {
		return nil, err
	}
	if len(ep.Calls) != len(p.Calls) {
		return nil, fmt.Errorf("the executor's program has %v calls, not %v", len(ep.Calls), len(p.Calls))
	}
	// The default of each result, which every use of it agrees on.
	defaults := map[uint64]uint64{}
	useResult := func(call int, r prog.ExecArgResult) error {
		if r.DivOp != 0 || r.AddOp != 0 {
			return fmt.Errorf("call %v: unsupported: arithmetic on the result r%v", call, r.Index)
		}
		if r.Format != prog.FormatNative {
			return fmt.Errorf("call %v: unsupported: the result r%v in a format other than the native one", call, r.Index)
		}
		if d, ok := defaults[r.Index]; ok && d != r.Default {
			return fmt.Errorf("call %v: unsupported: uses of r%v with different defaults (%#x, %#x)", call, r.Index, d, r.Default)
		}
		defaults[r.Index] = r.Default
		return nil
	}
	for i, c := range ep.Calls {
		for _, a := range c.Args {
			if r, ok := a.(prog.ExecArgResult); ok {
				if err := useResult(i, r); err != nil {
					return nil, err
				}
			}
		}
		for _, ci := range c.Copyin {
			if r, ok := ci.Arg.(prog.ExecArgResult); ok {
				if err := useResult(i, r); err != nil {
					return nil, err
				}
			}
		}
	}

	var steps []Step
	shadow := map[uint64]byte{}
	for i, c := range ep.Calls {
		text := "the data area of syz-executor"
		if i >= len(mmap) {
			text = texts[i-len(mmap)]
		}
		var err error
		if steps, err = lowerCall(steps, i, c, text, shadow, defaults); err != nil {
			return nil, err
		}
	}
	steps = append(steps, Step{Comment: "The program's end: exit_group(0), as the C program of syz-prog2c.", Nr: 231, Args: []string{"0"}})
	if Prefault {
		steps = prefaultSteps(target, steps)
	}
	return steps, nil
}

// prefaultSteps puts the writes of Prefault after the system call that maps
// the data area.
func prefaultSteps(target *prog.Target, steps []Step) []Step {
	lo, hi := target.DataOffset, target.DataOffset+target.NumPages*target.PageSize
	last := uint64(0)
	use := func(s string) {
		if v, err := parseNum(s); err == nil && v >= lo && v < hi && v > last {
			last = v
		}
	}
	for _, s := range steps {
		for _, a := range s.Args {
			use(a)
		}
		use(s.Write)
		use(s.Load)
	}
	if last == 0 {
		return steps
	}
	var out []Step
	n := 0
	for _, s := range steps {
		out = append(out, s)
		if s.Nr >= 0 {
			n++
			if n == 2 { // the mapping of the data area itself (MakeDataMmap: guard, data, guard)
				for page := lo; page <= last; page += target.PageSize {
					w := Step{Nr: -1, Write: fmt.Sprintf("%#x", page), Hex: "00"}
					if page == lo {
						w.Comment = "Prefault: the pages of the data area that the program uses."
					}
					out = append(out, w)
				}
			}
		}
	}
	return out
}

// callTexts are the calls of p in syzkaller's text format, one a line.
func callTexts(p *prog.Prog) []string {
	var texts []string
	for _, line := range strings.Split(string(p.Serialize()), "\n") {
		if line != "" && !strings.HasPrefix(line, "#") {
			texts = append(texts, line)
		}
	}
	if len(texts) != len(p.Calls) {
		texts = make([]string, len(p.Calls))
		for i, c := range p.Calls {
			texts[i] = c.Meta.Name
		}
	}
	return texts
}

func lowerCall(steps []Step, i int, c prog.ExecCall, text string, shadow map[uint64]byte, defaults map[uint64]uint64) ([]Step, error) {
	comment := text
	add := func(s Step) {
		s.Comment, comment = comment, ""
		steps = append(steps, s)
	}
	// The copyins: the bytes they write, and the results they write.
	bytes := map[uint64]byte{}
	put := func(addr uint64, data []byte) {
		for k, v := range data {
			bytes[addr+uint64(k)] = v
			shadow[addr+uint64(k)] = v
		}
	}
	type result struct {
		addr, size uint64
		r          prog.ExecArgResult
	}
	var results []result
	for _, ci := range c.Copyin {
		switch a := ci.Arg.(type) {
		case prog.ExecArgConst:
			data, err := constBytes(ci.Addr, a, shadow)
			if err != nil {
				return nil, fmt.Errorf("call %v: %v", i, err)
			}
			put(ci.Addr, data)
		case prog.ExecArgData:
			put(ci.Addr, a.Data)
		case prog.ExecArgResult:
			results = append(results, result{ci.Addr, a.Size, a})
		case prog.ExecArgCsum:
			return nil, fmt.Errorf("call %v: unsupported: a checksum", i)
		default:
			return nil, fmt.Errorf("call %v: unknown copyin %#v", i, ci.Arg)
		}
	}
	addrs := make([]uint64, 0, len(bytes))
	for a := range bytes {
		addrs = append(addrs, a)
	}
	sort.Slice(addrs, func(x, y int) bool { return addrs[x] < addrs[y] })
	for k := 0; k < len(addrs); {
		run := []byte{bytes[addrs[k]]}
		start := addrs[k]
		for k++; k < len(addrs) && addrs[k] == start+uint64(len(run)); k++ {
			run = append(run, bytes[addrs[k]])
		}
		add(Step{Nr: -1, Write: fmt.Sprintf("%#x", start), Hex: hex.EncodeToString(run)})
	}
	for _, r := range results {
		add(Step{Nr: -1, Write: fmt.Sprintf("%#x", r.addr), Value: fmt.Sprintf("$r%v", r.r.Index), Size: r.size})
	}
	// The call.
	if len(c.Args) > 6 {
		return nil, fmt.Errorf("call %v: %v arguments, more than six", i, len(c.Args))
	}
	var args []string
	for _, a := range c.Args {
		switch a := a.(type) {
		case prog.ExecArgConst:
			args = append(args, fmt.Sprintf("%#x", a.Value))
		case prog.ExecArgResult:
			args = append(args, fmt.Sprintf("$r%v", a.Index))
		default:
			return nil, fmt.Errorf("call %v: unsupported argument %#v", i, a)
		}
	}
	call := Step{Nr: int64(c.Meta.NR), Args: args}
	if c.Index != prog.ExecNoCopyout {
		call.Name, call.Default = fmt.Sprintf("r%v", c.Index), fmt.Sprintf("%#x", defaults[c.Index])
	}
	add(call)
	// The copyouts, if the call succeeded.
	for _, co := range c.Copyout {
		add(Step{Nr: -1, Load: fmt.Sprintf("%#x", co.Addr), Size: co.Size, Name: fmt.Sprintf("r%v", co.Index), Default: fmt.Sprintf("%#x", defaults[co.Index])})
	}
	return steps, nil
}

// constBytes are the bytes that the executor writes for a constant.
func constBytes(addr uint64, a prog.ExecArgConst, shadow map[uint64]byte) ([]byte, error) {
	switch a.Format {
	case prog.FormatStrDec:
		return append([]byte(fmt.Sprintf("%020d", a.Value)), 0), nil
	case prog.FormatStrHex:
		return append([]byte(fmt.Sprintf("0x%016x", a.Value)), 0), nil
	case prog.FormatStrOct:
		return append([]byte(fmt.Sprintf("%023o", a.Value)), 0), nil
	}
	if a.Size == 0 || a.Size > 8 {
		return nil, fmt.Errorf("a constant of %v bytes", a.Size)
	}
	value := a.Value
	if a.BitfieldLength != 0 {
		if a.Format != prog.FormatNative {
			return nil, fmt.Errorf("unsupported: a bitfield in a format other than the native one")
		}
		// The executor stores the bits into the unit in memory.
		var unit uint64
		for k := uint64(0); k < a.Size; k++ {
			unit |= uint64(shadow[addr+k]) << (8 * k)
		}
		mask := uint64(1)<<a.BitfieldLength - 1
		unit &^= mask << a.BitfieldOffset
		unit |= (value & mask) << a.BitfieldOffset
		value = unit
	}
	data := make([]byte, a.Size)
	for k := range data {
		data[k] = byte(value >> (8 * k))
	}
	if a.Format == prog.FormatBigEndian {
		for x, y := 0, len(data)-1; x < y; x, y = x+1, y-1 {
			data[x], data[y] = data[y], data[x]
		}
	}
	return data, nil
}
