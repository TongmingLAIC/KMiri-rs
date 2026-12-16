#!/bin/sh
# Builds syz2kmiri, a static binary, and optionally syzkaller's syz-prog2c.
#
#   tool/syz2kmiri/build.sh [OUT_DIR] [--test] [--prog2c]
#
# syz2kmiri is built inside a checkout of syzkaller at a pinned commit, whose
# descriptions of the Linux system calls it generates first (`make
# descriptions`): they are not in syzkaller's repository. Needs Go and git,
# and the network for the first build. The checkout is in $SYZ2KMIRI_WORK
# (default: tool/syz2kmiri/build).
set -e
SYZKALLER_COMMIT=e886ce298d2c2539afa5f0d378f9779e912d9a32
here=$(cd "$(dirname "$0")" && pwd)
work=${SYZ2KMIRI_WORK:-$here/build}
out=$work
test=; prog2c=
for arg; do
  case $arg in
  --test) test=1 ;;
  --prog2c) prog2c=1 ;;
  *) out=$arg ;;
  esac
done
mkdir -p "$work" "$out"
out=$(cd "$out" && pwd)
syz=$work/syzkaller
if [ ! -d "$syz/.git" ]; then
  git clone -q https://github.com/google/syzkaller "$syz"
fi
cd "$syz"
git cat-file -e "$SYZKALLER_COMMIT^{commit}" 2>/dev/null || git fetch -q origin
git checkout -q "$SYZKALLER_COMMIT"
TERM=${TERM:-dumb} make descriptions >/dev/null
rm -rf tools/syz2kmiri
mkdir -p tools/syz2kmiri
cp "$here"/*.go tools/syz2kmiri/
cp -r "$here/testdata" tools/syz2kmiri/
CGO_ENABLED=0 go build -o "$out/syz2kmiri" ./tools/syz2kmiri
echo "built $out/syz2kmiri (syzkaller $SYZKALLER_COMMIT)"
if [ -n "$prog2c" ]; then
  CGO_ENABLED=0 go build -o "$out/syz-prog2c" ./tools/syz-prog2c
  echo "built $out/syz-prog2c"
fi
if [ -n "$test" ]; then
  go test ./tools/syz2kmiri
fi
