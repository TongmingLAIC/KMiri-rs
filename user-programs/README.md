# User programs

Programs that a kernel under test runs in user mode. A program is a safe Rust function. KMiri interprets it as the user code of the kernel that it interprets, and the same source is built natively, as a static executable, for a run on the kernel in QEMU.

- `kmiri-user/`: the library that programs are written with: system calls, user memory, processes, threads and signal handlers. A local of a program is not user memory; the kernel gets addresses of `User` memory alone. Under KMiri the library uses the six instructions for user programs (`kern_miri_u_*`, `src/shims/kmiri_user_flow.rs` in KMiri).
- `asterinas/`, `dragonos/`, `tock/`: the programs, by the kernel that they are for.
- `programs.tsv`: how each is started, for the first two.
- `stops.tsv`: the programs that do not run to their end under KMiri, because KMiri reports undefined behavior in the kernel of the submodule on their way: where it is and the upstream report. `run.sh` exits with 3 when a program stops there, and with 1 when it fails in any other way. After the `ok` of a program that runs to its end, it says why the program skipped a test, if it did (`skip()`): the C does so when it does not find what it needs.
- `build.sh`, `run.sh`: see their first lines.
- `PROGRAM.toml`, beside a program: what it needs of the machine besides, such as an interrupt at a place in the program, or a device. For DragonOS, `cmdline = ".."` in it is the kernel command line in place of the usual one, and `feature = ".."` a feature that the kernel is built with. A program that waits for interrupts while it computes loops a few times, and `[[irq.inject]]` names the round in which the interrupt comes.
- `asterinas.toml`: the machine for Asterinas. That of DragonOS is `tools/kmiri/kmiri-program.toml` in its tree. The last 4 MiB of the memory are reserved: the stacks of the programs lie there.

```
user-programs/run.sh asterinas/user_fork
```

runs the whole kernel under KMiri, with the program as `/init`. The log lists the system calls of the program (`[kmiri user]`). A failed assertion or an error of the program itself is a `user program error`, not an error of the kernel.

Tock has no `/init`: `build.sh tock/c_hello OUT` makes the crate, and `ci/ci.sh` of its KMiri test board (`boards/configurations/kmiri/kmiri-test-ci` in its tree) builds and runs the applications of Tock's own CI, and compares their system calls with those of the C applications on QEMU. They are written with `kmiri_user::tock`.

## Writing a program

```rust
#![forbid(unsafe_code)]
use kmiri_user::*;

pub fn main() {
    let mut m = User::new(0x1000);          // mmap
    let fds = m.room::<i32>(2);
    assert_eq!(syscall(293, &[fds.0, 0]), 0); // pipe2
    let writer = ok(fds.at(1).load() as isize);
    let text = m.bytes(b"hello");
    let child = fork(move || {
        assert_eq!(syscall(1, &[writer, text.0, 5]), 5);
        0 // its exit code
    });
    assert!(child > 0);
}
```

- What a child, a thread or a signal handler does is a closure. It gets copies of the locals that it uses; what processes or threads share lies in user memory.
- `UPtr::load` and `store` are accesses of the program, which may fault. Threads that synchronize through user memory use `atomic_load`, `atomic_store` and `compare_exchange`, which exist for integers of 4 and 8 bytes.
- `assert!` checks what the program expects.

Add a line to `programs.tsv` for it.
