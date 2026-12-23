#!/bin/bash
# run.sh PROGRAM [OUT]: runs PROGRAM under KMiri, in the whole kernel. The log is
# OUT/kmiri.log (OUT: out/PROGRAM). Exits with 0 if the program ran to its end
# and KMiri found nothing. The kernels are the submodules, or $ASTERINAS and
# $DRAGONOS; CONFIG is another KMiri configuration.
HERE=$(cd "$(dirname "$0")" && pwd); PROGRAM=$1; OUT=${2:-$HERE/out/$1}
"$HERE/build.sh" "$PROGRAM" "$OUT" || exit
OUT=$(cd "$OUT" && pwd); LOG=$OUT/kmiri.log
export KMIRI_USER_PROGRAM=$OUT
case $PROGRAM in
asterinas/*)
    cd "${ASTERINAS:-$HERE/../asterinas}/kernel" || exit
    ln -sf /dev/null miri_debugger.log # it grows to gigabytes
    OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=${CONFIG:-$OUT/kmiri.toml} -Zmiri-permissive-provenance -Zmiri-tree-borrows" \
        cargo osdk miri --run > "$LOG" 2>&1
    # The machine stops with 2 when the first process exits, as natively.
    END="The init process terminates with code 0" ;;
dragonos/*)
    TREE=${DRAGONOS:-$HERE/../DragonOS}
    mkdir -p "$OUT/run/root/bin"; cp "$OUT"/files/* "$OUT/run/root/bin/" 2> /dev/null
    OUT=$OUT/run "$TREE/tools/kmiri/run.sh" "${CONFIG:-$TREE/tools/kmiri/kmiri-program.toml}" > "$LOG" 2>&1
    END="syscall 169(0xfee1dead" ;;
esac
if grep -aqF "$END" "$LOG" && ! grep -aqE '^error|user program error' "$LOG"; then
    echo "$PROGRAM: ok"
else
    echo "$PROGRAM: failed, see $LOG"; grep -aE -A3 '^error' "$LOG" | head -20; exit 1
fi
