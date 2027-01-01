#!/bin/bash
# run.sh PROGRAM [OUT]: runs PROGRAM under KMiri, in the whole kernel. The log is
# OUT/kmiri.log (OUT: out/PROGRAM). Exits with 0 if the program ran to its end
# and KMiri found nothing, with 3 if it stopped where stops.tsv says, and with 1
# otherwise. After the "ok" it says why the program skipped a test, if it did.
# The kernels are the submodules, or $ASTERINAS and $DRAGONOS; CONFIG is another
# KMiri configuration, for the whole machine.
HERE=$(cd "$(dirname "$0")" && pwd); PROGRAM=$1; OUT=${2:-$HERE/out/$1}
"$HERE/build.sh" "$PROGRAM" "$OUT" || exit 1
OUT=$(cd "$OUT" && pwd); LOG=$OUT/kmiri.log
export KMIRI_USER_PROGRAM=$OUT
case $PROGRAM in
asterinas/*)
    cd "${ASTERINAS:-$HERE/../asterinas}/kernel" || exit 1
    ln -sf /dev/null miri_debugger.log # it grows to gigabytes
    OSDK_LOCAL_DEV=1 MIRIFLAGS="-Zkmiri-toml=${CONFIG:-$OUT/kmiri.toml} -Zmiri-permissive-provenance -Zmiri-tree-borrows" \
        cargo osdk miri --run > "$LOG" 2>&1
    # The machine stops with 2 when the first process exits, as natively.
    END="The init process terminates with code 0" ;;
dragonos/*)
    TREE=${DRAGONOS:-$HERE/../DragonOS}
    mkdir -p "$OUT/run/root"; cp -r "$OUT/files/." "$OUT/run/root/"
    # PROGRAM.toml: what the program needs of the machine besides; its kernel
    # command line, in place of the usual one; and a feature of the kernel.
    MACHINE=$TREE/tools/kmiri/kmiri-program.toml MORE=$HERE/$PROGRAM.toml
    [ -f "$MORE" ] || MORE=/dev/null
    { grep '^cmdline = ' "$MORE" || grep '^cmdline = ' "$MACHINE"
        grep -v '^cmdline = ' "$MACHINE"; grep -vE '^(cmdline|feature) = ' "$MORE"; } > "$OUT/kmiri.toml"
    FEATURE=$(sed -n 's/^feature = "\([^"]*\)".*/\1/p' "$MORE")
    [ -z "$FEATURE" ] || export RUSTFLAGS="$RUSTFLAGS --cfg feature=\"$FEATURE\""
    OUT=$OUT/run "$TREE/tools/kmiri/run.sh" "${CONFIG:-$OUT/kmiri.toml}" > "$LOG" 2>&1
    END="syscall 169(0xfee1dead" ;;
esac
# A report of KMiri starts a line, also if the kernel did not end its last one.
LC_ALL=C sed -i -E 's/(.)(error: (Undefined Behavior|machine rule violation|unsupported operation))/\1\n\2/' "$LOG"
if grep -aqF "$END" "$LOG" && ! grep -aqE '^error|user program error' "$LOG"; then
    echo "$PROGRAM: ok"
    grep -ao '\[kmiri user\] skipped: .*' "$LOG" | cut -d' ' -f3-
elif ERROR=$(grep -a -m1 -A15 '^error' "$LOG") &&
    [[ $ERROR == "error: Undefined Behavior: "* && $ERROR != *"Data race detected"* ]] &&
    IFS=$'\t' read -r _ AT REPORT < <(awk -F'\t' -v p="$PROGRAM" '$1 == p' "$HERE/stops.tsv") &&
    [ "$(grep -aoE -m1 ' src/[^ :]+:[0-9]+' <<< "$ERROR")" = " $AT" ]; then
    echo "$PROGRAM: stops at $AT, $REPORT"; exit 3
else
    echo "$PROGRAM: failed, see $LOG"; grep -aE -A3 '^error' "$LOG" | head -20; exit 1
fi
