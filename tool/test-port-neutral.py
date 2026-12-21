#!/usr/bin/env python3
"""Self-test of tool/port-neutral.py on a small made-up kernel."""
import subprocess
import sys
import tempfile
from pathlib import Path

TOOL = Path(__file__).resolve().parent / "port-neutral.py"
CONFIG = """
[kernel.k]
path = "unused"
layer = ["arch/miri/*", "chips/kmiri/*"]
outside = ["tools/*"]
native = ["arch/*/*", "chips/*"]
[[name]]
group = "register"
names = "rax cr[03] fs_base *rflags* a7 cs$ user_ss$"
[[name]]
group = "irq-timer"
names = "*apic* plic"
[[name]]
group = "arch"
names = "x86 x64 riscv*"
"""
CLEAN = """// Natively this reads CR3 and programs the APIC.
/* nested /* rax */ still a comment: rax */
#[path = "time.rs"]
mod time;
pub fn wait<'a>(x: &'a str) -> [usize; 6] {
    let [nr, a0, a1] = [0x64, 1, 2]; // applicable, duplicate, explicit
    let quote = '"'; let s = r#"a "quoted" // no comment"#;
}
"""


def run(files, allow="", *args):
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        tree = d / "tree"
        for name, text in files.items():
            (tree / name).parent.mkdir(parents=True, exist_ok=True)
            (tree / name).write_text(text, encoding="utf-8")
        subprocess.run(["git", "init", "-q", str(tree)], check=True)
        (d / "c.toml").write_text(CONFIG + allow, encoding="utf-8")
        r = subprocess.run([sys.executable, str(TOOL), "--config", str(d / "c.toml"), "--tree", f"k={tree}", "--list", *args],
                           capture_output=True, encoding="utf-8")
    assert not r.stderr, r.stderr
    out = r.stdout.splitlines()
    return r.returncode, [l for l in out if l.startswith("k ")], [l for l in out if l.startswith("error")], r.stdout


def found(line, layer="arch/miri/a.rs"):
    """The kinds and names reported for one line of code after the clean ones."""
    before = CLEAN if layer.endswith(".rs") else "# rv = { path = \"../../arch/riscv\" }\n"
    rc, sites, errors, out = run({"arch/miri/mod.rs": CLEAN, layer: before + line + "\n"})
    assert rc == (1 if sites or errors else 0), out
    assert not errors, out
    where = f"{layer}:{before.count(chr(10)) + 1}:"
    for s in sites:
        assert where in s, (s, where)
    return sorted(s.split(": ", 1)[1].split(" (")[0] for s in sites)


def main():
    # Nothing in clean code: not in comments, not in parts of other words or numbers.
    assert found("") == []
    # Reuse, in each of its forms. A file of the layer itself is no reuse.
    assert found('#[path = "../x86/tsc.rs"] mod t;') == ["reuse `arch/x86/tsc.rs`"]
    assert found('#[cfg_attr(miri, path = "../x86/tsc.rs")] mod t;') == ["reuse `arch/x86/tsc.rs`"]
    assert found('include!("../x86/apic.rs");') == ["reuse `arch/x86/apic.rs`"]
    assert found('const B: &[u8] = include_bytes!("../x86/a.bin");') == ["reuse `arch/x86/a.bin`"]
    assert found('include!(concat!("../x", "86/a.rs"));') == ["reuse `(computed path)`"]
    assert found('#[path = "../miri/other.rs"] mod t;') == []
    assert found('rv = { path = "../../arch/riscv" }', "chips/kmiri/Cargo.toml") == ["reuse `arch/riscv`"]
    assert found('own = { path = "sub" }', "chips/kmiri/Cargo.toml") == []
    # Assembly.
    assert found('unsafe { asm!("nop") };') == ["asm `asm!`"]
    assert found('use core::arch::global_asm;')[0] == "asm `core::arch`"
    assert found('extern "sysv64" fn f() {}') == ['asm `extern "sysv64"`']
    assert found('extern "C" fn f() {}') == []
    # Names: words of identifiers, of several identifiers, in strings.
    assert found("let x = read_cr3();") == ["register `read_cr3`"]
    assert found("let x = Cr3Flags::empty() | CR3;") == ["register `CR3`", "register `Cr3Flags`"]
    assert found("frame.fs_base = 0; fs.base();") == ["register `fs_base`"]
    assert found("let a = LocalApic::new(user_rflags);") == ["irq-timer `LocalApic`", "register `user_rflags`"]
    assert found('#[cfg(target_arch = "x86_64")]') == ["arch `x86_64`"]
    assert found("ctx.a7 = a5;") == ["register `a7`"]
    # A name that counts only at the end of an identifier.
    assert found("frame.cs = CS | USER_CS;") == ["register `CS`", "register `USER_CS`", "register `cs`"]
    assert found("ClocksourceData { cs_last: 0, cs_user_ss_x: 1 }") == []
    assert found("f(init_user_ss);") == ["register `init_user_ss`"]
    # A file name.
    rc, sites, errors, out = run({"arch/miri/apic.rs": CLEAN})
    assert rc == 1 and len(sites) == 1 and "arch/miri/apic.rs:0: irq-timer `apic.rs`" in sites[0], out
    # Exceptions: with a reason, and only while they match something.
    files = {"arch/miri/a.rs": "impl PortRead for u8 { fn rax() {} }\n"}
    allow = '[[allow]]\nkernel = "k"\npath = "arch/miri/*"\nnames = ["%s"]\nwhy = "%s"\n'
    assert run(files)[0] == 1
    rc, sites, errors, out = run(files, allow % ("rax", "the trait demands it"))
    assert rc == 0 and not sites and "| 1 |" in out, out
    rc, sites, errors, out = run(files, allow % ("rax", ""))
    assert rc == 1 and sites and "no reason" in errors[0], out
    rc, sites, errors, out = run(files, allow % ("rax", "ok") + allow % ("cr3", "ok"))
    assert rc == 1 and not sites and "matches nothing" in errors[0], out
    # A KMiri file in no list, and a layer without files.
    rc, sites, errors, out = run({"arch/miri/a.rs": CLEAN, "drivers/miri_bus.rs": "", "tools/miri.sh": ""})
    assert rc == 1 and len(errors) == 1 and "drivers/miri_bus.rs" in errors[0], out
    rc, sites, errors, out = run({"src/lib.rs": CLEAN})
    assert rc == 1 and "no files" in errors[0], out
    print("ok")


if __name__ == "__main__":
    main()
