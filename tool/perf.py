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
environment.

The time of a run is the kernel's, not the command's (which also builds,
makes the boot image, runs the firmware or loads the interpreter): from the
first line of the output that matches `from` to the first after it that
matches `to`, both patterns of the suite or of one mode; only the tests
between them count. A run that never gets to `to` took longer than the time
the summary gives with a `>`. `begin` and `after` match the lines before the
first and after the last test: the boot before `begin` and the cleanup after
`after` are in the time, and the summary also gives them on their own. What
comes before the kernel's first line is not in the time; the summary gives it
for KMiri, whose user waits for it.

The native runs are QEMU's software emulation (TCG) unless the command prints
`PERF-ACCEL KVM`.

A mode with `warmup = true` runs once untimed first (to build), then
`--repeat` times timed (a suite's own `repeat` is the most it runs). Output:
OUT/results.tsv (one line per timed run: seconds before the kernel's first
line, seconds, those of the boot and the cleanup, the command's wall clock, peak memory (none in Docker), the load of
the machine when it started, tests passed/failed), OUT/summary.md (median
seconds per mode and the KMiri/native ratio), OUT/logs (the output of each
run, and in .times the seconds at which each of its lines came).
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
COLS = ["suite", "kernel", "mode", "accel", "rep", "start", "secs", "complete", "boot", "cleanup", "wall", "maxrss_mb", "load", "rc",
        "passed", "failed", "log"]
ANSI = re.compile(r"\x1b(\[[0-9;?=]*[A-Za-z]|c)")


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
    lines = []  # (seconds since the command started, line)
    with open(log, "wb") as f:
        f.write(f"$ {m['cmd']}\n".encode())
        p = subprocess.Popen(cmd, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                             stdin=subprocess.DEVNULL)
        try:
            for raw in p.stdout:
                lines.append((time.monotonic() - t0, ANSI.sub("", raw.decode("utf-8", "replace")).strip("\r\n")))
                f.write(raw)
                f.flush()
            _, status, ru = os.wait4(p.pid, 0)
        except KeyboardInterrupt:
            p.kill()
            raise
    wall = time.monotonic() - t0
    Path(log).with_suffix(".times").write_text("".join(f"{t:.3f}\n" for t, _ in lines))

    def first(key, start):
        pat = m.get(key, s.get(key))
        return next((i for i in range(start, len(lines)) if pat and re.search(pat, lines[i][1])), None)

    i = first("from", 0)
    if i is None:  # the kernel never started
        return dict(accel="", start="", secs="", complete="no", boot="", cleanup="", wall=f"{wall:.1f}", maxrss_mb="",
                    rc=os.waitstatus_to_exitcode(status), passed="", failed="")
    j = first("to", i)
    b, k = first("begin", i), first("after", i)
    end = wall if j is None else lines[j][0]
    boot = "" if b is None else f"{lines[b][0] - lines[i][0]:.3f}"
    cleanup = "" if k is None or j is None else f"{end - lines[k][0]:.3f}"
    text = "\n".join(line for _, line in lines[i:None if j is None else j + 1])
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
    accel = [line.split()[1] for _, line in lines if re.match(r"PERF-ACCEL \w", line)] or ["TCG"]
    # In Docker the peak is the client's, not the kernel's: none.
    return dict(accel=accel[0] if mode == "native" else "", start=f"{lines[i][0]:.3f}", secs=f"{end - lines[i][0]:.3f}", complete="no" if j is None else "yes", boot=boot,
                cleanup=cleanup, wall=f"{wall:.1f}", maxrss_mb="" if m.get("image") else ru.ru_maxrss // 1024,
                rc=os.waitstatus_to_exitcode(status), passed=passed, failed=failed)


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
                for rep in range(1, min(a.repeat, s.get("repeat", a.repeat)) + 1):
                    log = f"{base}-{rep}.log"
                    load = f"{os.getloadavg()[0]:.1f}"
                    r = run_one(s, mode, m, log, a)
                    print(f"[{time.strftime('%T')}] {s['name']} {mode} #{rep}: {r['secs']}s complete={r['complete']} "
                          f"rc={r['rc']} passed={r['passed']} failed={r['failed']}", flush=True)
                    w.writerow({"suite": s["name"], "kernel": s["kernel"], "mode": mode, "rep": rep, "load": load,
                                "log": str(Path(log).relative_to(out)), **r})
                    f.flush()
    return cmd_summary(a)


def cpu():
    names = re.findall(r"^model name\s*: (.*)$", Path("/proc/cpuinfo").read_text(), re.M)
    return f"{names[0] if names else 'unknown CPU'}, {os.cpu_count()} CPUs"


def num(x):
    """Three significant digits, no fraction from 100 on."""
    return f"{x:.0f}" if x >= 100 else f"{x:.3g}"


def cmd_summary(a):
    out = Path(a.out).resolve()
    with open(out / "results.tsv", encoding="utf-8", newline="") as f:
        rows = list(csv.DictReader(f, delimiter="\t"))
    loads = [float(r["load"]) for r in rows]
    lines = ["# KMiri and native QEMU on the kernels' own tests\n\n",
             "Median seconds of the timed runs, from the kernel's first line to the end of the batch, the same tests in "
             "both; `>`: stopped before the end. Where the kernel boots and cleans up around its tests, the parts are "
             "given as boot + tests + cleanup. Native is QEMU: TCG is its software emulation, which is much slower than "
             "the hardware (KVM), so against TCG the ratio is smaller than against a real machine. Not in the KMiri "
             "seconds: from the command to the kernel's first line (building, if nothing is built yet, and loading), "
             f"in a column of its own.\n\nMachine: {cpu()}, load at the start of the runs "
             f"{min(loads):.0f}-{max(loads):.0f}.\n\n",
             "| kernel | suite | tests | native on QEMU | native s | KMiri s | KMiri/native | KMiri/native, tests only | "
             "KMiri, command to first line s | "
             "native passed/failed | KMiri passed/failed | runs native/KMiri |\n",
             "|---|---|---|---|---|---|---|---|---|---|---|---|\n"]
    for s in suites():
        rs = {mode: [r for r in rows if r["suite"] == s["name"] and r["mode"] == mode and r["secs"]]
              for mode in ("native", "kmiri")}
        if not any(rs.values()):
            continue
        over = {k: ">" if any(r["complete"] != "yes" for r in v) else "" for k, v in rs.items()}

        def med(mode, f):
            return statistics.median(f(r) for r in rs[mode])

        def total(r):
            return float(r["secs"])

        def tests(r):
            return float(r["secs"]) - float(r["boot"] or 0) - float(r["cleanup"] or 0)

        def seconds(mode):
            if not rs[mode]:
                return ""
            text = over[mode] + num(med(mode, total))
            if any(r["boot"] or r["cleanup"] for r in rs[mode]):
                text += (f" ({num(med(mode, lambda r: float(r['boot'] or 0)))} + {over[mode]}{num(med(mode, tests))} + "
                         f"{num(med(mode, lambda r: float(r['cleanup'] or 0)))})")
            return text

        def ratio(f):
            if not all(rs.values()) or not med("native", f):
                return ""
            return over["kmiri"] + num(med("kmiri", f) / med("native", f)) + "×"

        def counts(mode):
            return f"{rs[mode][-1]['passed'] or '?'}/{rs[mode][-1]['failed'] or '?'}" if rs[mode] else ""

        lines.append("| " + " | ".join(
            [s["kernel"], s["name"], s.get("what", ""), "/".join(sorted({r["accel"] for r in rs["native"]})),
             seconds("native"), seconds("kmiri"), ratio(total), ratio(tests),
             num(med("kmiri", lambda r: float(r["start"]))) if rs["kmiri"] else "",
             counts("native"), counts("kmiri"), f"{len(rs['native'])}/{len(rs['kmiri'])}"]) + " |\n")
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
