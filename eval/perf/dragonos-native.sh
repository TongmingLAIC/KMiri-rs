#!/bin/bash
# dragonos-native.sh: DragonOS natively on QEMU (x86_64, q35), from the kernel's
# entry to the init program of tools/kmiri and the power-off, as
# DragonOS/tools/kmiri/README.md runs it natively. The first time it makes its
# own tree (a worktree of the DragonOS submodule, at PERF_DRAGONOS_DIR, default
# target/perf-dragonos) and installs the toolchain the kernel pins
# (kernel/Makefile; not KMiri's) with a rustup of its own there. QEMU is
# qemu-system-x86_64 on the path, or the command in PERF_QEMU_X86 (run from the
# tree, e.g. a script that starts the one of a Docker image).
# Prints PERF-SECS: the seconds of the run, the build left out.
set -e
K=$PERF_ROOT/DragonOS
W=${PERF_DRAGONOS_DIR:-$PERF_ROOT/target/perf-dragonos}
mkdir -p "$W/root"/{dev,proc,sys}
export RUSTUP_HOME=$W/rustup CARGO_HOME=$W/cargo
export PATH=$CARGO_HOME/bin:/usr/local/sbin:/usr/local/bin:/usr/bin:/bin
unset RUSTUP_TOOLCHAIN MIRI_SYSROOT CARGO_TARGET_DIR RUSTFLAGS
if [ ! -x "$CARGO_HOME/bin/rustup" ]; then
    curl -sSfL -o "$W/rustup-init" \
        "${RUSTUP_UPDATE_ROOT:-https://static.rust-lang.org/rustup}/dist/x86_64-unknown-linux-gnu/rustup-init"
    chmod +x "$W/rustup-init"
    "$W/rustup-init" -q -y --no-modify-path --default-toolchain none --profile minimal
fi
[ -e "$W/tree" ] || git -C "$K" worktree add -q --detach "$W/tree" HEAD
cd "$W/tree"
# The initramfs with the init program, as tools/kmiri/run.sh makes it (made
# once: the kernel has it inside and is built again when it changes).
if [ ! "$W/initram.cpio.xz" -nt tools/kmiri/init.c ]; then
    gcc -static -nostdlib -fno-stack-protector -fno-pie -no-pie -O1 -o "$W/root/init" tools/kmiri/init.c
    (cd "$W/root" && find . | cpio -o -H newc > ../initram.cpio 2>/dev/null)
    xz --check=crc32 --lzma2=dict=512KiB -kf "$W/initram.cpio"
fi
rustup -q toolchain install "$(sed -n 's/^export TOOLCHAIN := +//p' kernel/Makefile)" --profile minimal -c rust-src
make -C kernel all ARCH=x86_64 KERNEL_FEATURES=initram INITRAM_PATH="$W/initram.cpio.xz" >"$W/build.log" 2>&1
# The memory of tools/kmiri/kmiri.toml (total_mem_size).
s=$(date +%s.%N)
rc=0
timeout 300 ${PERF_QEMU_X86:-qemu-system-x86_64} -machine q35,accel=tcg -m 128M -kernel bin/kernel/kernel.elf \
    -append console=ttyS0 -nographic -no-reboot </dev/null || rc=$?
echo
echo "PERF-SECS $(awk "BEGIN{print $(date +%s.%N) - $s}")"
exit $rc
