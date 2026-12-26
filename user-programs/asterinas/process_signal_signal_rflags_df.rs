//! Asterinas, `process/signal/signal_rflags_df.c`: the direction flag (DF) of
//! RFLAGS is clear while a signal handler runs, and the flag that the program
//! set before is still set when the handler has returned. The program registers
//! a `SIGINT` handler, sends itself `SIGINT` with `kill`, and waits until the
//! handler has set `signaled`. Reading RFLAGS with `pushfq`/`popq` and setting
//! it with `std` is an instruction that a Rust program cannot choose, so the
//! four checks of DF are left out; the delivery of the signal that they measure
//! is kept.
//! From `process/signal/signal_rflags_df.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const GETPID: usize = 39;
const KILL: usize = 62;

const SIGINT: usize = 2;

/// The global of the C program, which its handler sets: user memory at a
/// constant address, because a handler captures nothing.
const GLOBALS: usize = 0x1000_0000;
const SIGNALED: UPtr<i32> = UPtr::new(GLOBALS);

/// `sigint_handler`: the flag is set for `main`. The C handler first checks
/// that DF is clear, which needs `pushfq`, an instruction that this program
/// cannot choose.
fn sigint_handler(_: Signal) {
    SIGNALED.store(1);
}

pub fn main() {
    User::fixed(GLOBALS, 0x1000);
    let mut m = User::new(0x8000);

    // `sigaction(SIGINT, &{sigint_handler, 0, []}, NULL)`; the C library adds
    // `SA_RESTORER`.
    let action = m.room::<[usize; 4]>(1);
    assert_eq!(
        sigaction(SIGINT, action, handler(sigint_handler), 0, 0, 0),
        0
    );

    // `kill(getpid(), SIGINT)`.
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(syscall(KILL, &[pid, SIGINT]), 0);

    // `while (!signaled)`: the handler has run once it has set the flag.
    while SIGNALED.load() == 0 {}

    exit_group(0)
}
