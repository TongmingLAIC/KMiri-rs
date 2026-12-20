#!/usr/bin/env python3
"""Self-test of ktest-sweep.py with a fake `cargo` in place of `cargo osdk miri`.

    python3 tool/test-ktest-sweep.py

The fake kernel lists the tests a, b, c, d and runs the ones it is given (all
if none), in that order. Test a sets up state that lives as long as the kernel,
as the ext2 tests of aster_core set up the clocks with `init_for_ktest()`;
test c needs that state and fails without it, as `wait_timeout_while` does.
Test b stops the kernel: it makes no progress (TIMEOUT) or hits Undefined
Behavior (ABORT). The sweep must start a new kernel in which a runs again
before c, so c passes as in one native kernel that runs every test.
"""
import os, subprocess, sys, tempfile

SWEEP = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ktest-sweep.py")

FAKE_CARGO = r'''#!/usr/bin/env python3
import os, sys, time
tests = ["a", "b", "c", "d"]
names = sys.argv[3:]  # cargo osdk miri NAME...
for t in tests:
    print(f"KTEST_LIST {t}", flush=True)
state = False
for t in [t for t in tests if not names or t in names]:
    print(f"test {t} ...", end="", flush=True)
    if t == "a":
        state = True
    elif t == "b":
        if os.environ["FAKE_B"] == "hang":
            time.sleep(3600)
        print("\nerror: Undefined Behavior: fake", flush=True)
        sys.exit(1)
    elif t == "c" and not state:
        print(" FAILED", flush=True)
        print("KTEST_PANIC c :: called `Option::unwrap()` on a `None` value", flush=True)
        continue
    print(" ok", flush=True)
print("power off: Success", flush=True)
'''


def sweep(mode):
    tmp = tempfile.mkdtemp(prefix="ktest-sweep-test-")
    bin_dir, crate, out = (os.path.join(tmp, d) for d in ("bin", "crate", "out"))
    os.makedirs(bin_dir)
    os.makedirs(crate)
    cargo = os.path.join(bin_dir, "cargo")
    with open(cargo, "w") as f:
        f.write(FAKE_CARGO)
    os.chmod(cargo, 0o755)
    env = dict(os.environ, PATH=bin_dir + os.pathsep + os.environ["PATH"], FAKE_B=mode,
               PER_TEST="2")
    subprocess.run([sys.executable, SWEEP, crate, out], env=env, check=True,
                   stdout=subprocess.DEVNULL)
    rows = [l.rstrip("\n").split("\t") for l in open(os.path.join(out, "ledger.tsv"))]
    return [(r[0], r[1], r[2]) for r in rows if r[0] != "<runner>"]


def main():
    failed = False
    for mode, dead in (("hang", "TIMEOUT"), ("ub", "ABORT")):
        want = [("a", "ok", "run000"), ("b", dead, "run000"),
                ("c", "ok", "run001"), ("d", "ok", "run001")]
        got = sweep(mode)
        ok = got == want
        failed |= not ok
        print(f"{'ok' if ok else 'FAILED'}: b {dead}: {got}" + ("" if ok else f", want {want}"))
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
