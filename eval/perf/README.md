# KMiri against native QEMU

`tool/perf.py` times each kernel's own tests under KMiri and natively on
QEMU, the same batch in both, so the evaluation can say how much slower KMiri
is on the tests a kernel already has:

    tool/perf.py list
    tool/perf.py run --repeat 3 --nice 19 --mem-max 16G OUT
    tool/perf.py run --suite ostd-ktests --mode kmiri OUT     # one suite, one mode
    tool/perf.py summary OUT

`suites.toml` has one batch per kernel. Natively the kernel runs on QEMU from
a Docker image (the Asterinas development image has QEMU for x86-64 and
RISC-V; KVM is used where this user may open `/dev/kvm`, as the kernels'
own CI do, else QEMU emulates (TCG) and the native times are longer);
`until.sh` stops QEMU once the kernel prints that the batch is done. Each
run's log is kept, and the number of tests that passed and failed in each
mode is read from it.

What the times mean:

- Both modes run the same tests. Tests that only one kernel has, or that do
  not end under KMiri, are not in the batch: `ostd-ktests.txt` lists the 206
  ktests of OSTD that both kernels have and that end within the regression's
  limit of 300 s. The two that both have but that take longer are the suites
  `ostd-mixed-granularity` and `ostd-map-preserves`, each alone in a kernel,
  run once, with an hour under KMiri; a table that shows the batch must show
  them too, else KMiri looks faster than it is.
- The time is the kernel's: from its first line to the end of the batch
  (`from` and `to` in `suites.toml`, the same in both modes). Building, the
  boot image, the firmware and loading the interpreter are not in it. For
  KMiri the summary gives the time from the command to that line in a column
  of its own, since its user waits for it.
- Native is QEMU. Without KVM it is QEMU's software emulation (TCG), much
  slower than the hardware, and the ratio is then smaller than against a real
  machine: say so wherever the numbers are used. How much slower depends on
  the test: on one machine that has both (KVM nested in WSL2, medians of
  three), TCG took 1.6 times as long as KVM for the batch of ktests alone and more
  than 20 times as long for each of the two slow ones. That is a ratio of its
  own: do not multiply it with a KMiri/TCG ratio measured on another machine.
  The summary names the accelerator of each row. Tock and BlueOS are RISC-V
  kernels, which an x86-64 machine can only emulate.
- For OSTD the time goes from the boot to the kernel's exit, and
  the summary splits it into boot, tests and cleanup (`begin` and `after`).
  The boot depends on the memory of the machine (256 MiB natively, the least
  with which the firmware loads the kernel, 64 MiB under KMiri), so the ratio
  of the tests alone says more than that of the whole. In the cleanup the
  test runner frees its tree of tests, which is quick natively and takes
  minutes under KMiri.
- The Tock batch takes a few milliseconds natively, about as fine as the tool
  can time lines of output: its ratio gives an order of magnitude, no more.
- For numbers to publish, run both modes on one machine, at least three times
  each (`--repeat 3`, the default), with nothing else on it: the summary has
  the median, the CPU and the load when the runs started.

The image keeps Asterinas's firmware (OVMF) under `/root`, which the
container, running as this user, cannot read. Copy it out once and name the
copy:

    docker run --rm asterinas/dev:0.19.0-20261012 tar -C /root/ovmf -c release | tar -x -C DIR
    export PERF_OVMF_DIR=DIR/release      # PERF_* variables reach the container

| kernel | batch | native | KMiri |
|---|---|---|---|
| asterinas | 206 ktests of OSTD (`asterinas/ostd`, `ostd-ktests.txt`) | `cargo osdk test`, one kernel | `cargo osdk miri`, one kernel, with the regression's options |
| asterinas | the two slow ktests of OSTD, each alone | the same | the same, stopped after about an hour |
| tock | the kernel tests of the KMiri test board (SHA-256, HMAC-SHA256, SipHash-2-4) | the same tests on the board they had on `qemu-system-riscv64` before KMiri had a machine of its own (`tock-native.sh`, in its own worktree) | `cargo miri run` on the board |
| blueos | the first 164 kernel unit tests (`kernel_unittest`), the same in both modes. After them comes `stress_mqueue`, which the `qemu_riscv64` board ignores, and soon `stress_trap`, whose inline assembly KMiri does not support. Natively 77 more follow; KMiri runs those too, but only one test per kernel (`blueos/run.sh sweep`: of the board's 240 tests 235 pass, 4 have undefined behavior, 1 is not supported) | the `qemu_riscv64` board in the BlueOS image (`blueos-native.sh`, in its own worktree) | `blueos/run.sh test` (the `kmiri` board) |
| dragonos | the kernel from its entry to the init program of `tools/kmiri` and the power-off | on `qemu-system-x86_64` (TCG), built with the toolchain the kernel pins (`dragonos-native.sh`, in its own worktree and rustup) | `tools/kmiri/run.sh` |

The DragonOS batch is not a test batch: DragonOS's own tests are user
programs or need self-test features, and under KMiri each is a run from the
kernel's entry; this batch times that common part. `PERF_QEMU_X86` names the
QEMU command where `qemu-system-x86_64` is not on the path.
