#!/usr/bin/env bash
# Exercise a real suspended Rust user flow. The original stack is discarded
# before the kernel returns, so reaching EXIT requires valid copied frames.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../../kmiri"
export TMPDIR=$HOME/tmp/agents
mkdir -p "$TMPDIR"
work=$(mktemp -d "$TMPDIR/restore.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
miri=${MIRI:-$("$here/build.sh")}
export LD_LIBRARY_PATH="$(rustc --print sysroot)/lib:${LD_LIBRARY_PATH:-}"
KMIRI_VERIFY_FRAME_RESTORE=1 "$miri" --edition 2024 \
    --sysroot "$(cargo miri setup --print-sysroot)" -Zmiri-tree-borrows \
    -Zkmiri-toml=dev/test_utils/user-flow.toml tests/pass/kmiri/user-flow-heap.rs 2>&1 | tee "$work/output"
grep -Ex '\[kmiri snapshot\] restored ([2-9]|[1-9][0-9]+) frames' "$work/output" >/dev/null
grep -Fx '[kmiri user] flow 0: 123 returned 7' "$work/output" >/dev/null
grep -F '[kmiri user] flow 0: syscall 60(' "$work/output" >/dev/null
