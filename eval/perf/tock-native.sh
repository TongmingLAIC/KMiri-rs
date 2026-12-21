#!/bin/bash
# tock-native.sh: the kernel tests of Tock's KMiri test board, natively on
# QEMU (qemu-system-riscv64, virt; no application). KMiri's board is for a
# machine that only KMiri has, so the native kernel is the board that these
# tests had on QEMU's virt machine before, in its own tree (a worktree of the
# tock submodule at the last commit with that board, at PERF_TOCK_DIR, default
# target/perf-tock): the same tests and kernel, on Tock's own RISC-V
# architecture and chip.
set -e
W=${PERF_TOCK_DIR:-$PERF_ROOT/target/perf-tock}
[ -e "$W/tree" ] || { mkdir -p "$W"; git -C "$PERF_ROOT/tock" worktree add -q --detach "$W/tree" e4e8aeb40; }
cd "$W/tree/boards/configurations/qemu_rv64_virt/qemu_rv64_virt-test-kernel-kmiri"
cargo build -q --release --target riscv64imac-unknown-none-elf
exec bash "$PERF_ROOT/eval/perf/until.sh" 'All tests finished\.|FAILED' 600 \
    /usr/local/qemu/bin/qemu-system-riscv64 -machine virt -semihosting -global driver=riscv-cpu,property=smepmp,value=true \
    -global virtio-mmio.force-legacy=false -display none -monitor none -serial stdio \
    -bios "$W/tree/target/riscv64imac-unknown-none-elf/release/qemu_rv64_virt-test-kernel-kmiri"
