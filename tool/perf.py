#!/usr/bin/env python3
"""How long each kernel's own tests take under KMiri and natively on QEMU.

    tool/perf.py list
    tool/perf.py run [--suite S] [--mode native|kmiri] [--repeat N] [--nice N] [--mem-max M] OUT
    tool/perf.py summary OUT

The suites are in eval/perf/suites.toml: for each kernel, one batch of its own
tests and, for each mode, the command that runs that batch (from the
repository root, in `cwd`), optionally inside a Docker image (where QEMU is).
A suite's `count` pattern reads the number of tests that passed and failed
from the output (or a mode's `passed_line` and `failed_line` patterns match
one line per test, or the suite's `done` pattern says that all `tests`
passed), so that both modes are seen to run the same tests. A command has
PERF_ROOT (the repository) and PERF_RUN (a directory of its own) in its
environment. A command that runs its tests side by side prints
`PERF-SECS N`, the seconds of its tests summed; that is its time (the wall
clock is kept too). A mode
with `warmup = true` runs once untimed first (to build), then `--repeat`
times timed. Output: OUT/results.tsv (one line per timed run: seconds, peak
memory (none in Docker), tests passed/failed), OUT/summary.md (median seconds per mode and
the KMiri/native ratio), OUT/logs.
"""
import argparse
import csv
import os
import re
import statistics
import subprocess
import sys
import time
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SUITES = ROOT / "eval" / "perf" / "suites.toml"
COLS = ["suite", "kernel", "mode", "rep", "secs", "wall", "maxrss_mb", "rc", "passed", "failed", "log"]


def suites():
    return tomllib.loads(SUITES.read_text(encoding="utf-8"))["suite"]


def docker_prefix(image, host_toolchain=True):
    """Run in `image` as this user, with the repository and the toolchain's
    directories (and PERF_MOUNTS, colon-separated) at the same paths. Without
    host_toolchain the image keeps its own toolchain and environment: only
    the repository, PERF_MOUNTS and the PERF_* variables come in."""
    mounts = {str(ROOT)}
    for v in ("RUSTUP_HOME", "CARGO_HOME") if host_toolchain else ():
        if os.environ.get(v):
            mounts.add(os.path.realpath(os.environ[v]))
    mounts.update(m for m in os.environ.get("PERF_MOUNTS", "").split(":") if m)
    cmd = ["docker", "run", "--rm", "-i", "--user", f"{os.getuid()}:{os.getgid()}"]
    if os.path.exists("/dev/kvm"):
        cmd += ["--device", "/dev/kvm"]
    for m in sorted(mounts):
        cmd += ["-v", f"{m}:{m}"]
    for v in sorted(os.environ):
        if (host_toolchain and v in ("RUSTUP_HOME", "CARGO_HOME", "PATH", "HOME")) or v.startswith("PERF_"):
            cmd += ["-e", v]
    return cmd + [image]


def run_one(s, mode, m, log, a):
    cwd = ROOT / s.get("cwd", ".")
    cmd = ["bash", "-c", m["cmd"]]
    if m.get("image"):
        cmd = docker_prefix(m["image"], m.get("host_toolchain", True)) + ["bash", "-c", f"cd {cwd} && {m['cmd']}"]
    if a.mem_max:
        cmd = ["systemd-run", "--user", "--scope", "-q", "-p", f"MemoryMax={a.mem_max}",
               "-p", "MemorySwapMax=0"] + cmd
    if a.nice:
        cmd = ["nice", "-n", str(a.nice)] + cmd
    env = dict(os.environ, PERF_RUN=str(Path(log).with_suffix("")))
    Path(env["PERF_RUN"]).mkdir(parents=True, exist_ok=True)
    t0 = time.monotonic()
    with open(log, "wb") as f:
        f.write(f"$ {m['cmd']}\n".encode())
        f.flush()
        p = subprocess.Popen(cmd, cwd=cwd, env=env, stdout=f, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        try:
            _, status, ru = os.wait4(p.pid, 0)
        except KeyboardInterrupt:
            p.kill()
            raise
    secs = time.monotonic() - t0
    text = re.sub(r"\x1b\[[0-9;]*[A-Za-z]", "", Path(log).read_text(encoding="utf-8", errors="replace"))
    passed = failed = ""
    pat = m.get("count", s.get("count"))
    if s.get("done"):  # a batch that only says when it is done: all its tests passed
        if re.search(s["done"], text, re.M):
            passed, failed = str(s["tests"]), "0"
    elif m.get("passed_line"):  # one line per test
        passed = str(len(re.findall(m["passed_line"], text, re.M)))
        failed = str(len(re.findall(m["failed_line"], text, re.M)))
    elif pat:
        hits = list(re.finditer(pat, text, re.M))
        if hits:
            g = hits[-1].groupdict()
            passed, failed = g.get("passed", ""), g.get("failed", "")
    # A batch that runs its tests side by side reports their summed seconds.
    own = re.findall(r"^PERF-SECS ([0-9.]+)\s*$", text, re.M)
    # In Docker the peak is the client's, not the kernel's: none.
    rss = "" if m.get("image") else ru.ru_maxrss // 1024
    return (float(own[-1]) if own else secs), secs, rss, os.waitstatus_to_exitcode(status), passed, failed


def cmd_run(a):
    out = Path(a.out).resolve()
    (out / "logs").mkdir(parents=True, exist_ok=True)
    res = out / "results.tsv"
    new = not res.exists()
    with open(res, "a", encoding="utf-8", newline="") as f:
        w = csv.DictWriter(f, COLS, delimiter="\t")
        if new:
            w.writeheader()
        for s in suites():
            if a.suite and s["name"] not in a.suite:
                continue
            for mode in ("native", "kmiri"):
                m = s.get(mode)
                if not m or (a.mode and mode != a.mode):
                    continue
                base = out / "logs" / f"{s['name']}-{mode}"
                if m.get("warmup"):
                    print(f"[{time.strftime('%T')}] {s['name']} {mode} warmup", flush=True)
                    run_one(s, mode, m, f"{base}-warmup.log", a)
                for rep in range(1, a.repeat + 1):
                    log = f"{base}-{rep}.log"
                    secs, wall, rss, rc, p, fl = run_one(s, mode, m, log, a)
                    print(f"[{time.strftime('%T')}] {s['name']} {mode} #{rep}: {secs:.1f}s rc={rc} "
                          f"passed={p} failed={fl}", flush=True)
                    w.writerow({"suite": s["name"], "kernel": s["kernel"], "mode": mode, "rep": rep,
                                "secs": f"{secs:.1f}", "wall": f"{wall:.1f}", "maxrss_mb": rss, "rc": rc, "passed": p,
                                "failed": fl, "log": str(Path(log).relative_to(out))})
                    f.flush()
    return cmd_summary(a)


def cmd_summary(a):
    out = Path(a.out).resolve()
    with open(out / "results.tsv", encoding="utf-8", newline="") as f:
        rows = list(csv.DictReader(f, delimiter="\t"))
    info = {s["name"]: s for s in suites()}
    lines = ["# KMiri and native QEMU on the kernels' own tests\n\n",
             "Median wall-clock seconds of the timed runs (after an untimed build run where the suite has one); "
             "tests passed/failed as the suite's output reports them.\n\n",
             "| kernel | suite | tests | native s | KMiri s | KMiri/native | native passed/failed | KMiri passed/failed | runs |\n",
             "|---|---|---|---|---|---|---|---|---|\n"]
    for name, s in info.items():
        rs = [r for r in rows if r["suite"] == name]
        if not rs:
            continue
        med, pf = {}, {}
        for mode in ("native", "kmiri"):
            mr = [r for r in rs if r["mode"] == mode]
            if mr:
                med[mode] = statistics.median(float(r["secs"]) for r in mr)
                pf[mode] = f"{mr[-1]['passed'] or '?'}/{mr[-1]['failed'] or '?'}"
        ratio = f"{med['kmiri'] / med['native']:.0f}×" if len(med) == 2 and med["native"] else ""
        lines.append(f"| {s['kernel']} | {name} | {s.get('what', '')} | {med.get('native', 0):.1f} | "
                     f"{med.get('kmiri', 0):.1f} | {ratio} | {pf.get('native', '')} | {pf.get('kmiri', '')} | "
                     f"{len(rs)} |\n")
    (out / "summary.md").write_text("".join(lines), encoding="utf-8")
    sys.stdout.write("".join(lines))
    return 0


def cmd_list(a):
    for s in suites():
        print(f"{s['kernel']}\t{s['name']}\t{', '.join(m for m in ('native', 'kmiri') if m in s)}\t{s.get('what', '')}")
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("list")
    p = sub.add_parser("run")
    p.add_argument("--suite", action="append")
    p.add_argument("--mode", choices=["native", "kmiri"])
    p.add_argument("--repeat", type=int, default=3)
    p.add_argument("--nice", type=int, default=0)
    p.add_argument("--mem-max")
    p.add_argument("out")
    p = sub.add_parser("summary")
    p.add_argument("out")
    a = ap.parse_args()
    os.environ["PERF_ROOT"] = str(ROOT)
    return {"list": cmd_list, "run": cmd_run, "summary": cmd_summary}[a.cmd](a)


if __name__ == "__main__":
    sys.exit(main())
