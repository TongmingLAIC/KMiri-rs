#!/usr/bin/env python3
"""Self-test of irq-sweep.py with a fake kernel in place of KMiri.

    python3 tool/test-irq-sweep.py

The fake kernel passes through six points of the function `f` and lists them as
KMiri does: once for each state of the interrupt flag it gets there in. The
sweep must inject at every point that is ever reached with interrupts on:

- 0/0 is reached with interrupts on, 0/1 first with them on, then off;
- 1/0 is reached with them off first (a handler calls `f` before the program
  does), then on;
- 1/1 is reached with them on and has no place in the source;
- 2/0 is only reached with them off: no interrupt can be delivered there;
- 2/1 is reached with them off first, then on, and has no place in the source.

An interrupt at 1/0 is Undefined Behavior, so a sweep that drops that point
reports a clean function. In a second function, `closed`, no point is ever
reached with interrupts on. With `--fork`, where one run has all the points and
writes a log and an exit status for each, the results are the same, also for a
point that is not reached, a panic and a branch that ran out of time. A line that
the tool cannot read is an error, and
so is a device's line as `--source` without `--hold`.
"""
import csv, os, subprocess, sys, tempfile

SWEEP = os.path.join(os.path.dirname(os.path.abspath(__file__)), "irq-sweep.py")

FAKE_KERNEL = r'''
import os, re, time
toml = open(os.environ["KMIRI_TOML"]).read()
lists = {
    "f": [(0, 0, "true", "f.rs:1:1: 1:2"), (0, 1, "true", "f.rs:2:1: 2:2"), (1, 0, "false", "f.rs:3:1: 3:2"),
          (2, 0, "false", "f.rs:4:1: 4:2"), (2, 1, "false", "no-location"), (0, 1, "false", "f.rs:2:1: 2:2"),
          (1, 0, "true", "f.rs:3:1: 3:2"), (1, 1, "true", "no-location"), (2, 1, "true", "no-location")],
    "closed": [(0, 0, "false", "f.rs:9:1: 9:2"), (0, 1, "false", "no-location")],
    "strange": [(0, 0, "true", "f.rs")],
}
listed = re.search(r'list_points = \["(\w+)"\]', toml)
if listed:
    for block, stmt, eligible, span in lists[listed[1]]:
        print(f"KMiri IRQ point: fn={listed[1]} block={block} statement={stmt} kind=statement "
              f"eligible={eligible} span={span}")
else:
    entries = re.findall(r"\[\[irq.inject\]\][^\[]*", toml)
    snapshot = re.search(r'\[snapshot\]\neach_inject = true\ndir = "(.*)"\njobs = (\d+)\ntimeout_secs = (\d+)\n', toml)
    assert (len(entries) == 1) != bool(snapshot), toml
    ends = []
    stuck = False
    for i, entry in enumerate(entries):
        at = tuple(int(re.search(rf"(?m)^{k} = (\d+)$", entry)[1]) for k in ("block", "statement"))
        text, status = "", 0
        if at != (7, 7):
            text = f"KMiri IRQ: event=1 cpu=0 action=injected fn=f block={at[0]} statement={at[1]}\n"
        if at == (1, 0):
            text, status = text + "a line without an enderror: Undefined Behavior: made up\n", 1
        if at == (3, 0):
            text, status = text + "thread 'main' panicked at f.rs:5:1:\n", 101
        if at == (3, 1) or at == (7, 7) and 'function = "stuck"' in entry:
            status = "timeout"
        if not snapshot:
            print(text, end="", flush=True)
            if status == "timeout":
                time.sleep(100)
            raise SystemExit(status)
        if text:
            open(f"{snapshot[1]}/inject-{i}.log", "w").write(text)
            ends.append(f"inject-{i}\t{status}\t5\t100\n")
        elif 'function = "broken"' not in entry:
            stuck |= status == "timeout"
            print(f"KMiri snapshot: branch=inject-{i} action=not-reached")
    with open(snapshot[1] + "/results.tsv", "w") as results:
        results.write("branch\texit\tcollected_ms\tblock\n" + "".join(ends))
        results.flush()
        if stuck:
            time.sleep(100)
        results.write("base\t0\t9\t0\n")
    raise SystemExit(1)
'''


def sweep(tmp, function, *options):
    """Runs the tool on `function`: its exit status, its output, and the verdict at each point."""
    out = os.path.join(tmp, "out-" + function + "".join(options).replace("/", "_"))
    p = subprocess.run([sys.executable, SWEEP, out, "--dir", os.path.join(tmp, "kernel"),
                        "--toml", os.path.join(tmp, "base.toml"), "--function", function,
                        "--exact", "--cmd", f"{sys.executable} kernel.py", *options], capture_output=True, text=True)
    try:
        with open(out + "/results.tsv") as f:
            points = {(int(r["block"]), int(r["statement"])): (r["source"], r["injected"], r["outcome"])
                      for r in csv.DictReader(f, delimiter="\t")}
    except FileNotFoundError:
        points = None
    return p.returncode, p.stdout + p.stderr, points


with tempfile.TemporaryDirectory() as tmp:
    os.mkdir(os.path.join(tmp, "kernel"))
    open(os.path.join(tmp, "kernel", "kernel.py"), "w").write(FAKE_KERNEL)
    open(os.path.join(tmp, "base.toml"), "w").write("[irq]\ntrace = false\n")

    rc, text, points = sweep(tmp, "f")
    expected = {(0, 0): ("f.rs:1", "1", "ok"), (0, 1): ("f.rs:2", "1", "ok"), (1, 0): ("f.rs:3", "1", "ub"),
                (1, 1): ("no-location", "1", "ok"), (2, 1): ("no-location", "1", "ok")}
    assert (rc, points) == (0, expected), f"{rc} {points}\n{text}"
    assert "f: 6 points, an interrupt can be delivered at 5" in text, text

    rc, text, points = sweep(tmp, "f", "--fork")
    assert (rc, points) == (0, expected), f"{rc} {points}\n{text}"

    # The same at given points, among them one that is not reached.
    given = os.path.join(tmp, "points")
    open(given, "w").write("0 0\n1 0\n3 0\n3 1\n7 7\n")
    alone = sweep(tmp, "f", "--points", given, "--timeout", "3")
    forked = sweep(tmp, "f", "--points", given, "--timeout", "3", "--fork")
    assert alone[2] == forked[2], f"{alone}\n{forked}"
    assert forked[0] == 0 and [p[1:] for p in forked[2].values()] == [
        ("1", "ok"), ("1", "ub"), ("1", "panic"), ("1", "timeout"), ("0", "ok")], forked

    # Without the interrupt the program does not end: only that point is a timeout.
    open(given, "w").write("0 0\n1 0\n7 7\n")
    alone = sweep(tmp, "stuck", "--points", given, "--timeout", "2")
    forked = sweep(tmp, "stuck", "--points", given, "--timeout", "2", "--fork")
    assert alone[2] == forked[2], f"{alone}\n{forked}"
    assert [p[2] for p in forked[2].values()] == ["ok", "ub", "timeout"], forked

    # A branch that did not start is not a point that is not reached.
    rc, text, points = sweep(tmp, "broken", "--points", given, "--fork")
    assert rc != 0 and points is None and "the run that forks failed" in text, f"{rc} {points}\n{text}"

    # The entries of the config itself would be taken for the points.
    own = os.path.join(tmp, "own.toml")
    open(own, "w").write('[[irq.inject]]\nfunction = "g"\nblock = 0\n')
    rc, text, points = sweep(tmp, "own", "--toml", own, "--points", given, "--fork")
    assert rc != 0 and points is None and "entries of its own" in text, f"{rc} {points}\n{text}"

    # The copy that another sweep of the same test uses stays.
    other = os.path.join(tmp, "kernel.sweep-fork")
    os.mkdir(other)
    rc, text, points = sweep(tmp, "taken", "--points", given, "--fork")
    assert rc != 0 and points is None and os.path.isdir(other), f"{rc} {points}\n{text}"
    os.rmdir(other)

    # No copy of the test is left behind.
    left = [name for name in os.listdir(tmp) if ".sweep-" in name]
    assert not left, left

    rc, text, points = sweep(tmp, "closed")
    assert (rc, points) == (0, {}), f"{rc} {points}\n{text}"
    assert "closed: 2 points, an interrupt can be delivered at 0" in text, text

    rc, text, points = sweep(tmp, "strange")
    assert rc != 0 and "cannot read every" in text, f"{rc} {points}\n{text}"

    rc, text, points = sweep(tmp, "f", "--source", "5")
    assert (rc, points) == (2, None) and "--source 5 needs --hold" in text, f"{rc} {points}\n{text}"
print("ok")
