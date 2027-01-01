#!/usr/bin/env python3
"""Sweep a function with one directed interrupt per run.

    tool/irq-sweep.py [options] OUT_DIR

KMiri delivers an interrupt between two statements. `[[irq.inject]]` in the
KMiri config puts one at a chosen point: before statement S of block B of a
function (kmiri/src/mirch/irq_points.rs). This tool tries every such point of
one function, each in a run of its own:

1. One run with `list_points` lists the points the function passes through.
2. For each point where an interrupt can be delivered, one run injects (or,
   with --hold, holds back until then) one interrupt at that point.
3. OUT_DIR/results.tsv has one line per point: block, statement, source
   location, how often the injection fired, the outcome (`ok`, `ub`, `panic`,
   `unsupported`, `machine`, `timeout`) and the first line of the report.

With --fork the runs of step 2 are branches of one run, which starts each where
the interrupt is due (`[snapshot] each_inject`, kmiri/src/snapshot.rs), so what
comes before the point runs once. The outcomes are the same.

That covers every way a single interrupt can fall into the function on the
path this program takes. It says nothing about other paths or about two
interrupts.

Options:
  --dir DIR         the test to run (required). Every worker runs in a copy
                    of it, made next to it (DIR.sweep-N) so that relative
                    paths in it still hold, and removed at the end.
  --toml FILE       the KMiri config to start from (required). It should not
                    inject interrupts by itself.
  --function NAME   a substring of the function's path (required), as
                    `list_points` prints it
  --exact           NAME is the whole path: sweep that function only, not
                    the others whose paths contain it (its closures)
  --occurrence N    inject when the point is reached for the Nth time
                    (default 1)
  --source S        the interrupt: `timer` (the default; it falls at a point
                    only while the timer is on), `ipi` or the number of a
                    device's interrupt line. The last two only with --hold: an
                    IPI that no CPU sent and an interrupt that no device raised
                    cannot arrive
  --hold            hold the machine's own interrupts of that source back
                    until the point is reached (`mode = "hold"`)
  --max-hold-steps N   with --hold: give up holding after N steps
  --points FILE     skip step 1: FILE has a `BLOCK STATEMENT` pair per line
  --flags FLAGS     more MIRIFLAGS (default: -Zmiri-tree-borrows)
  --cmd CMD         the shell command a run is, in the copy of DIR, with
                    $KMIRI_TOML the config of the run and $KMIRI_FLAGS the
                    flags (default: an Asterinas test, `cargo osdk miri test`)
  --fork            one run that forks at each point, instead of one from the
                    start for each: faster, needs Linux. A log then begins at
                    the point; what comes before is in OUT_DIR/fork.log
  -j N              runs at a time (default 4)
  --timeout SECS    for one run (default 1200); with --fork, for each branch
"""
import argparse, os, re, shutil, signal, subprocess, sys, threading
from collections import Counter

ASTERINAS_CMD = ('OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=$KMIRI_TOML '
                 '-Zmiri-permissive-provenance $KMIRI_FLAGS" cargo osdk miri test')
POINT = re.compile(r"KMiri IRQ point: fn=(.+?) block=(\d+) statement=(\d+) kind=(\S+) "
                   r"eligible=(\S+) span=(?:(\S+?):(\d+):(\d+): |no-location)")


def with_irq(toml, lines):
    """`toml` with `lines` added to its `[irq]` table (which it gets if it has none)."""
    if re.search(r"(?m)^\[irq\]\s*$", toml):
        return re.sub(r"(?m)^\[irq\]\s*$", "[irq]\n" + lines, toml, count=1)
    return toml + "\n[irq]\n" + lines + "\n"


def run(args, workdir, toml_path, log_path):
    env = dict(os.environ, KMIRI_TOML=toml_path, KMIRI_FLAGS=args.flags)
    with open(log_path, "wb") as log:
        try:
            return subprocess.run(args.cmd, shell=True, cwd=workdir, env=env, stdout=log,
                                  stderr=subprocess.STDOUT, timeout=args.timeout).returncode
        except subprocess.TimeoutExpired:
            return None


def outcome(rc, log_path):
    text = open(log_path, errors="replace").read()
    injected = len(re.findall(r"KMiri IRQ: .*action=injected", text))
    # Not only at the start of a line: the kernel may not have ended its last one.
    m = re.search(r"(?m)error: (Undefined Behavior: .*)$", text)
    if m:
        return injected, "ub", m.group(1)
    m = re.search(r"(?m)error: (unsupported operation: .*)$", text)
    if m:
        return injected, "unsupported", m.group(1)
    # The kernel broke a rule of the machine: about page frames, cached
    # translations, or the memory of devices.
    m = re.search(r"(?m)error: (machine rule violation \((?:frame|translation|dma)\): .*)$", text)
    if m:
        return injected, "machine", m.group(1)
    if rc is None:
        return injected, "timeout", ""
    if rc != 0:
        m = re.search(r"(?m)^.*(panicked at .*|abnormal termination.*)$", text)
        return injected, "panic", m.group(1) if m else f"exit status {rc}"
    return injected, "ok", ""


def fork(args, workdir, out, base, entries):
    """One run in which each of `entries`, `[[irq.inject]]` tables, is a branch. The outcomes."""
    branches = out + "/runs"
    toml_path = out + "/fork.toml"
    open(toml_path, "w").write(
        base + "".join(entries) + f'\n[snapshot]\neach_inject = true\ndir = "{branches}"\n'
        f"jobs = {args.j}\ntimeout_secs = {args.timeout}\n")
    rounds = len(entries) // args.j + 2
    env = dict(os.environ, KMIRI_TOML=toml_path, KMIRI_FLAGS=args.flags)
    timed_out = False
    with open(out + "/fork.log", "wb") as log:
        p = subprocess.Popen(args.cmd, shell=True, cwd=workdir, env=env, stdout=log,
                             stderr=subprocess.STDOUT, start_new_session=True)
        try:
            p.wait(args.timeout * rounds)
        except subprocess.TimeoutExpired:
            timed_out = True
        finally:
            # All that the command started, or it goes on and forks.
            if p.poll() is None:
                os.killpg(p.pid, signal.SIGKILL)
                p.wait()
    exits = {}
    if os.path.exists(branches + "/results.tsv"):
        for line in open(branches + "/results.tsv").read().splitlines()[1:]:
            name, status = line.split("\t")[:2]
            exits[name] = int(status) if status.isdigit() else None if status == "timeout" else status
    # A run that is out of time did not get to the end, nor did the branches it still had.
    if timed_out:
        exits.setdefault("base", None)
    log = open(out + "/fork.log", errors="replace").read()
    results = []
    for i in range(len(entries)):
        name = f"inject-{i}"
        if name in exits:
            results.append(outcome(exits[name], f"{branches}/{name}.log"))
        elif timed_out and os.path.exists(f"{branches}/{name}.log"):
            results.append(outcome(None, f"{branches}/{name}.log"))
        elif "base" in exits and (timed_out or f"branch={name} action=not-reached\n" in log):
            # The point is not reached: such a run is the one that forks, without any branch.
            results.append(outcome(exits["base"], out + "/fork.log"))
        else:
            sys.exit(f"the run that forks failed, see {out}/fork.log")
    return results


def main():
    ap = argparse.ArgumentParser(usage=__doc__, add_help=False)
    ap.add_argument("out")
    for name in ("--dir", "--toml", "--function"):
        ap.add_argument(name, required=True)
    ap.add_argument("--occurrence", type=int, default=1)
    ap.add_argument("--source", type=lambda s: s if s in ("timer", "ipi") else int(s),
                    default="timer")
    ap.add_argument("--hold", action="store_true")
    ap.add_argument("--exact", action="store_true")
    ap.add_argument("--max-hold-steps", type=int)
    ap.add_argument("--points")
    ap.add_argument("--fork", action="store_true")
    ap.add_argument("--flags", default="-Zmiri-tree-borrows")
    ap.add_argument("--cmd", default=ASTERINAS_CMD)
    ap.add_argument("-j", type=int, default=4)
    ap.add_argument("--timeout", type=int, default=1200)
    args = ap.parse_args()
    if args.source == "ipi" and not args.hold:
        ap.error("--source ipi needs --hold: an IPI that no CPU sent cannot arrive")
    if isinstance(args.source, int) and not args.hold:
        ap.error(f"--source {args.source} needs --hold: an interrupt that no device raised cannot arrive")
    out = os.path.abspath(args.out)
    os.makedirs(out + "/runs")
    base = open(args.toml).read()
    if args.fork and re.search(r"(?m)^\s*\[\[irq\.inject\]\]", base):
        sys.exit(f"--fork: {args.toml} has `[[irq.inject]]` entries of its own")

    source = os.path.abspath(args.dir)
    copies = []

    def copy(name):
        dst = f"{source}.sweep-{name}"
        # Fails if it is there: another sweep may be using it.
        os.mkdir(dst)
        copies.append(dst)
        shutil.copytree(source, dst, symlinks=True, dirs_exist_ok=True,
                        ignore=shutil.ignore_patterns("target", "miri_debugger.log"))
        # Miri writes this log into its working directory, gigabytes per run.
        os.symlink("/dev/null", dst + "/miri_debugger.log")
        return dst

    span = {}
    if args.points:
        points = [tuple(map(int, l.split()[:2])) for l in open(args.points) if l.strip()]
    else:
        toml_path = out + "/list.toml"
        open(toml_path, "w").write(with_irq(base, f'list_points = ["{args.function}"]\n'))
        list_dir = copy("list")
        rc = run(args, list_dir, toml_path, out + "/list.log")
        shutil.rmtree(list_dir)
        copies.remove(list_dir)
        seen = {}
        listed = open(out + "/list.log", errors="replace").read()
        if len(POINT.findall(listed)) != listed.count("KMiri IRQ point: "):
            sys.exit(f"cannot read every `KMiri IRQ point` line of {out}/list.log")
        for m in POINT.finditer(listed):
            fn, block, stmt, _kind, eligible, path, line, _col = m.groups()
            if args.exact and fn != args.function:
                continue
            # A point reached with interrupts on and also with them off (in a handler,
            # say) is listed once for each, in the order the program got there.
            point = (int(block), int(stmt))
            if eligible == "true" or point not in seen:
                # Code that the compiler made has no place in the source.
                place = f"{os.path.basename(path)}:{line}" if path else "no-location"
                seen[point] = (eligible == "true", place, fn)
        if not seen:
            sys.exit(f"no point of a function matching `{args.function}` was reached "
                     f"(exit status {rc}, see {out}/list.log)")
        fns = sorted({fn for _, _, fn in seen.values()})
        if len(fns) > 1:
            sys.exit(f"`{args.function}` matches several functions: {', '.join(fns)}")
        points = sorted(p for p, (eligible, _, _) in seen.items() if eligible)
        span = {p: s for p, (_, s, _) in seen.items()}
        print(f"{fns[0]}: {len(seen)} points, an interrupt can be delivered at {len(points)}", flush=True)

    inject = "".join(f"{k} = {v}\n" for k, v in (
        ("exact", "true" if args.exact else None),
        ("occurrence", args.occurrence),
        ("source", args.source if isinstance(args.source, int) else f'"{args.source}"'),
        ("mode", '"hold"' if args.hold else None), ("max_hold_steps", args.max_hold_steps),
    ) if v is not None)

    def entry(block, stmt):
        return (f'\n[[irq.inject]]\nfunction = "{args.function}"\nblock = {block}\n'
                f"statement = {stmt}\n" + inject)

    results, lock, todo = {}, threading.Lock(), list(points)

    def worker(index):
        workdir = copy(f"w{index}")
        while True:
            with lock:
                if not todo:
                    return
                block, stmt = todo.pop(0)
            name = f"b{block}-s{stmt}"
            toml_path = f"{out}/runs/{name}.toml"
            open(toml_path, "w").write(base + entry(block, stmt))
            rc = run(args, workdir, toml_path, f"{out}/runs/{name}.log")
            with lock:
                results[(block, stmt)] = outcome(rc, f"{out}/runs/{name}.log")
                print(f"{name}: {results[(block, stmt)][1]}", flush=True)

    try:
        if args.fork and points:
            outcomes = fork(args, copy("fork"), out, base, [entry(*p) for p in points])
            results = dict(zip(points, outcomes))
        else:
            threads = [threading.Thread(target=worker, args=(i,))
                       for i in range(min(args.j, len(points)))]
            for t in threads:
                t.start()
            for t in threads:
                t.join()
    finally:
        for dst in copies:
            shutil.rmtree(dst)

    with open(out + "/results.tsv", "w") as f:
        f.write("block\tstatement\tsource\tinjected\toutcome\treport\n")
        for p in points:
            injected, kind, report = results[p]
            f.write(f"{p[0]}\t{p[1]}\t{span.get(p, '')}\t{injected}\t{kind}\t{report}\n")
    # The blocks, with consecutive blocks of the same outcomes on one line.
    rows, blocks = [], sorted({b for b, _ in points})
    for b in blocks:
        c = Counter(results[p][1] if results[p][0] else "not reached" for p in points if p[0] == b)
        kinds = tuple(sorted(c))
        if rows and rows[-1][2] == kinds and rows[-1][1] == b - 1:
            rows[-1] = (rows[-1][0], b, kinds, rows[-1][3] + c)
        else:
            rows.append((b, b, kinds, c))
    print(f"\n{len(points)} points:", ", ".join(f"{n} {k}" for k, n in sorted(Counter(
        results[p][1] if results[p][0] else "not reached" for p in points).items())))
    for first, last, _, c in rows:
        name = f"block {first}" if first == last else f"blocks {first}-{last}"
        print(f"  {name}: " + ", ".join(f"{n} {k}" for k, n in sorted(c.items())))


if __name__ == "__main__":
    main()
