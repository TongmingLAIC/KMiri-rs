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
own CI do, else QEMU emulates (TCG) and the native times are longer); `until.sh` stops QEMU once the kernel prints that the batch is done.
Under KMiri the batch runs as the repository's tests run it. Each run's log
is kept, and the number of tests that passed and failed in each mode is read
from it, so a table row only compares runs of the same tests.

The image keeps Asterinas's firmware (OVMF) under `/root`, which the
container, running as this user, cannot read. Copy it out once and name the
copy:

    docker run --rm asterinas/dev:0.19.0-20261012 tar -C /root/ovmf -c release | tar -x -C DIR
    export PERF_OVMF_DIR=DIR/release      # PERF_* variables reach the container

The time from start to verdict of each PoC of the corpus is in the corpus
run's summary (`tool/corpus.py dist OUT`, eval/corpus/README.md).

| kernel | batch | native | KMiri |
|---|---|---|---|
| asterinas | the ktests of OSTD (`asterinas/ostd`) | `cargo osdk test`, one kernel | `tool/ktest-sweep.py`, as the regression runs them (a new kernel after a test that stops KMiri) |
| tock | the kernel tests of the KMiri test board (SHA-256, HMAC-SHA256, SipHash-2-4) | the board on `qemu-system-riscv64`, as `native.py` starts it | `cargo miri run` on the board |

BlueOS and DragonOS have no batch yet: their native builds need the kernels'
own toolchains (BlueOS's in the `zjpzjp/blueos` image, DragonOS's dev
environment), not in the Asterinas image.
