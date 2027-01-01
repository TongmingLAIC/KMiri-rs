#!/usr/bin/env bash
# Check that either flow can return and free its heap before the other resumes.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../../kmiri"
export TMPDIR=$HOME/tmp/agents
mkdir -p "$TMPDIR"
miri=${MIRI:-$("$here/build.sh")}
export LD_LIBRARY_PATH="$(rustc --print sysroot)/lib:${LD_LIBRARY_PATH:-}"
sysroot=$(cargo miri setup --print-sysroot)
for first in child parent; do
    "$miri" --edition 2024 --sysroot "$sysroot" -Zmiri-tree-borrows \
        -Zkmiri-toml=dev/test_utils/user-flow.toml --cfg "first=\"$first\"" "$here/fork.rs"
done

# A positive read of the first byte cannot establish that the gap stayed uninitialized.
log=$(mktemp "$TMPDIR/fork-uninit.XXXXXXXX")
trap 'rm -f "$log"' EXIT
if "$miri" --edition 2024 --sysroot "$sysroot" -Zmiri-tree-borrows \
    -Zkmiri-toml=dev/test_utils/user-flow.toml --cfg check_uninit "$here/fork.rs" >"$log" 2>&1; then
    echo "child read an uninitialized heap byte" >&2
    exit 1
fi
grep -Fq 'flow 1: 57 returned 0' "$log"
grep -Fq 'memory is uninitialized at [0x1..0x2]' "$log"
