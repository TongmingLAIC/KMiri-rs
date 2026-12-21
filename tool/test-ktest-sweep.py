#!/usr/bin/env python3
"""Self-test of ktest-sweep.py with a fake `cargo` in place of `cargo osdk miri`.

    python3 tool/test-ktest-sweep.py

The fake kernel lists the tests a, x, b, c, d and runs the ones it is given
(all if none), in that order; like the runner, it exits non-zero when a test
failed. Test a sets up state that lives as long as the kernel, as the ext2
tests of aster_core set up the clocks with `init_for_ktest()`; test c needs
that state and fails without it, as `wait_timeout_while` does. Test x always
fails. Test b stops the kernel: it makes no progress (TIMEOUT) or hits
Undefined Behavior (ABORT). The sweep must start a new kernel in which a runs
again before c, so c passes as in one native kernel that runs every test, and
x, run again there, fails again without a `<runner>` line for it. After the
last test the kernel takes longer to exit than a test may take, as the runner
does when it frees a long list of tests: no `<runner>` line for that either.
A kernel that never exits is killed after BUILD_TIMEOUT and does get that line,
RUNNER-stuck; the results of its tests stay.
"""
import os, subprocess, sys, tempfile

SWEEP = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ktest-sweep.py")

FAKE_CARGO = r'''#!/usr/bin/env python3
import os, sys, time
tests = ["a", "x", "b", "c", "d"]
names = sys.argv[3:]  # cargo osdk miri NAME...
for t in tests:
    print(f"KTEST_LIST {t}", flush=True)
state, failed = False, False
for t in [t for t in tests if not names or t in names]:
    print(f"test {t} ...", end="", flush=True)
    if t == "a":
        state = True
    elif t == "b":
        if os.environ["FAKE_B"] == "hang":
            time.sleep(3600)
        print("\nerror: Undefined Behavior: fake", flush=True)
        sys.exit(1)
    elif t == "x" or (t == "c" and not state):
        print(" FAILED", flush=True)
        print(f"KTEST_PANIC {t} :: called `Option::unwrap()` on a `None` value", flush=True)
        failed = True
        continue
    print(" ok", flush=True)
print("\ntest result: done.", flush=True)
# More than PER_TEST and the sweep's polling interval, or forever.
time.sleep(8 if os.environ["FAKE_EXIT"] == "slow" else 3600)
if failed:
    sys.exit(1)
print("power off: Success", flush=True)
'''


def sweep(mode, fake_exit, build_timeout):
    tmp = tempfile.mkdtemp(prefix="ktest-sweep-test-")
    bin_dir, crate, out = (os.path.join(tmp, d) for d in ("bin", "crate", "out"))
    os.makedirs(bin_dir)
    os.makedirs(crate)
    cargo = os.path.join(bin_dir, "cargo")
    with open(cargo, "w") as f:
        f.write(FAKE_CARGO)
    os.chmod(cargo, 0o755)
    env = dict(os.environ, PATH=bin_dir + os.pathsep + os.environ["PATH"], FAKE_B=mode,
               FAKE_EXIT=fake_exit, PER_TEST="2", BUILD_TIMEOUT=build_timeout)
    subprocess.run([sys.executable, SWEEP, crate, out], env=env, check=True,
                   stdout=subprocess.DEVNULL)
    rows = [l.rstrip("\n").split("\t") for l in open(os.path.join(out, "ledger.tsv"))]
    return [(r[0], r[1], r[2]) for r in rows]


def main():
    failed = False
    for mode, dead, fake_exit, build_timeout, runner in (
            ("hang", "TIMEOUT", "slow", "60", []), ("ub", "ABORT", "slow", "60", []),
            ("ub", "ABORT", "never", "5", [("<runner>", "RUNNER-stuck", "run001")])):
        want = [("a", "ok", "run000"), ("x", "FAILED", "run000"), ("b", dead, "run000"),
                ("c", "ok", "run001"), ("d", "ok", "run001")] + runner
        got = sweep(mode, fake_exit, build_timeout)
        ok = got == want
        failed |= not ok
        print(f"{'ok' if ok else 'FAILED'}: b {dead}, exit {fake_exit}: {got}" + ("" if ok else f", want {want}"))
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
