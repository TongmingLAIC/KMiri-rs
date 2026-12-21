#!/usr/bin/env python3
"""Port neutrality: nothing of a real processor in the kernels' port layers.

    tool/port-neutral.py [--kernel NAME]... [--tree NAME=DIR]... [--list] [--tsv OUT.tsv]

A kernel's port layer is the code that connects the kernel to KMiri: its
`arch/miri` or `arch/kmiri`, and its board where it has one. It must be
written against KMiri's primitives only. The script scans the layer of every
kernel in tool/port-neutral.toml and reports three kinds of sites:

  reuse   a file of a native architecture's directory: `#[path = "..."]`,
          `include!` (also `include_str!`, `include_bytes!`), a symbolic link,
          or a path dependency in a Cargo.toml
  asm     inline assembly, `core::arch`, `#[naked]`, an ABI of one processor
          (`extern "sysv64"`), an assembly file
  name    a name of one architecture, in groups: registers and instructions,
          interrupt controllers and timers, x86 ports, devices and tables of
          one platform, architectures

Names are looked for in the words of an identifier (`read_cr3`, `Cr3Flags` and
`CR3` all have the word `cr3`), in the code, in its string literals and in
file names. Comments may explain how the native kernel does it: names there
are counted, but are no failure.

A name that the kernel's own code outside the layer demands goes into the
exception table of the config, with the reason. An exception without a reason
is an error, and so is one that matches nothing: it would hide a later site.

Of a patch file (`*.patch`, to a crate of the kernel) the added lines are
scanned, as Rust.

The layer is a list of globs, so a file can be forgotten. Every other file
with `miri` in its path must therefore be in the config's `outside` list.

--tree scans a checkout somewhere else instead of the submodule; --list prints
every site; --tsv writes the sites, the excepted ones too. Exit status: 0 if
nothing is left, 1 if there are sites or errors.
"""
import argparse
import fnmatch
import functools
import os
import posixpath
import re
import subprocess
import sys
import tomllib
from collections import Counter
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parent.parent
TOKEN = re.compile(r"""
    (?P<comment>//[^\n]*|/\*)
  | (?P<raw>\b(?:b|c)?r(?P<h>\#*)")
  | (?P<str>\b[bc]?"(?:\\.|[^"\\])*"|"(?:\\.|[^"\\])*")
  | (?P<char>b?'(?:\\(?:x[0-9a-fA-F]{2}|u\{[^}]*\}|.)|[^'\\\n])')
""", re.X | re.S)
ASM = re.compile(r"\b(?:(?:global_|naked_|llvm_)?asm!|(?:core|std)::arch\b|global_asm\b"
                 r"|extern\s*\"(?:sysv64|win64|efiapi|x86-interrupt|riscv-interrupt[-ms]*|aapcs|msp430-interrupt)[^\"]*\")"
                 r"|#\[\s*(?:unsafe\s*\(\s*)?naked\b")
REUSE = re.compile(r"\bpath\s*=\s*\"([^\"]+)\"\s*\)?\s*\]|\binclude(?:_str|_bytes)?!\s*[({\[]\s*(?:\"([^\"]+)\"|(?=[^\s\"]))")
IDENT = re.compile(r"\b[A-Za-z_][A-Za-z0-9_]*")
WORD = re.compile(r"[A-Z]+(?=[A-Z][a-z])|[A-Z]?[a-z]+[a-z0-9]*|[A-Z]+[0-9]*|[0-9]+")


def split_comments(src):
    """The code and the comments of a Rust source, each with the line structure kept."""
    code, com, i = [], [], 0
    blank = lambda s: re.sub(r"[^\n]", " ", s)
    def put(s, comment):
        code.append(blank(s) if comment else s)
        com.append(s if comment else blank(s))
    while m := TOKEN.search(src, i):
        put(src[i:m.start()], False)
        end = m.end()
        if m["comment"] == "/*":  # nested
            depth = 1
            while depth and (n := re.compile(r"/\*|\*/").search(src, end)):
                depth += 1 if n[0] == "/*" else -1
                end = n.end()
            if depth:
                end = len(src)
        elif m["raw"]:
            n = src.find('"' + m["h"], end)
            end = len(src) if n < 0 else n + 1 + len(m["h"])
        put(src[m.start():end], bool(m["comment"]))
        i = end
    put(src[i:], False)
    return "".join(code), "".join(com)


class Names:
    """The architecture-specific names of the config: words, or runs of words (`fs_base`); with
    `$` at the end, only as the last words of an identifier."""

    def __init__(self, groups):
        self.runs = []
        for g in groups:
            for n in g["names"].split():
                self.runs.append(([re.compile(fnmatch.translate(w)) for w in n.rstrip("$").split("_")], n, g["group"]))

        self.find = functools.cache(self._find)

    def _find(self, ident):
        words = [w.lower() for w in WORD.findall(ident)]
        for run, name, group in self.runs:
            last = len(words) - len(run)
            for i in range(max(last, 0) if name.endswith("$") else 0, last + 1):
                if all(r.match(w) for r, w in zip(run, words[i:])):
                    return name, group
        return None


def in_any(path, pats):
    return any(fnmatch.fnmatchcase(path, p) for p in pats)


def files_of(tree):
    """Every file of the checkout, new ones too, without what git ignores."""
    r = subprocess.run(["git", "-C", str(tree), "ls-files", "-z", "-co", "--exclude-standard"], capture_output=True)
    if r.returncode:
        sys.exit(f"{tree}: {r.stderr.decode(errors='replace').strip()}")
    return sorted({f for f in r.stdout.decode().split("\0") if f and os.path.lexists(tree / f)})


def scan(name, k, tree, names):
    sites, errors, comments, nfiles, nlines = [], [], Counter(), 0, 0
    files = files_of(tree)
    layer = [f for f in files if in_any(f, k["layer"]) and not in_any(f, k.get("outside", []))]
    for g in k["layer"]:
        if not any(fnmatch.fnmatchcase(f, g) for f in layer):
            print(f"note: {name}: no file matches the layer glob {g}")
    for f in files:
        if "miri" in f.lower() and f not in set(layer) and not in_any(f, k.get("outside", [])):
            errors.append(f"{f}: neither in `layer` nor in `outside`")
    if not layer:
        errors.append("the port layer has no files")

    def native(rel, target):
        """The path from the tree's root, if it is in a native architecture's directory."""
        p = posixpath.normpath(posixpath.join(posixpath.dirname(rel), target.replace("\\", "/")))
        return p if in_any(p + "/", k["native"]) and not in_any(p + "/", k["layer"]) else None

    for f in layer:
        add = lambda line, kind, what, ident, text: sites.append(
            {"kernel": name, "file": f, "line": line, "kind": kind, "what": what, "ident": ident,
             "text": " ".join(text.split())[:160]})
        nfiles += 1
        for part in PurePosixPath(f).parts:
            if hit := names.find(part):
                add(0, hit[1], hit[0], part, "(file name)")
                break
        p = tree / f
        if p.is_symlink():
            if t := native(f, os.readlink(p)):
                add(0, "reuse", t, t, "(symbolic link)")
            continue
        if f.endswith((".S", ".s", ".asm")):
            add(0, "asm", "assembly file", f, "(assembly file)")
            continue
        if not f.endswith((".rs", ".toml", ".ld", ".x", ".patch")):
            continue
        src = p.read_text(encoding="utf-8", errors="replace")
        if f.endswith(".patch"):
            # What it adds to a crate, at the lines of the patch.
            src = "\n".join(s[1:] if re.match(r"\+(?!\+\+ )", s) else "" for s in src.split("\n"))
            nlines += sum(map(bool, src.split("\n")))
        else:
            nlines += src.count("\n")
        lines = src.split("\n")
        if f.endswith(".toml"):
            code, com = re.sub(r"#[^\n]*", "", src), ""
        else:
            code, com = split_comments(src)
        if f.endswith("Cargo.toml"):
            for m in re.finditer(r"\bpath\s*=\s*\"([^\"]+)\"", code):
                if t := native(f, m[1]):
                    ln = code.count("\n", 0, m.start()) + 1
                    add(ln, "reuse", t, t, lines[ln - 1])
        if f.endswith((".rs", ".patch")):
            for m in REUSE.finditer(code):
                # A path that is not a literal cannot be followed.
                if t := native(f, m[1] or m[2]) if m[1] or m[2] else "(computed path)":
                    ln = code.count("\n", 0, m.start()) + 1
                    add(ln, "reuse", t, t, lines[ln - 1])
            for m in ASM.finditer(code):
                ln = code.count("\n", 0, m.start()) + 1
                add(ln, "asm", m[0], m[0], lines[ln - 1])
        reused = {s["line"] for s in sites if s["file"] == f and s["kind"] == "reuse"}
        for ln, text in enumerate(code.split("\n"), 1):
            if ln in reused:  # the path names the architecture; it is reported already
                continue
            for ident in dict.fromkeys(IDENT.findall(text)):
                if hit := names.find(ident):
                    add(ln, hit[1], hit[0], ident, lines[ln - 1])
        for ident in IDENT.findall(com):
            if hit := names.find(ident):
                comments[hit[1]] += 1
    return {"name": name, "sites": sites, "errors": errors, "comments": comments, "files": nfiles, "lines": nlines}


def allow(cfg, results):
    """Marks the sites the exception table covers; the table's own mistakes are errors."""
    by = {r["name"]: r for r in results}
    for a in cfg.get("allow", []):
        if a["kernel"] not in cfg["kernel"]:
            sys.exit(f"exception for an unknown kernel: {a}")
        r = by.get(a["kernel"])
        if not r:
            continue
        label = f"exception {a['path']} {a['names']}"
        if not a.get("why", "").strip():
            r["errors"].append(f"{label}: no reason (`why`)")
            continue
        for n in a["names"]:
            hits = [s for s in r["sites"] if fnmatch.fnmatchcase(s["file"], a["path"])
                    and fnmatch.fnmatchcase(s["ident"], n)]
            if not hits:
                r["errors"].append(f"{label}: `{n}` matches nothing, delete it")
            for s in hits:
                s["why"] = a["why"]


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--config", default=str(ROOT / "tool/port-neutral.toml"))
    ap.add_argument("--kernel", action="append", help="only this kernel (repeatable)")
    ap.add_argument("--tree", action="append", default=[], metavar="NAME=DIR", help="scan this checkout of the kernel")
    ap.add_argument("--list", action="store_true", help="print every site")
    ap.add_argument("--tsv", help="write the sites here")
    a = ap.parse_args()
    sys.stdout.reconfigure(encoding="utf-8")
    cfg = tomllib.loads(Path(a.config).read_text(encoding="utf-8"))
    names, trees = Names(cfg["name"]), dict(t.split("=", 1) for t in a.tree)
    if bad := (set(a.kernel or []) | set(trees)) - set(cfg["kernel"]):
        sys.exit(f"unknown kernel: {', '.join(sorted(bad))}")
    results = [scan(n, cfg["kernel"][n], Path(trees.get(n, ROOT / cfg["kernel"][n]["path"])), names)
               for n in a.kernel or cfg["kernel"]]
    allow(cfg, results)
    kinds = ["reuse", "asm"] + list(dict.fromkeys(g["group"] for g in cfg["name"]))
    print("| kernel | files | lines | " + " | ".join(kinds) + " | total | excepted | in comments |")
    print("|" + "---|" * (len(kinds) + 6))
    failed = False
    for r in results:
        left = [s for s in r["sites"] if "why" not in s]
        c = Counter(s["kind"] for s in left)
        print(f"| {r['name']} | {r['files']} | {r['lines']} | " + " | ".join(str(c[x]) for x in kinds)
              + f" | {len(left)} | {len(r['sites']) - len(left)} | {sum(r['comments'].values())} |")
        failed |= bool(left or r["errors"])
    for r in results:
        for e in r["errors"]:
            print(f"error: {r['name']}: {e}")
        if a.list:
            for s in r["sites"]:
                if "why" not in s:
                    print(f"{r['name']} {s['file']}:{s['line']}: {s['kind']} `{s['ident']}` ({s['what']}): {s['text']}")
    if a.tsv:
        cols = ["kernel", "file", "line", "kind", "what", "ident", "why", "text"]
        with open(a.tsv, "w", encoding="utf-8", newline="\n") as f:
            f.write("\t".join(cols) + "\n")
            f.writelines("\t".join(str(s.get(c, "")).replace("\t", " ") for c in cols) + "\n"
                         for r in results for s in r["sites"])
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
