#!/bin/bash
# build.sh [--strace] PROGRAM OUT: makes PROGRAM (a line of programs.tsv) the
# program /init of its kernel; tock/APP or tock/APP+APP, applications for Tock.
# Writes to the directory OUT:
#   init         the static executable, which runs natively (QEMU), and which the
#                kernel finds in the initramfs under KMiri too;
#   Cargo.toml, src/   the same program as the crate for KMIRI_USER_PROGRAM;
#   files/       the executables that the program execs, by their paths in the root;
#   initrd.cpio, kmiri.toml   for Asterinas: the initramfs and the configuration.
# For Tock only the crate: natively, the applications are the C programs.
# --strace: OUT/init is the test alone, not as /init, and keeps no record of its
# system calls: to compare it with the C test under strace on Linux.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
[ "$1" = --strace ] && { STRACE=1; shift; }
PROGRAM=$1; mkdir -p "$2/src" "$2/files"; OUT=$(cd "$2" && pwd)
KERNEL=${PROGRAM%%/*}
LIBRARY="[workspace]

[package]
name = \"kmiri-user-program\"
version = \"0.1.0\"
edition = \"2021\"

[dependencies]
kmiri-user = { path = \"$HERE/kmiri-user\" }"
if [ "$KERNEL" = tock ]; then
    # tock/A+B: application A, at the start of the flash for applications, and B,
    # 0x10000 bytes on. The kernel starts each at 0xa8 of its binary.
    ENTRY=0x801000a8 MODS= APPS=
    for app in $(tr + ' ' <<< "${PROGRAM#*/}"); do
        MODS+="#[path = \"$HERE/tock/$app.rs\"]"$'\n'"mod $app;"$'\n' APPS+="$app::main => $ENTRY, "
        ENTRY=0x801100a8
    done
    printf '#![no_std]\n%skmiri_user::apps!(%s);\n' "$MODS" "${APPS%, }" > "$OUT/src/lib.rs"
    echo "$LIBRARY" > "$OUT/Cargo.toml"
    exit
fi
IFS=$'\t' read -r _ NAME DIR FILES < <(awk -F'\t' -v p="$PROGRAM" '$1 == p' "$HERE/programs.tsv") ||
    { echo "$PROGRAM is not in programs.tsv" >&2; exit 1; }

FLAGS=(--edition 2021 -O -C debug-assertions=on -C panic=abort -C relocation-model=static --target x86_64-unknown-linux-gnu)
[ -z "$STRACE" ] || FLAGS+=(--cfg kmiri_user_strace)
cd "$HERE" # for rust-toolchain.toml
rustc "${FLAGS[@]}" --crate-name kmiri_user --crate-type rlib kmiri-user/src/lib.rs -o "$OUT/libkmiri_user.rlib"
# link SOURCE EXECUTABLE
link() {
    rustc "${FLAGS[@]}" --crate-name program -C target-feature=+crt-static -C link-args="-nostartfiles -nostdlib -static" \
        --extern kmiri_user="$OUT/libkmiri_user.rlib" "$1" -o "$2"
}
# alone MODULE EXECUTABLE: a program that is not /init
alone() {
    printf '#![no_std]\n#![no_main]\n#[path = "%s.rs"]\nmod program;\nkmiri_user::program!(program::main);\n' "$HERE/$1" > "$OUT/src/alone.rs"
    link "$OUT/src/alone.rs" "$2"
}

ARGS=() EXECUTABLES=() MODS= EXECS=
if [ "$FILES" != - ]; then
    for f in $FILES; do # FILE=PROGRAM
        mkdir -p "$(dirname "$OUT/files/${f%%=*}")"
        alone "$KERNEL/${f#*=}" "$OUT/files/${f%%=*}"
        ENTRY=$(readelf -h "$OUT/files/${f%%=*}" | awk '/Entry point/ { print $4 }')
        MODS+="#[path = \"$HERE/$KERNEL/${f#*=}.rs\"]"$'\n'"mod ${f#*=};"$'\n'
        EXECS+=", ${f#*=}::main => $ENTRY"
        EXECUTABLES+=("${f%%=*}=$OUT/files/${f%%=*}")
    done
fi
[ -z "$STRACE" ] || { alone "$PROGRAM" "$OUT/init"; exit; }

BODY=
[ "$DIR" = - ] || BODY+="    kmiri_user::init::asterinas(\"$DIR\");"$'\n'
if [ "$NAME" = - ]; then BODY+="    program::main();"$'\n'; else
    BODY+="    kmiri_user::init::run(\"$NAME\", program::main);"$'\n'
    # Asterinas stops when its first process exits.
    if [ "$KERNEL" = asterinas ]; then BODY+="    kmiri_user::exit_group(0);"$'\n'; else BODY+="    kmiri_user::power_off();"$'\n'; fi
fi
LIB="#[path = \"$HERE/$PROGRAM.rs\"]
mod program;
${MODS}fn init() {
${BODY}}
kmiri_user::program!(init$EXECS);"
printf '#![no_std]\n%s\n' "$LIB" > "$OUT/src/lib.rs"
printf '#![no_std]\n#![no_main]\n%s\n' "$LIB" > "$OUT/src/main.rs"
link "$OUT/src/main.rs" "$OUT/init"
rm "$OUT/src/main.rs"
echo "$LIBRARY" > "$OUT/Cargo.toml"

if [ "$KERNEL" = asterinas ]; then
    ETC=${ASTERINAS:-$HERE/../asterinas}/test/initramfs/etc
    for d in dev root tmp; do ARGS+=("$d/="); done
    if [ "$DIR" != - ]; then
        # As in the initramfs of Asterinas' tests.
        for d in bin etc exfat ext2 proc sys test "${DIR#/}"; do ARGS+=("$d/="); done
        for f in "$ETC"/*; do ARGS+=("etc/${f##*/}=$f"); done
    fi
    python3 "$HERE/mkcpio.py" "$OUT/initrd.cpio" "${ARGS[@]}" "${EXECUTABLES[@]}" init="$OUT/init"
    # PROGRAM.toml: what the program needs of the machine besides.
    cat "$HERE/asterinas.toml" $(ls "$HERE/$PROGRAM.toml" 2> /dev/null) > "$OUT/kmiri.toml"
fi
