#!/usr/bin/env python3
"""Self-test of tool/port-audit.py on a small made-up kernel."""
import os
import subprocess
import sys
import tempfile
from pathlib import Path

TOOL = Path(__file__).resolve().parent / "port-audit.py"
CONFIG = """
[kernel.k]
path = "%s"
base = "%s"
crates = ["kport", "kport_chip"]
groups = [["*.md", "docs"], ["arch/kmiri/*", "arch"], [["tests/*", "boards/kmiri/tests/*"], "tests"], ["boards/kmiri/*", "entry"], ["build/*", "build"]]
[[rule]]
kernel = "k"
path = "src/hooks.rs"
class = "hook"
id = "K-hooks"
why = "the switch"
[[plain]]
kernel = "k"
path = "src/alloc.rs"
why = "calls the hooks"
"""
PORT = {
    "arch/kmiri/hooks.rs": "fn kern_miri_pool_born();\n",
    "boards/kmiri/main.rs": "fn main() { miri_asm!(\"power.off\") }\n",
    "docs/port.md": "`kern_miri_pool_born`\n",
    "src/hooks.rs": "#[cfg(miri)]\nuse crate::arch::hooks::*;\n",
    "src/alloc.rs": "fn alloc() { hooks::block_created(); }\n",
}


def git(tree, *args):
    r = subprocess.run(["git", "-C", str(tree), "-c", "user.name=t", "-c", "user.email=t@example.com",
                        "-c", "core.autocrlf=false", *args], check=True, capture_output=True, encoding="utf-8")
    return r.stdout.strip()


def write(tree, files):
    for name, text in files.items():
        (tree / name).parent.mkdir(parents=True, exist_ok=True)
        (tree / name).write_text(text, encoding="utf-8")
    git(tree, "add", "-A")


def run(changes, upstream={}):
    """The exit status and what the audit complains about, for the port with `changes` on `upstream`."""
    with tempfile.TemporaryDirectory() as d:
        tree = Path(d) / "tree"
        tree.mkdir()
        git(tree, "init", "-q")
        write(tree, upstream)
        git(tree, "commit", "-q", "--allow-empty", "-m", "base")
        base = git(tree, "rev-parse", "HEAD")
        write(tree, PORT | changes)
        git(tree, "commit", "-q", "-m", "port")
        config = Path(d) / "c.toml"
        config.write_text(CONFIG % (tree.as_posix(), base), encoding="utf-8")
        r = subprocess.run([sys.executable, str(TOOL), "--config", str(config)], capture_output=True, encoding="utf-8")
    return r.returncode, [l.strip() for l in r.stderr.splitlines() if l.startswith("  ")]


def main():
    # The port layer, the board and the documents may name KMiri's instructions.
    assert run({}) == (0, []), run({})
    # Other code may not: neither the instructions nor the architecture module, nor in a comment.
    for line in ('miri_asm!("pool.born");', "use crate::arch::miri_asm as asm;", "kern_miri_pool_born();",
                 "crate::arch::kmiri::hooks::f();", "crate::arch::miri::f();", "crate::arch :: kmiri :: f();",
                 "use crate::arch::{kmiri};", "use crate::{arch::{self, x86::{a}, miri as m}, mm};",
                 "use kport::machine;", "use ::kport::machine;", "::kport::f();", "use kport as k;",
                 "use {core::ptr, kport_chip as k};", "extern crate kport;", "// see kern_miri_pool_born"):
        rc, bad = run({"src/alloc.rs": PORT["src/alloc.rs"] + line + "\n"})
        assert rc == 1 and bad == [f"k src/alloc.rs:2  {line}"], (line, bad)
    # Over several lines; every place is reported.
    rc, bad = run({"src/alloc.rs": "use crate::arch::{\n    a::{b},\n    kmiri::f,\n};\nfn f() { crate::arch\n::kmiri::f() }\n"})
    assert rc == 1 and bad == ["k src/alloc.rs:3  kmiri::f,", "k src/alloc.rs:5  fn f() { crate::arch"], bad
    # In a file or a line that the fork did not change, and in tests and build files.
    old = {"lib/old.rs": "fn f() { kern_miri_x() }\n", "src/alloc.rs": "// kern_miri_y\n"}
    rc, bad = run({"src/alloc.rs": old["src/alloc.rs"] + PORT["src/alloc.rs"], "tests/t.rs": "// kern_miri_t\n",
                   "build/b.rs": "// kern_miri_b\n"}, old)
    assert rc == 1 and [b.split()[1] for b in bad] == ["build/b.rs:1", "lib/old.rs:1", "src/alloc.rs:1", "tests/t.rs:1"], bad
    # A user's colors do not hide anything, and the board's tests belong to the board.
    os.environ.update(GIT_CONFIG_COUNT="1", GIT_CONFIG_KEY_0="color.ui", GIT_CONFIG_VALUE_0="always")
    rc, bad = run({"src/alloc.rs": "// kern_miri_x\n", "boards/kmiri/tests/t.rs": "// kern_miri_t\n"})
    assert rc == 1 and "k src/alloc.rs:1  // kern_miri_x" in bad and len(bad) == 2, bad
    del os.environ["GIT_CONFIG_COUNT"]
    # Names that only look alike.
    assert run({"src/alloc.rs": "use crate::arch::{mirips, x};\nuse miri::y;\n// `arch::{`;\n// {miri}\n"
                "fn alloc() { crate::arch::mirips::f(); my_kern_miri_x(); a::kport::f(); }\n"}) == (0, [])
    # A marker that no rule covers, and a changed file without a reason.
    rc, bad = run({"src/alloc.rs": "#[cfg(miri)]\nfn f() {}\n", "src/b.rs": "fn b() {}\n"})
    assert rc == 1 and [b.split(":")[0] for b in bad] == ["unclassified", "unconditional, no reason", "matches nothing"], bad
    print("ok")


if __name__ == "__main__":
    main()
