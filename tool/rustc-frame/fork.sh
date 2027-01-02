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
    "$miri" --edition 2024 --sysroot "$sysroot" -Zmiri-tree-borrows -Zmiri-provenance-gc=1 \
        -Zkmiri-toml=dev/test_utils/user-flow.toml --cfg "first=\"$first\"" "$here/fork.rs"
done

# Each negative case must fail for the expected reason after the child resumes.
log=$(mktemp "$TMPDIR/fork-negative.XXXXXXXX")
trap 'rm -f "$log"' EXIT
check_child_error() {
    if "$miri" --edition 2024 --sysroot "$sysroot" -Zmiri-tree-borrows -Zmiri-provenance-gc=1 \
        -Zkmiri-toml=dev/test_utils/user-flow.toml --cfg "$1" "$here/fork.rs" >"$log" 2>&1; then
        echo "child unexpectedly passed $1" >&2
        exit 1
    fi
    if ! grep -Fq 'flow 1: 57 returned 0' "$log" || ! grep -Fq "$2" "$log"; then
        cat "$log" >&2
        exit 1
    fi
}
check_child_error check_uninit 'memory is uninitialized at [0x1..0x2]'
check_child_error check_protector 'foreign write access would cause the protected tag'

# A worker forks while the original process leader stays suspended.
"$miri" --edition 2024 --sysroot "$sysroot" -Zmiri-tree-borrows -Zmiri-provenance-gc=1 \
    -Zkmiri-toml=dev/test_utils/user-flow.toml "$here/thread.rs"
