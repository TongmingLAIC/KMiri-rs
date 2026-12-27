#!/usr/bin/env python3
"""Port audit: what each kernel's KMiri port changes, outside its arch layer.

    tool/port-audit.py [--kernel NAME]... [--fetch] [--md OUT.md] [--tsv OUT.tsv]

For every kernel in tool/port-audit.toml the script compares the kernel fork
(the submodule as checked out in this repository) with the upstream commit it
is based on, and sorts every changed file into a group (the arch layer, the
board or entry crates, build files, docs, tests, other code). In the other
code (and in the entry crates) it finds each line the fork added that tests the KMiri configuration
(`cfg(miri)`, `cfg_attr(miri, ...)`, `cfg!(miri)`, a `not(miri)` on a line of
its own or in a `cfg_select!`, and the kernel's own markers such as
`target_board = "kmiri"`) and puts it into one of five classes by the rules of
the config file:

  switch  the switch point: the arch layer or the KMiri entry is selected
  realarch  a condition of the kernel's own that selects one real architecture:
          KMiri is taken out of it and goes where the other architectures go
  hook    a bookkeeping notification at an allocator or DMA boundary
  cut     a hardware cut or a logic change (code that runs differently)
  test    tests and debugging aids

Changed code lines outside the arch layer in a hunk (a run of changed lines)
without any marker are counted too (`unconditional`): they change the native
build as well. (A hunk with a marker counts as guarded as a whole, an
approximation: the script does not parse Rust.) The config gives the reason
for each file with such lines (`[[plain]]`).

A line no rule covers and a file no `[[plain]]` entry covers are
`unclassified`: the run then exits with status 1, so no change slips into the
table without a decision. So it does if a rule or an entry matches nothing.

Only the architecture layer (the group arch) may name KMiri's instructions
(`kern_miri_*`), and only it and the entry may name the architecture module
(`arch::kmiri`, `arch::miri`, also in a `use` tree, and for a port in crates of
its own the crates, `crates` in the config). Any other source file or patch
(SOURCES), changed by the fork or not, that does is an error too, in code as in
a comment.
Not seen: the module under another name (`use crate::arch as a; a::kmiri`,
`self::kmiri`, `#[path]`). Its selection in the kernel's `arch/mod.rs` is of that
kind; it stands under a marker and so in the table, as a switch.

The base: `base` in the config (a commit of the upstream repository). With
--fetch the script fetches `upstream` (repository and branch) into the
submodule and uses the merge base with it instead, the right base after the
fork merged a newer upstream. A shallow submodule lacks the base; --fetch
gets it.

Output: the port table (Markdown, one line per kernel) and every site with
its class and rule on stdout, or into --md; --tsv writes the sites as
tab-separated lines (kernel, file, line, class, group, marker line, why).
"""
import argparse
import fnmatch
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CLASSES = ["switch", "realarch", "hook", "cut", "test", "lint"]
CLASS_ZH = {"switch": "切换点", "realarch": "排除真机架构的条件", "hook": "记账通知钩子", "cut": "硬件裁剪或逻辑改动",
            "test": "测试调试", "lint": "只影响警告的标注", "unclassified": "未归类", "n/a": "—"}
GROUP_ZH = {"arch": "arch 层", "entry": "入口/板级", "build": "构建与工具",
            "docs": "文档", "tests": "测试与夹具", "code": "arch 外代码", "ignore": "忽略"}


def git(repo, *args, check=True):
    r = subprocess.run(["git", "-C", str(repo), *args], capture_output=True)
    if check and r.returncode:
        sys.exit(f"git {' '.join(args)} in {repo}: {r.stderr.decode(errors='replace').strip()}")
    return r.stdout.decode("utf-8", errors="replace")


def has_commit(repo, rev):
    return subprocess.run(["git", "-C", str(repo), "cat-file", "-e", rev + "^{commit}"],
                          capture_output=True).returncode == 0


def glob_match(path, pats):
    pats = [pats] if isinstance(pats, str) else pats
    return any(fnmatch.fnmatchcase(path, p) for p in pats)


def base_of(name, k, repo, fetch):
    if fetch and k.get("upstream"):
        url, branch = k["upstream"], k.get("upstream_branch", "main")
        ref = "refs/port-audit/upstream"
        git(repo, "fetch", "-q", "--filter=blob:none", url, f"+{branch}:{ref}")
        return git(repo, "merge-base", "HEAD", ref).strip()
    base = k["base"]
    if not has_commit(repo, base):
        sys.exit(f"{name}: base {base} is not in {repo} (shallow submodule?); run with --fetch")
    return base


def marker_re(k):
    # A configuration test: cfg(...), cfg_attr(...), cfg!(...), a part of one on
    # a line of its own (all(...), any(...), not(...), a bare `miri,`) or a Cargo
    # target table, naming one of the kernel's KMiri markers.
    words = "|".join(k.get("markers", [r"\bmiri\b"]))
    return re.compile(r"(\b(cfg(_attr)?!?|all|any|not)\s*\(|target\.')[^\n]*(" + words + r")|^\s*miri,?\s*$")


def added_lines(repo, base, path):
    """(new line number, text, hunk number) of every line the fork added to `path`."""
    out, ln, h = [], 0, 0
    for l in git(repo, "diff", "-U0", "--no-color", base, "HEAD", "--", path).splitlines():
        m = re.match(r"@@ -\S+ \+(\d+)(?:,(\d+))? @@", l)
        if m:
            ln, h = int(m.group(1)), h + 1
        elif l.startswith("+") and not l.startswith("+++"):
            out.append((ln, l[1:], h))
            ln += 1
    return out


# The files that can hold code: a patch may add some to a library.
SOURCES = ["*.rs", "*.rs.template", "*.patch", "*.diff", "*.c", "*.h", "*.cc", "*.cpp", "*.hpp", "*.S", "*.s"]
# What names KMiri's instructions, and what names its architecture module;
# `ARCH_TREE` is the start of a `use` tree that may name the module further in.
INSTRUCTION = r"\bkern_miri_|\bmiri_asm\b"
ARCH_MODULE = r"\barch\s*::\s*k?miri\b"
ARCH_TREE = re.compile(r"\barch\s*::\s*\{")


def spoken(text, crates=(), entry=False):
    """The offsets in the source `text` where it names them; in the `entry`, the instructions only."""
    at = {m.start() for m in re.finditer(INSTRUCTION, text)}
    if entry:
        return sorted(at)
    at |= {m.start() for m in re.finditer(ARCH_MODULE, text)}
    if crates:
        name = rf"(?<![\w:])(?:::\s*)?(?:{'|'.join(crates)})\b"
        at |= {m.start() for m in re.finditer(name + r"\s*::", text)}
        for u in re.finditer(r"\b(?:use|extern\s+crate)\s[^;]*", text):
            at |= {u.start() + m.start() for m in re.finditer(name, u[0])}
    for m in ARCH_TREE.finditer(text):
        end, depth = m.end(), 1
        while end < len(text) and depth and text[end] != ";":
            depth += {"{": 1, "}": -1}.get(text[end], 0)
            end += 1
        at |= {m.end() + n.start() for n in re.finditer(r"\bk?miri\b", text[m.end():end])}
    return sorted(at)


def speaks(repo, groups, crates=()):
    """(path, line number, text) of every line that names them and may not."""
    words = [a for w in ("miri", *crates) for a in ("-e", w)]
    r = subprocess.run(["git", "-C", str(repo), "grep", "--no-color", "-lz", *words, "HEAD", "--", *SOURCES],
                       capture_output=True)
    if r.returncode > 1:
        sys.exit(f"git grep in {repo}: {r.stderr.decode(errors='replace').strip()}")
    out = []
    for name in r.stdout.decode("utf-8", errors="replace").split("\0")[:-1]:
        head, path = name.split(":", 1)
        assert head == "HEAD", name
        may = {g for pats, g in groups if glob_match(path, pats)}
        if "arch" in may:
            continue
        text = git(repo, "show", name)
        lines = text.split("\n")
        out += [(path, ln, lines[ln - 1].strip()) for ln in sorted({text.count("\n", 0, i) + 1 for i in spoken(text, crates, "entry" in may)})]
    return out


def classify(rules, name, path, context):
    for r in rules:
        if r.get("kernel", name) != name or not glob_match(path, r["path"]):
            continue
        if "match" in r and not re.search(r["match"], context, re.S):
            continue
        r["used"] = True
        return r["class"], r.get("why", ""), r.get("id", "")
    return "unclassified", "", ""


def audit(name, k, rules, plain, fetch):
    repo = ROOT / k["path"]
    if not (repo / ".git").exists():
        sys.exit(f"{name}: {repo} is not checked out (git submodule update --init {k['path']})")
    head = git(repo, "rev-parse", "HEAD").strip()
    base = base_of(name, k, repo, fetch)
    mre = marker_re(k)
    groups = k.get("groups", [])
    files, sites = [], []
    for l in git(repo, "diff", "--numstat", "--no-renames", base, "HEAD").splitlines():
        a, d, path = l.split("\t", 2)
        if a == "-":  # binary
            a = d = "0"
        grp = next((g for pats, g in groups if glob_match(path, pats)), "code")
        f = {"path": path, "added": int(a), "deleted": int(d), "group": grp, "sites": 0, "uncond": 0, "why": ""}
        files.append(f)
        if grp in ("arch", "ignore"):
            continue
        new = None
        adds = added_lines(repo, base, path)
        marked = set()
        for ln, text, h in adds:
            if not mre.search(text) or text.strip().startswith("//"):
                continue
            if new is None:
                new = git(repo, "show", f"HEAD:{path}", check=False).splitlines()
            ctx = "\n".join(new[ln - 1: ln - 1 + k.get("context_lines", 12)])
            if grp in ("code", "entry"):
                cls, why, rid = classify(rules, name, path, ctx)
            else:  # build files, docs, tests: listed, not classified
                cls, why, rid = "n/a", "", ""
            sites.append({"kernel": name, "path": path, "line": ln, "group": grp, "class": cls,
                          "text": text.strip(), "why": why, "rule": rid})
            f["sites"] += 1
            marked.add(h)
        if grp == "code" and path.endswith(".rs"):
            # Added code lines in a hunk (a run of changed lines) with no marker:
            # a marker's block is guarded, an unmarked hunk changes the native
            # build too. Blank lines and comments do not count.
            f["uncond"] = sum(1 for ln, t, h in adds if h not in marked and t.strip()
                              and not t.strip().startswith("//"))
            p = next((p for p in plain if p["kernel"] == name and glob_match(path, p["path"])), None) if f["uncond"] else None
            if p:
                p["used"], f["why"] = True, p["why"]
    return {"name": name, "head": head, "base": base, "files": files, "sites": sites,
            "speaks": speaks(repo, groups, k.get("crates", ()))}


def table(results):
    head = ["内核", "上游基点", "fork 头", "arch 层 文件/行", "入口/板级 文件/行",
            "arch 外 cfg 处（文件）"] + [CLASS_ZH[c] for c in CLASSES] + \
           ["未归类", "arch 外无条件代码改动 文件/行", "构建与工具 文件/行", "文档与测试 文件/行"]
    rows = []
    for r in results:
        fs = r["files"]
        def fl(*gs, key="added"):
            sel = [f for f in fs if f["group"] in gs]
            return f"{len(sel)}/{sum(f[key] for f in sel)}"
        code_sites = [s for s in r["sites"] if s["group"] == "code"]
        cnt = {c: sum(1 for s in code_sites if s["class"] == c) for c in CLASSES + ["unclassified"]}
        unc = [f for f in fs if f["group"] == "code" and f["uncond"]]
        rows.append([r["name"], r["base"][:9], r["head"][:9], fl("arch"), fl("entry"),
                     f"{len(code_sites)}（{len({s['path'] for s in code_sites})}）"]
                    + [str(cnt[c]) for c in CLASSES] + [str(cnt["unclassified"]),
                       f"{len(unc)}/{sum(f['uncond'] for f in unc)}", fl("build"), fl("docs", "tests")])
    out = ["| " + " | ".join(head) + " |", "|" + "---|" * len(head)]
    out += ["| " + " | ".join(r) + " |" for r in rows]
    return "\n".join(out)


def details(r):
    out = [f"\n## {r['name']}（基点 {r['base'][:12]} → {r['head'][:12]}）\n"]
    for g in ["arch", "entry", "code", "build", "docs", "tests", "ignore"]:
        sel = [f for f in r["files"] if f["group"] == g]
        if sel:
            out.append(f"- {GROUP_ZH[g]}：{len(sel)} 个文件，+{sum(f['added'] for f in sel)}/-{sum(f['deleted'] for f in sel)} 行")
    out.append("\n### arch 外的 cfg 处（arch 外代码 + 入口/构建里的标记）\n")
    out.append("| 文件:行 | 组 | 类 | 标记行 | 规则 / 理由 |\n|---|---|---|---|---|")
    for s in r["sites"]:
        t = s["text"].replace("|", "\\|")[:90]
        out.append(f"| {s['path']}:{s['line']} | {GROUP_ZH[s['group']]} | {CLASS_ZH[s['class']]} | `{t}` | {s['rule']} {s['why']} |")
    out.append(f"\n### 移植层以外点名 KMiri 的指令或架构模块：{len(r['speaks'])} 处\n")
    out += [f"- {path}:{ln} `{text}`" for path, ln, text in r["speaks"]]
    unc = [f for f in r["files"] if f["group"] == "code" and f["uncond"]]
    if unc:
        out.append("\n### arch 外无条件代码改动（不带标记，原生构建也变）\n")
        out.append("| 文件 | 新增代码行 | 理由 |\n|---|---|---|")
        out += [f"| {f['path']} | {f['uncond']} | {f['why'] or '未归类'} |" for f in unc]
    return "\n".join(out)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--config", default=str(ROOT / "tool/port-audit.toml"))
    ap.add_argument("--kernel", action="append", help="only this kernel (repeatable)")
    ap.add_argument("--fetch", action="store_true", help="fetch upstream, base = merge base")
    ap.add_argument("--md", help="write the table and the sites here (default stdout)")
    ap.add_argument("--tsv", help="write the sites as TSV here")
    a = ap.parse_args()
    sys.stdout.reconfigure(encoding="utf-8")
    cfg = tomllib.loads(Path(a.config).read_text(encoding="utf-8"))
    rules, plain = cfg.get("rule", []), cfg.get("plain", [])
    names = a.kernel or list(cfg["kernel"])
    results = [audit(n, cfg["kernel"][n], rules, plain, a.fetch) for n in names]
    md = "# 移植层审计（tool/port-audit.py）\n\n" + table(results) + "\n" + \
         "\n".join(details(r) for r in results) + "\n"
    if a.md:
        Path(a.md).write_text(md, encoding="utf-8")
        print(table(results))
    else:
        sys.stdout.write(md)
    if a.tsv:
        with open(a.tsv, "w", encoding="utf-8") as f:
            f.write("kernel\tfile\tline\tclass\tgroup\tmarker\trule\twhy\n")
            for r in results:
                for s in r["sites"]:
                    f.write("\t".join([s["kernel"], s["path"], str(s["line"]), s["class"], s["group"],
                                       s["text"].replace("\t", " "), s["rule"], s["why"]]) + "\n")
    bad = [f"unclassified: {s['kernel']} {s['path']}:{s['line']}  {s['text']}"
           for r in results for s in r["sites"] if s["class"] == "unclassified"]
    bad += [f"unconditional, no reason: {r['name']} {f['path']} ({f['uncond']} lines)"
            for r in results for f in r["files"] if f["uncond"] and not f["why"]]
    bad += [f"matches nothing: {r['kernel']} {r.get('id', 'plain')} {r['path']}"
            for r in rules + plain if r["kernel"] in names and "used" not in r]
    spoke = [f"{r['name']} {path}:{ln}  {text}" for r in results for path, ln, text in r["speaks"]]
    if bad:
        print(f"\n{len(bad)} change(s) to decide in {a.config}:", *bad, sep="\n  ", file=sys.stderr)
    if spoke:
        print(f"\n{len(spoke)} line(s) that name KMiri's instructions or architecture module and may not:", *spoke, sep="\n  ", file=sys.stderr)
    return 1 if bad or spoke else 0


if __name__ == "__main__":
    sys.exit(main())
