#!/bin/bash
# blueos-native.sh: BlueOS's unit-test kernel on QEMU (qemu_riscv64, debug),
# as its own build runs it (ninja kernel/kernel:run_unittest), in the BlueOS
# development image. The first time it makes its own tree (a worktree of the
# blueos/kernel submodule, at PERF_BLUEOS_DIR, default target/perf-blueos)
# and syncs its vendored crates with gnrt, as upstream does; the kernel's
# own tree is not used, its gnrt state belongs to KMiri's toolchain.
# Prints PERF-SECS: the seconds of the run, the build left out.
set -e
K=$PERF_ROOT/blueos/kernel
W=${PERF_BLUEOS_DIR:-$PERF_ROOT/target/perf-blueos}
O=out/qemu_riscv64.debug.dsc
export HOME=$W/home CARGO_HOME=$W/cargo GNRT_BIN=$W/tree/out/host-tools/gnrt
mkdir -p "$HOME" "$CARGO_HOME"
[ -e "$W/tree" ] || git -C "$K" worktree add -q --detach "$W/tree" HEAD
cd "$W/tree"
if [ ! -x "$GNRT_BIN" ]; then
    cargo install -q --locked --root "$W/gnrt" --path external/gnrt --bin gnrt
    mkdir -p out/host-tools && cp "$W/gnrt/bin/gnrt" "$GNRT_BIN"
fi
if [ ! -e "$O/build.ninja" ]; then
    "$GNRT_BIN" sync --all >"$W/gnrt-sync.log" 2>&1
    gn gen "$O" --args='board="qemu_riscv64" build_type="debug" syscall_mode="dsc"'
fi
ninja -C "$O" kernel/kernel:unittest_runner >/dev/null
s=$(date +%s.%N)
rc=0
ninja -C "$O" kernel/kernel:run_unittest || rc=$?
echo "PERF-SECS $(awk "BEGIN{print $(date +%s.%N) - $s}")"
exit $rc
