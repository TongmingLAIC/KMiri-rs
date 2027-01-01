# Commands to debug kmiri

```bash
# Build and run the kmiri docker image.
tool/run_docker.sh

# Install miri and osdk in the container.
cd /KMiri
tool/install_miri_osdk.sh
```

# Testing a change

Two tiers, both run by `tool/full-test.sh`:

- **Quick tier**, while iterating: `tool/pick-tests.py` looks at what changed
  since `origin/main` (here and in the `kmiri`, `asterinas` and `blueos/kernel`
  submodules) and picks the tests that change can reach: the UI tests and
  Asterinas tests of a device model, the ktests of a changed kernel crate, the
  test whose directory changed. A change in the interpreter core reaches every
  test; then it picks a smoke set from each part and says that the full tier is
  due before merging.

  ```bash
  tool/pick-tests.py                       # prints the plan
  tool/pick-tests.py --run OUT PREV_OUT    # runs it, compared with PREV_OUT
  ```

- **Full tier**, once before merging a change to the interpreter (or to OSTD,
  OSDK or a test configuration every test uses): `tool/full-test.sh OUT
  PREV_OUT` builds, runs the KMiri UI suites alone, then the Asterinas
  regression tests, the BlueOS unit tests (one kernel per test) and the
  Asterinas ktests (`tool/ktest-par.py`) side by side.

Both compare every test's outcome with the earlier run `PREV_OUT` (the last
full run on the same machine is the baseline; UI failures depend on the
machine), and write one line per part to `OUT/summary`, with its time and the
tests whose outcome changed. With `PREV_OUT` the Asterinas tests start longest
first and the ktests reuse its test lists and give its timed-out tests kernels
of their own.

The Asterinas tests, BlueOS tests and ktest kernels share one pool of `J` slots
(default 12). On a shared machine the run stays inside a systemd user scope
limited to `MEM_MAX` (default half of the RAM): if the tests need more, the
kernel kills one of them, not other users' programs, and the `END` line of the
summary counts such kills. A test starts only while there is memory for it
(`MEM_FREE`, `MEM_SLOT`). See the head of `full-test.sh` for all knobs; run it
with `nice` on a machine people work at.

Results and times are taken with one build of the interpreter: the one that
`make install` in `kmiri/` and `./miri install` give. It is optimized and has
no internal assertions, but an integer overflow in the interpreter stops it.
`make install DEBUG=--debug` (or `./miri install --debug`) installs the build
with the assertions, for work on the interpreter; it is about 20% slower, so
do not compare times between the two. The interpreter's own tests
(`./miri test`) always build and use the one with the assertions. A report
names the build by the SHA-256 of `miri`.

`full-test.sh` needs an environment whose rustup toolchain KMiri may be
installed into (`make install` puts `miri` into the `nightly-2026-11-16`
toolchain, whose `bin` must be on `PATH`), and the BlueOS requirements
(`blueos/README.md`). On a shared machine use a private `RUSTUP_HOME` (a copy
of the toolchain) and `CARGO_HOME`.

# Where must an interrupt arrive?

KMiri delivers an interrupt between two statements, and `[[irq.inject]]` in the
KMiri config puts one at a chosen point: before statement S of block B of a
function. `tool/irq-sweep.py` tries every such point of one function, each in
a run of its own with a single interrupt:

```bash
# Asterinas #4253: a timer interrupt in `VmSpace::activate` (the second call).
tool/irq-sweep.py --dir tests/vmspace-activate-irq --toml base.toml \
    --function VmSpace::activate --occurrence 2 -j 6 OUT
# 134 points: 3 not reached, 73 ok, 58 ub
#   blocks 0-2: 13 ok
#   blocks 3-4: 13 ub
#   blocks 6-10: 45 ub
#   ...
```

`base.toml` is the test's `kmiri.toml` without its own injection
(`random_injection_rate = 0.0`). `OUT/results.tsv` has one line per point.
The interrupt is the timer's by default, and `--source` names another: a
device's line by its number, or `ipi`. With `--hold`, the machine's own
interrupts of that source are held back until the point instead; a line and
`ipi` need it, as an interrupt that no device raised and an IPI that no CPU
sent cannot arrive. With `--fork`, one run forks at each point (`[snapshot]` in
the KMiri config), so what comes before the point runs once: the outcomes
are the same, and it takes a fraction of the time when most of a run is the boot.
See the head of the script for all options.

The sweep covers every way a single interrupt can fall into the function on
the path the program takes. It says nothing about other paths or about two
interrupts.

# What does a port change outside the arch layer?

`tool/port-audit.py` compares each kernel fork (the submodule as checked out)
with the upstream commit it is based on (`tool/port-audit.toml`) and prints
the port table: the arch layer's files and lines, the entry/board crates,
and every line outside the arch layer where the fork tests the KMiri
configuration, each put into one of six classes by the rules in the same file:

- switch: the arch layer, the KMiri entry, or KMiri's version of a function that
  the kernel has once per architecture is selected here;
- realarch: a condition of the kernel's own that selects one real architecture;
  KMiri is taken out of it and goes where the other architectures go;
- memory: a direct KMiri primitive call at an allocator, process-memory, or DMA
  boundary. The call is guarded by the kernel's KMiri configuration;
- cut: a hardware cut or a logic change;
- test: tests and debugging aids;
- lint: an attribute that only silences a warning.

```bash
git submodule update --init asterinas DragonOS tock blueos/kernel
tool/port-audit.py --md OUT.md --tsv OUT.tsv   # table on stdout, sites in OUT
tool/port-audit.py --kernel tock --fetch       # base = merge base with upstream
```

Changed code outside the arch layer in a hunk without any marker is counted as
unconditional: it changes the native build too, and `[[plain]]` in the config
gives the reason for each such file. A site without a rule, a file without a
reason, and a rule that matches nothing make the script exit with status 1:
decide, and write the reason into `tool/port-audit.toml`. A shallow submodule
lacks the upstream base; `--fetch` gets it.

Only the arch layer may name KMiri's hardware and control primitives (such as
`kern_miri_power_off`). Memory-accounting primitives are the exception by
design: the allocator, process-memory, and DMA code calls the primitive at the
actual ownership boundary, while the declaration and KMiri-specific ABI remain
in the arch layer or the kernel's KMiri module. The script still fails if
unrelated code names a KMiri module or primitive. The few places where KMiri
needs other code than hardware are listed as memory, switches, or cuts.
`tool/test-port-audit.py` is the self-test; CI runs only that, so run the audit
itself after a change to a kernel.
`tool/test-blueos-run.py` exercises the BlueOS runner's completion-status gate
with normal, unsupported, timeout, and UB outcomes.

# Is a port layer free of real hardware?

A kernel's port layer (`arch/miri`, `arch/kmiri`, and the KMiri board where
there is one) uses KMiri's primitives and nothing of a real processor.
`tool/port-neutral.py` checks it: no file of a native architecture is reused,
no inline assembly, no name of a register, an instruction, an interrupt
controller, a timer or an x86 port.

```bash
tool/port-neutral.py                                      # the submodules
tool/port-neutral.py --kernel tock --tree tock=DIR --list # a checkout elsewhere, every site
```

Exit status 0 means nothing is left. `tool/port-neutral.toml` has the
directories, the names and the exceptions. A name that the kernel's code
outside the layer demands gets an exception with its reason:

```toml
[[allow]]
kernel = "dragonos"
path = "kernel/src/arch/kmiri/*"
names = ["PortIOArch"]
why = "the trait `CurrentPortIOArch` must implement; ports read 0, writes are ignored"
```

An exception that matches nothing is an error. The check reads the source, so
it does not see hardware behind a neutral name, such as the address of a
device written as a number.
