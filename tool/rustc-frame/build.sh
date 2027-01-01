#!/usr/bin/env bash
# Build a private copy of rustc_const_eval against the installed rustc_driver.
# Cargo fingerprints the workspace wrapper separately from ordinary Miri builds.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../../kmiri"
export RUSTUP_TOOLCHAIN=nightly-2026-11-16
sysroot=$(rustc --print sysroot)
src=$sysroot/lib/rustlib/rustc-src/rust/compiler/rustc_const_eval
rustc -Vv | grep -Fx 'commit-hash: 5f4effd579500175af844241eb179e756190f1e7' >/dev/null || {
    echo 'Unexpected rustc revision' >&2
    exit 1
}
test -f "$src/src/lib.rs" || { echo 'Install the pinned rustc-dev component.' >&2; exit 1; }
export TMPDIR=$HOME/tmp/agents
mkdir -p "$TMPDIR"
key=$(cat "$here"/{frame.patch,build.sh} | sha256sum | cut -d' ' -f1)
dir=$TMPDIR/kmiri-eval-$key
if [[ ! -x $dir/wrapper ]]; then
    work=$(mktemp -d "$TMPDIR/eval.XXXXXXXX")
    trap 'rm -rf "$work"' EXIT
    (
        cd "$work"
        cp -r "$src/src" .
        git apply -p3 "$here/frame.patch"
        args=(--edition 2024 -Dwarnings -Zcrate-attr='feature(rustc_private)')
        while read -r dep; do args+=(--extern "$dep"); done < <(
            sed -n '/^\[dependencies\]/,$s/^\([a-z0-9_]*\) = .*/\1/p' "$src/Cargo.toml"
        )
        rustc "${args[@]}" --crate-name kmiri_eval --crate-type rlib -Copt-level=2 src/lib.rs
        rm -r src
        cat >wrapper <<'WRAP'
#!/usr/bin/env bash
if [[ $2 == --crate-name && $3 == miri ]]; then
    set -- "$@" --extern "rustc_const_eval=${0%/*}/libkmiri_eval.rlib" -L "dependency=${0%/*}" --cfg kmiri_snapshot
fi
exec "$@"
WRAP
        chmod +x wrapper
    )
    mv -T "$work" "$dir" || test -x "$dir/wrapper"
fi
export RUSTC_WORKSPACE_WRAPPER=$dir/wrapper
cargo build --locked --release --bin miri >&2
cp "${CARGO_TARGET_DIR:-target}/release/miri" "$dir/miri.new.$$"
mv "$dir/miri.new.$$" "$dir/miri"
printf '%s\n' "$dir/miri"
