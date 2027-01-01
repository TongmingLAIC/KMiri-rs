#!/usr/bin/env python3
"""Automated C-to-Rust MIR transpiler and static relibc symbol resolution auditor.

Pipeline:
1. Synthesize authentic Redox C headers from Redox/relibc sources (gen_headers.py).
2. Validate preprocessing and syntax with clang (-nostdinc + Redox headers only).
3. Transpile with c2rust-transpile (--emit-no-std --emit-modules --fail-on-error).
4. Statically audit EVERY extern "C" symbol across all AST branches against
   Redox/relibc/src/header/** exports (failing on any unbound symbol).
5. Rewrite extern "C" bindings to direct relibc::header::* calls (supporting
   variadic functions, opaque/repr(C) structs, and size_t/ssize_t conversions),
   emitting multicall modules under user-programs/redox/c2mir/.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gen_headers

ROOT = Path(__file__).resolve().parents[2]
RELIBC = ROOT / "Redox" / "relibc"
TESTS_DIR = RELIBC / "tests"
OUT_DIR = ROOT / "user-programs" / "redox" / "c2mir"
WORK_ROOT = Path("/home/zjp/tmp/agents/kmiri-c2mir")

# Phase 0 pilot cases: (manifest_id, relative_c_source, rust_module_slug)
PILOT_CASES: list[tuple[str, str, str]] = [
    ("relibc/string/strlen", "string/strlen.c", "string_strlen"),
    ("relibc/stdio/sprintf", "stdio/sprintf.c", "stdio_sprintf"),
    ("relibc/sys_mman/posix_madvise", "sys_mman/posix_madvise.c", "sys_mman_posix_madvise"),
    ("relibc/fcntl/fcntl", "fcntl/fcntl.c", "fcntl_fcntl"),
    ("relibc/sys_uio/basic", "sys_uio/basic.c", "sys_uio_basic"),
]

# Known repr(C) / opaque struct type mappings between C headers and relibc::header.
RELIBC_STRUCT_MAP: dict[str, str] = {
    "FILE": "relibc::header::stdio::FILE",
    "iovec": "relibc::header::bits_iovec::iovec",
}


def clang_builtin_include() -> Path:
    res = subprocess.check_output(["clang", "-print-resource-dir"], text=True).strip()
    inc = Path(res) / "include"
    if not inc.is_dir():
        raise RuntimeError(f"missing clang builtin include dir: {inc}")
    return inc


def scan_relibc_exports(relibc_dir: Path = RELIBC) -> dict[str, dict[str, str | bool]]:
    """Build the authoritative C ABI symbol index from Redox/relibc/src/header/."""
    exports: dict[str, dict[str, str | bool]] = {}
    header_root = relibc_dir / "src" / "header"

    fn_re = re.compile(
        r'#\[unsafe\(no_mangle\)\]\s*(?:#\[[^\]]+\]\s*)*pub\s+(?:unsafe\s+)?extern\s+"C"\s+fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(([^)]*)\)',
        re.S,
    )
    static_re = re.compile(
        r"#\[unsafe\(no_mangle\)\]\s*pub\s+static\s+(?:mut\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*:",
        re.S,
    )

    for rs in sorted(header_root.rglob("*.rs")):
        rel = rs.relative_to(header_root)
        if len(rel.parts) < 2:
            continue
        mod_name = rel.parts[0]
        if mod_name.startswith("_"):
            continue
        text = rs.read_text()
        for m in fn_re.finditer(text):
            sym, params = m.group(1), m.group(2)
            # Re-exported at relibc::header::<mod_name>::<sym>
            exports[sym] = {
                "kind": "fn",
                "module": mod_name,
                "path": f"relibc::header::{mod_name}::{sym}",
                "variadic": "..." in params,
                "source": str(rs.relative_to(relibc_dir)),
            }
        for m in static_re.finditer(text):
            sym = m.group(1)
            exports[sym] = {
                "kind": "static",
                "module": mod_name,
                "path": f"relibc::header::{mod_name}::{sym}",
                "variadic": False,
                "source": str(rs.relative_to(relibc_dir)),
            }
    return exports


def _split_top_level_commas(text: str) -> list[str]:
    parts: list[str] = []
    depth = 0
    cur: list[str] = []
    for ch in text:
        if ch in "([<":
            depth += 1
        elif ch in ")]>":
            depth -= 1
        if ch == "," and depth == 0:
            item = "".join(cur).strip()
            if item:
                parts.append(item)
            cur = []
        else:
            cur.append(ch)
    tail = "".join(cur).strip()
    if tail:
        parts.append(tail)
    return parts


def _parse_extern_block(block_body: str) -> list[dict]:
    """Parse declarations inside a c2rust `extern \"C\" { ... }` block."""
    decls: list[dict] = []
    # Strip attributes like #[link_name = ...] or pub type opaque structs inside extern "C"
    i = 0
    n = len(block_body)
    while i < n:
        while i < n and block_body[i].isspace():
            i += 1
        if i >= n:
            break
        # Find terminating semicolon
        semi = block_body.find(";", i)
        if semi == -1:
            break
        stmt = block_body[i : semi + 1].strip()
        i = semi + 1

        m_type = re.match(r"^(?:pub\s+)?type\s+([A-Za-z_][A-Za-z0-9_]*)\s*;$", stmt)
        if m_type:
            decls.append({"kind": "type", "name": m_type.group(1), "raw": stmt})
            continue

        m_static = re.match(
            r"^(?:pub\s+)?static\s+(mut\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*:\s*(.+);$",
            stmt,
            re.S,
        )
        if m_static:
            decls.append(
                {
                    "kind": "static",
                    "mut": bool(m_static.group(1)),
                    "name": m_static.group(2),
                    "ty": m_static.group(3).strip(),
                    "raw": stmt,
                }
            )
            continue

        m_fn = re.match(
            r"^(?:pub\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\((.*)\)\s*(?:->\s*(.+))?;$",
            stmt,
            re.S,
        )
        if m_fn:
            name = m_fn.group(1)
            params_raw = m_fn.group(2).strip()
            ret = (m_fn.group(3) or "()").strip()
            params: list[tuple[str, str]] = []
            variadic = False
            if params_raw:
                for idx, p in enumerate(_split_top_level_commas(params_raw)):
                    if p == "...":
                        variadic = True
                        continue
                    if ":" in p:
                        pname, pty = p.split(":", 1)
                        pname = pname.strip()
                        if pname == "_":
                            pname = f"_arg{idx}"
                        params.append((pname, pty.strip()))
                    else:
                        params.append((f"_arg{idx}", p.strip()))
            decls.append(
                {
                    "kind": "fn",
                    "name": name,
                    "params": params,
                    "variadic": variadic,
                    "ret": ret,
                    "raw": stmt,
                }
            )
            continue

        raise ValueError(f"Unrecognized declaration inside extern \"C\": {stmt!r}")
    return decls


def _arg_cast_expr(pname: str, pty: str, sym: str) -> str:
    """Convert a c2rust parameter expression to match relibc's Rust parameter type."""
    compact = re.sub(r"\s+", " ", pty)
    # c2rust uses c_ulong/size_t (= u64) and c_long/ssize_t (= i64) while relibc uses usize/isize.
    if compact in ("size_t", "::core::ffi::c_ulong", "c_ulong"):
        return f"{pname} as usize"
    if compact in ("ssize_t", "::core::ffi::c_long", "c_long"):
        return f"{pname} as isize"
    if "iovec" in compact and "*" in compact:
        return f"{pname}.cast::<relibc::header::bits_iovec::iovec>()"
    if "FILE" in compact and "*" in compact:
        return f"{pname}.cast::<relibc::header::stdio::FILE>()"
    return pname


def _ret_cast_expr(call_expr: str, ret_ty: str) -> str:
    compact = re.sub(r"\s+", " ", ret_ty)
    if compact in ("()", "!"):
        return call_expr
    if compact in ("size_t", "::core::ffi::c_ulong", "c_ulong"):
        return f"({call_expr}) as {ret_ty}"
    if compact in ("ssize_t", "::core::ffi::c_long", "c_long"):
        return f"({call_expr}) as {ret_ty}"
    if "FILE" in compact and "*" in compact:
        return f"({call_expr}).cast()"
    return call_expr


def _emit_binding(decl: dict, export: dict) -> str:
    name = decl["name"]
    target = export["path"]

    if decl["kind"] == "static":
        return f"use {target} as {name};"

    if decl["kind"] == "fn":
        if decl["variadic"]:
            # If any fixed parameter is c_ulong (not size_t = usize), bridge via v* variant.
            param_types = [re.sub(r"\s+", " ", pty) for _, pty in decl["params"]]
            if any(pt in ("::core::ffi::c_ulong", "c_ulong") for pt in param_types):
                if name == "snprintf":
                    sig_params = ", ".join(f"{pn}: {pt}" for pn, pt in decl["params"])
                    return (
                        f"#[inline(always)]\n"
                        f"unsafe extern \"C\" fn snprintf({sig_params}, args: ...) -> {decl['ret']} {{\n"
                        f"    unsafe {{ relibc::header::stdio::vsnprintf({decl['params'][0][0]}, "
                        f"{decl['params'][1][0]} as usize, {decl['params'][2][0]}, args) }}\n"
                        f"}}"
                    )
                raise ValueError(f"Variadic function {name} has c_ulong fixed param needing v* bridge")
            return f"use {target} as {name};"

        # Non-variadic function: emit a zero-overhead inline bridge preserving exact c2rust types
        # while verifying struct layout compatibility at compile time if needed.
        sig_params = ", ".join(f"{pn}: {pt}" for pn, pt in decl["params"])
        call_args = ", ".join(_arg_cast_expr(pn, pt, name) for pn, pt in decl["params"])
        ret_sig = "" if decl["ret"] == "()" else f" -> {decl['ret']}"
        body_call = f"{target}({call_args})"
        body_expr = _ret_cast_expr(body_call, decl["ret"])
        layout_asserts = []
        if any("iovec" in pt for _, pt in decl["params"]):
            layout_asserts.append(
                "    const { assert!(core::mem::size_of::<iovec>() == core::mem::size_of::<relibc::header::bits_iovec::iovec>() "
                "&& core::mem::align_of::<iovec>() == core::mem::align_of::<relibc::header::bits_iovec::iovec>()); }"
            )
        checks = ("\n".join(layout_asserts) + "\n") if layout_asserts else ""
        return (
            f"#[inline(always)]\n"
            f"unsafe fn {name}({sig_params}){ret_sig} {{\n"
            f"{checks}"
            f"    unsafe {{ {body_expr} }}\n"
            f"}}"
        )

    raise ValueError(f"Unexpected decl kind: {decl['kind']}")


def rewrite_transpiled_module(
    case_id: str,
    c_rel: str,
    raw_rs: str,
    exports: dict[str, dict[str, str | bool]],
) -> tuple[str, dict]:
    """Audit all extern \"C\" symbols and rewrite the c2rust module for relibc::header."""
    # Remove inner crate attributes emitted by c2rust (we wrap in a module).
    text = re.sub(r"^#!\[[^\]]*\]\s*", "", raw_rs, flags=re.M)
    # Remove c2rust's `pub fn main() { unsafe { ::std::process::exit(...) } }` std wrapper.
    text = re.sub(
        r"\npub\s+fn\s+main\s*\(\)\s*\{\s*unsafe\s*\{[^}]*\}\s*\}\s*$",
        "",
        text,
        flags=re.S,
    )
    if "::std::" in text:
        raise RuntimeError(f"{case_id}: unexpected ::std:: reference remained after rewrite")
    # Strip #[no_mangle] and `extern "C"` export clashes on helper functions (e.g. from test_helpers.h).
    text = re.sub(r"#\[no_mangle\]\s*", "", text)
    # Replace `#[thread_local]` inside unused test_helpers.h random_bool if present (crate enables thread_local).

    extern_re = re.compile(r'extern\s+"C"\s*\{(.*?)\}', re.S)
    extern_symbols: list[str] = []
    bindings: dict[str, str] = {}
    unbound: list[str] = []

    def repl_extern(match: re.Match[str]) -> str:
        decls = _parse_extern_block(match.group(1))
        out_lines: list[str] = []
        for decl in decls:
            if decl["kind"] == "type":
                tname = decl["name"]
                if tname in RELIBC_STRUCT_MAP:
                    out_lines.append(f"pub type {tname} = {RELIBC_STRUCT_MAP[tname]};")
                else:
                    raise ValueError(f"{case_id}: unmapped opaque extern type {tname}")
                continue
            sym = decl["name"]
            extern_symbols.append(sym)
            if sym not in exports:
                unbound.append(sym)
                continue
            bindings[sym] = str(exports[sym]["path"])
            out_lines.append(_emit_binding(decl, exports[sym]))
        return "\n".join(out_lines)

    text = extern_re.sub(repl_extern, text)

    if unbound:
        raise RuntimeError(
            f"Static symbol audit FAILED for {case_id} ({c_rel}): unbound extern C symbols: {unbound}"
        )

    # Ensure `main_0` exists and expose `pub fn run() -> ::core::ffi::c_int`.
    if "fn main_0(" not in text:
        raise RuntimeError(f"Expected c2rust to emit `main_0` for {case_id}")

    header = (
        f"// Auto-generated from Redox/relibc/tests/{c_rel} by tool/kmiri-c2mir/transpile.py.\n"
        f"// Do not edit by hand; re-run `python3 tool/kmiri-c2mir/transpile.py`.\n"
        f"#![allow(\n"
        f"    dead_code,\n"
        f"    non_camel_case_types,\n"
        f"    non_snake_case,\n"
        f"    non_upper_case_globals,\n"
        f"    unused_assignments,\n"
        f"    unused_mut,\n"
        f"    unused_parens,\n"
        f"    unused_unsafe,\n"
        f"    clippy::all\n"
        f")]\n\n"
    )
    footer = (
        "\npub fn run() -> ::core::ffi::c_int {\n"
        "    unsafe { main_0() }\n"
        "}\n"
    )

    audit = {
        "case_id": case_id,
        "source": f"tests/{c_rel}",
        "source_sha256": hashlib.sha256((TESTS_DIR / c_rel).read_bytes()).hexdigest(),
        "extern_symbols": sorted(set(extern_symbols)),
        "bindings": dict(sorted(bindings.items())),
        "unbound": unbound,
        "passed": len(unbound) == 0 and len(extern_symbols) > 0,
    }
    return header + text.strip() + "\n" + footer, audit


def transpile_all(check_only: bool = False) -> dict[str, dict]:
    WORK_ROOT.mkdir(parents=True, exist_ok=True)
    headers_dir = gen_headers.generate_headers(WORK_ROOT / "headers")
    clang_inc = clang_builtin_include()
    exports = scan_relibc_exports()

    stage_out = WORK_ROOT / "raw_c2rust"
    if stage_out.exists():
        shutil.rmtree(stage_out)
    stage_out.mkdir(parents=True)

    common_flags = [
        "-std=c11",
        "-U__linux__",
        "-U__GLIBC__",
        "-D__redox__=1",
        "-D__x86_64__=1",
        "-D__LP64__=1",
        "-nostdinc",
        "-isystem",
        str(headers_dir),
        "-isystem",
        str(clang_inc),
        "-I",
        str(TESTS_DIR),
        "-Wno-deprecated-declarations",
    ]

    compile_commands = []
    for case_id, c_rel, slug in PILOT_CASES:
        src_path = (TESTS_DIR / c_rel).resolve()
        if not src_path.is_file():
            raise FileNotFoundError(f"Missing C test source: {src_path}")
        # Step 1: Verify clean clang syntax check with Redox-only headers.
        subprocess.run(
            ["clang", *common_flags, "-fsyntax-only", str(src_path)],
            check=True,
        )
        # Copy each source under a unique basename so c2rust emits <slug>.rs without collisions.
        staged_src = WORK_ROOT / "src" / f"{slug}.c"
        staged_src.parent.mkdir(parents=True, exist_ok=True)
        # c2rust 0.22 does not support C11 _Generic inside test_helpers.h's UNEXP_IF
        # diagnostic format selector. Preserve the exact condition, fprintf(stderr, ...)
        # and _exit(EXIT_FAILURE) semantics via an equivalent macro override right after
        # including test_helpers.h, without modifying upstream C sources.
        src_text = src_path.read_text()
        unexp_override = (
            '\n#ifdef UNEXP_IF\n'
            '#undef UNEXP_IF\n'
            '#define UNEXP_IF(func, status, condition) \\\n'
            '    do { \\\n'
            '        if (status condition) { \\\n'
            '            fprintf(stderr, "%s:%s:%d: \'%s\' returned a non-standard value\\n", \\\n'
            '                __FILE__, __func__, __LINE__, #func); \\\n'
            '            _exit(EXIT_FAILURE); \\\n'
            '        } \\\n'
            '    } while (0)\n'
            '#endif\n'
        )
        src_text = re.sub(
            r'(#include\s+"(?:\.\./)*test_helpers\.h"[^\n]*)',
            lambda m: m.group(1) + unexp_override,
            src_text,
            count=1,
        )
        # Inject #line directive so __FILE__ and diagnostics preserve upstream relative path.
        staged_src.write_text(f'#line 1 "{c_rel}"\n' + src_text)
        compile_commands.append(
            {
                "directory": str(TESTS_DIR),
                "arguments": ["clang", *common_flags, "-c", str(staged_src)],
                "file": str(staged_src),
            }
        )

    cc_path = WORK_ROOT / "compile_commands.json"
    cc_path.write_text(json.dumps(compile_commands, indent=2) + "\n")

    # Step 2: Run c2rust-transpile on all pilot cases in one batch.
    subprocess.run(
        [
            "c2rust",
            "transpile",
            "--emit-no-std",
            "--emit-modules",
            "--fail-on-error",
            "--overwrite-existing",
            "--output-dir",
            str(stage_out),
            str(cc_path),
        ],
        check=True,
    )

    generated_files: dict[Path, str] = {}
    all_audits: dict[str, dict] = {}
    mod_lines = [
        "// Auto-generated multicall module for Phase 0 c2rust pilot tests.",
        "// Generated by tool/kmiri-c2mir/transpile.py.",
        "",
    ]

    for case_id, c_rel, slug in PILOT_CASES:
        raw_path = stage_out / f"{slug}.rs"
        if not raw_path.is_file():
            # c2rust sometimes writes under stage_out/src/<slug>.rs
            alt = stage_out / "src" / f"{slug}.rs"
            if alt.is_file():
                raw_path = alt
            else:
                raise FileNotFoundError(f"c2rust did not emit {raw_path} or {alt}")
        rewritten, audit = rewrite_transpiled_module(case_id, c_rel, raw_path.read_text(), exports)
        generated_files[OUT_DIR / f"{slug}.rs"] = rewritten
        all_audits[case_id] = audit
        mod_lines.append(f"pub mod {slug};")

    mod_lines.extend(
        [
            "",
            "pub fn run(case: &str) -> ::core::ffi::c_int {",
            "    match case {",
        ]
    )
    for case_id, _c_rel, slug in PILOT_CASES:
        mod_lines.append(f'        "{case_id}" => {slug}::run(),')
    mod_lines.extend(
        [
            '        _ => panic!("unknown c2mir case: {case}"),',
            "    }",
            "}",
            "",
        ]
    )
    generated_files[OUT_DIR / "mod.rs"] = "\n".join(mod_lines)
    generated_files[OUT_DIR / "static_bindings.json"] = (
        json.dumps(all_audits, indent=2, sort_keys=True) + "\n"
    )

    if check_only:
        mismatches = []
        for path, expected in generated_files.items():
            if not path.is_file() or path.read_text() != expected:
                mismatches.append(str(path.relative_to(ROOT)))
        if mismatches:
            raise SystemExit(
                f"c2mir generated files out of date: {', '.join(mismatches)}; "
                f"run `python3 tool/kmiri-c2mir/transpile.py`"
            )
        print(f"c2mir check OK: {len(PILOT_CASES)} cases, all static symbols bound to relibc::header")
        return all_audits

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    for path, content in generated_files.items():
        path.write_text(content)
    print(f"Transpiled {len(PILOT_CASES)} pilot cases into {OUT_DIR.relative_to(ROOT)}")
    for case_id, audit in all_audits.items():
        print(
            f"  - {case_id}: {len(audit['extern_symbols'])} extern symbols bound "
            f"({', '.join(audit['extern_symbols'])})"
        )
    return all_audits


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="verify tracked user-programs/redox/c2mir/ matches fresh transpilation",
    )
    args = parser.parse_args()
    transpile_all(check_only=args.check)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
