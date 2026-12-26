//! Asterinas, `process/signal/signal_test2.c`: a `SIGCHLD` that is blocked
//! with the default disposition stays pending; it is delivered when the mask is
//! unblocked after a handler is installed, and it is discarded when the
//! disposition is set to `SIG_IGN` while it is blocked.
//! From `process/signal/signal_test2.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const RT_SIGPROCMASK: usize = 14;
const GETPID: usize = 39;
const KILL: usize = 62;

// The signal, its two dispositions, and how `sigprocmask` changes the mask.
const SIGCHLD: usize = 17;
const SIG_DFL: usize = 0;
const SIG_IGN: usize = 1;
const SIG_BLOCK: usize = 0;
const SIG_UNBLOCK: usize = 1;
const SA_RESTART: usize = 0x1000_0000;

/// `sizeof(sigset_t)`: the mask is 64 bits.
const SIGSET_SIZE: usize = 8;

/// The global of the C program, which its handler changes: user memory at a
/// constant address, because a handler captures nothing.
const GLOBALS: usize = 0x1000_0000;
const RECEIVED: UPtr<i32> = UPtr::new(GLOBALS);

/// `signal_handler`: counts the `SIGCHLD`s that arrived.
fn signal_handler(_: Signal) {
    RECEIVED.store(RECEIVED.load() + 1);
}

/// `sigemptyset`: the set with no signal in it.
fn sigemptyset(set: UPtr<u64>) -> isize {
    set.store(0);
    0
}

/// `sigaddset`: puts `sig` into the set.
fn sigaddset(set: UPtr<u64>, sig: usize) -> isize {
    set.store(set.load() | 1 << (sig - 1));
    0
}

/// `setup_sigs`: the set that every test blocks, `SIGCHLD` alone.
fn setup_sigs(m: &mut User) -> UPtr<u64> {
    let sigs = m.room::<u64>(1);
    assert!(sigemptyset(sigs) >= 0);
    assert!(sigaddset(sigs, SIGCHLD) >= 0);
    sigs
}

/// `signal(sig, handler)`, as the C library makes it: `rt_sigaction` with the
/// signal itself in the mask and `SA_RESTART`, writing the old action to a
/// buffer of its own.
fn signal(m: &mut User, sig: usize, handler: usize) -> isize {
    let action = m.room::<[usize; 4]>(1);
    let old = m.room::<[usize; 4]>(1);
    sigaction(sig, action, handler, SA_RESTART, 1 << (sig - 1), old.0)
}

/// `kill_blocked_and_ignored`: a blocked `SIGCHLD` is not delivered while its
/// disposition is the default, and is delivered when the mask is unblocked
/// after a handler is installed.
fn kill_blocked_and_ignored(m: &mut User, sigs: UPtr<u64>) {
    assert_eq!(signal(m, SIGCHLD, SIG_DFL), 0);

    RECEIVED.store(0);
    assert_eq!(
        syscall(RT_SIGPROCMASK, &[SIG_BLOCK, sigs.0, 0, SIGSET_SIZE]),
        0
    );
    assert_eq!(RECEIVED.load(), 0);

    RECEIVED.store(0);
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(syscall(KILL, &[pid, SIGCHLD]), 0);
    assert_eq!(RECEIVED.load(), 0);

    assert_eq!(signal(m, SIGCHLD, handler(signal_handler)), 0);

    RECEIVED.store(0);
    assert_eq!(
        syscall(RT_SIGPROCMASK, &[SIG_UNBLOCK, sigs.0, 0, SIGSET_SIZE]),
        0
    );
    assert_eq!(RECEIVED.load(), 1);
}

/// `kill_blocked_not_ignored`: a signal that is sent while it is blocked and a
/// handler is already installed is not delivered until it is unblocked; then
/// the handler runs once.
fn kill_blocked_not_ignored(m: &mut User, sigs: UPtr<u64>) {
    assert_eq!(signal(m, SIGCHLD, SIG_DFL), 0);

    RECEIVED.store(0);
    assert_eq!(
        syscall(RT_SIGPROCMASK, &[SIG_BLOCK, sigs.0, 0, SIGSET_SIZE]),
        0
    );
    assert_eq!(RECEIVED.load(), 0);

    assert_eq!(signal(m, SIGCHLD, handler(signal_handler)), 0);

    RECEIVED.store(0);
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(syscall(KILL, &[pid, SIGCHLD]), 0);
    assert_eq!(RECEIVED.load(), 0);

    RECEIVED.store(0);
    assert_eq!(
        syscall(RT_SIGPROCMASK, &[SIG_UNBLOCK, sigs.0, 0, SIGSET_SIZE]),
        0
    );
    assert_eq!(RECEIVED.load(), 1);
}

/// `change_blocked_to_ignored`: setting the disposition to `SIG_IGN` discards
/// the signal that is blocked and pending, even if a handler is installed again
/// before the mask is unblocked.
fn change_blocked_to_ignored(m: &mut User, sigs: UPtr<u64>) {
    assert_eq!(signal(m, SIGCHLD, handler(signal_handler)), 0);

    RECEIVED.store(0);
    assert_eq!(
        syscall(RT_SIGPROCMASK, &[SIG_BLOCK, sigs.0, 0, SIGSET_SIZE]),
        0
    );
    assert_eq!(RECEIVED.load(), 0);

    RECEIVED.store(0);
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(syscall(KILL, &[pid, SIGCHLD]), 0);
    assert_eq!(RECEIVED.load(), 0);

    assert_eq!(signal(m, SIGCHLD, SIG_IGN), 0);
    assert_eq!(signal(m, SIGCHLD, handler(signal_handler)), 0);

    RECEIVED.store(0);
    assert_eq!(
        syscall(RT_SIGPROCMASK, &[SIG_UNBLOCK, sigs.0, 0, SIGSET_SIZE]),
        0
    );
    assert_eq!(RECEIVED.load(), 0);
}

pub fn main() {
    User::fixed(GLOBALS, 0x1000);
    let mut m = User::new(0x8000);
    let sigs = setup_sigs(&mut m);
    kill_blocked_and_ignored(&mut m, sigs);
    kill_blocked_not_ignored(&mut m, sigs);
    change_blocked_to_ignored(&mut m, sigs);
    exit_group(0)
}
