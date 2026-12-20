#!/usr/bin/env python3
"""Self-test of ktest-par.py's check in native order, with a fake `cargo`.

    python3 tool/test-ktest-par.py

The fake kernel lists the tests a, b, c, d, e and runs the ones it is given (all
if none), in that order. Test b sets up state that lives as long as the kernel;
test c needs it and fails without it; test d fails after test a (as a test
that initializes what a initialized already); test e always fails. Split in two
shards (a, c, e and b, d), c fails in its shard and d passes in its own. The
check runs the tests before a failed one in a kernel of its own, in list order,
then the test: c passes there, e still fails, and d, run before e, fails.
"""
import os, subprocess, sys, tempfile

PAR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ktest-par.py")

FAKE_CARGO = r'''#!/usr/bin/env python3
import sys
tests = ["a", "b", "c", "d", "e"]
names = sys.argv[3:]  # cargo osdk miri NAME...
for t in tests:
    print(f"KTEST_LIST {t}", flush=True)
state = False
ran = set()
for t in [t for t in tests if not names or t in names]:
    print(f"test {t} ...", end="", flush=True)
    if t == "b":
        state = True
    failed = (t == "c" and not state) or (t == "d" and "a" in ran) or t == "e"
    ran.add(t)
    if failed:
        print(" FAILED", flush=True)
        print(f"KTEST_PANIC {t} :: assertion failed", flush=True)
        continue
    print(" ok", flush=True)
print("power off: Success", flush=True)
'''


def main():
    tmp = tempfile.mkdtemp(prefix="ktest-par-test-")
    bin_dir, crate, out = (os.path.join(tmp, d) for d in ("bin", "crate", "out"))
    os.makedirs(bin_dir)
    os.makedirs(crate)
    cargo = os.path.join(bin_dir, "cargo")
    with open(cargo, "w") as f:
        f.write(FAKE_CARGO)
    os.chmod(cargo, 0o755)
    env = dict(os.environ, PATH=bin_dir + os.pathsep + os.environ["PATH"], PER_TEST="2")
    subprocess.run([sys.executable, PAR, out, "2", crate + ":2"], env=env, check=True,
                   stdout=subprocess.DEVNULL)
    ledger = os.path.join(out, crate.strip("/").replace("/", "_"), "ledger.tsv")
    got = [tuple(l.rstrip("\n").split("\t")[:2]) for l in open(ledger)]
    want = [("a", "ok"), ("b", "ok"), ("c", "ok"), ("d", "FAILED"), ("e", "FAILED")]
    ok = got == want
    print(f"{'ok' if ok else 'FAILED'}: {got}" + ("" if ok else f", want {want}"))
    for l in open(ledger):
        print("   ", l.rstrip("\n"))
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
