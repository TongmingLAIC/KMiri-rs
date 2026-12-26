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
reached with interrupts on. A line that the tool cannot read is an error, and
so is a device's line as `--source` without `--hold`.
"""
import csv, os, subprocess, sys, tempfile

SWEEP = os.path.join(os.path.dirname(os.path.abspath(__file__)), "irq-sweep.py")

FAKE_KERNEL = r'''
import os, re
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
    at = tuple(int(re.search(rf"(?m)^{k} = (\d+)$", toml)[1]) for k in ("block", "statement"))
    print(f"KMiri IRQ: event=1 cpu=0 action=injected fn=f block={at[0]} statement={at[1]}")
    if at == (1, 0):
        print("error: Undefined Behavior: made up")
        raise SystemExit(1)
'''


def sweep(tmp, function, *options):
    """Runs the tool on `function`: its exit status, its output, and the verdict at each point."""
    out = os.path.join(tmp, "out-" + function + "".join(options))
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

    rc, text, points = sweep(tmp, "closed")
    assert (rc, points) == (0, {}), f"{rc} {points}\n{text}"
    assert "closed: 2 points, an interrupt can be delivered at 0" in text, text

    rc, text, points = sweep(tmp, "strange")
    assert rc != 0 and "cannot read every" in text, f"{rc} {points}\n{text}"

    rc, text, points = sweep(tmp, "f", "--source", "5")
    assert (rc, points) == (2, None) and "--source 5 needs --hold" in text, f"{rc} {points}\n{text}"
print("ok")
