# syz2kmiri

Converts a [syzkaller](https://github.com/google/syzkaller) program (its text
format, Linux on x86-64) into the steps of a KMiri user program, the closed-loop
system-call script of `src/shims/kmiri_user.rs` in KMiri. KMiri runs it when the
`[user] program` of a `kmiri.toml` is a `.syz` file: set `KMIRI_SYZ2KMIRI` to the
binary.

    tool/syz2kmiri/build.sh [OUT_DIR] [--test] [--prog2c]
    KMIRI_SYZ2KMIRI=OUT_DIR/syz2kmiri  # then run KMiri as usual
    syz2kmiri prog.syz > prog.steps.toml  # to see the steps

`build.sh` builds it inside a checkout of syzkaller at a pinned commit
(`SYZKALLER_COMMIT`), after `make descriptions`: syz2kmiri uses syzkaller's own
`prog` package and descriptions to parse the program, so there is no second
parser. Without access to GitHub, the same source is a Go module
(`go mod download github.com/google/syzkaller@<commit>` through a Go proxy).

## How a program becomes steps

syz2kmiri does what syz-executor does with the program: it encodes it for the
executor (`prog.SerializeForExec`), decodes that again
(`Target.DeserializeExec`), and turns each executor instruction into a step:

| syz-executor                         | step                                  |
|--------------------------------------|---------------------------------------|
| data area mapped first (`MakeDataMmap`) | three `mmap` system calls at 0x200000000000 |
| copyin of data or a constant         | `write` with `hex`                    |
| copyin of a result                   | `write` with `value = "$rN"`, `size`  |
| call                                 | `nr`, `args` (a result is `$rN`)      |
| result of a call                     | `name = "rN"`, `default`              |
| copyout                              | `load`, `size`, `name`, `default`     |
| end of the program                   | `exit_group(0)` (as syz-prog2c's `main` returns) |

A result is used only if its call succeeded, as in syz-executor: when the call
fails (returns -4095..-1), `$rN` is the default that syzkaller gives the
resource, and a copyout after a failed call does not happen (the step field
`default`).

Not supported (syz2kmiri fails and says so): the executor's pseudo-calls
(`syz_*`), checksums, the call properties `fail_nth`, `async` and `rerun`,
arithmetic on results, and calls with more than six arguments. syzkaller's
programs check nothing: checks of results and memory (`expect`, `check`) and
time the program computes (`run`) are steps of the native format only.

`-prefault` also touches the pages of the data area that the program uses,
after mapping it, for a kernel port that reaches user memory only on pages that
are present (DragonOS's, as `tools/prefault.py` of its script runs).

## The other way

`syz2kmiri -from-steps prog.json > prog.syz` converts a step program (its steps
as a JSON list) into a syzkaller program typed by syzkaller's descriptions, then
lowers the result again and checks that it makes the same system calls with the
same arguments and writes the same bytes. What syzkaller cannot say is dropped
and counted (`expect`, `check`, `run`, bytes that no system call reads); a
program that needs more fails with the reason.
