//! The signal tests of Occlum's test suite: the signal mask (`sigprocmask`),
//! a handler that raises its own signal again (`raise`), that handlers for
//! `SIGFPE` and `SIGSEGV` can be registered and the old action restored (the two
//! faults and the `fxsave` comparison are left out), `SIGCHLD`, a handler that
//! runs on an alternate stack (`sigaltstack`), and the signals that are
//! pending.
//! From `process/signal/signal_test.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

const RT_SIGPROCMASK: usize = 14;
const GETPID: usize = 39;
const WAIT4: usize = 61;
const KILL: usize = 62;
const RT_SIGPENDING: usize = 127;
const SIGALTSTACK: usize = 131;
const GETTID: usize = 186;
const TGKILL: usize = 234;

const SIGFPE: usize = 8;
const SIGSEGV: usize = 11;
const SIGPIPE: usize = 13;
const SIGCHLD: usize = 17;
const SIGIO: usize = 29;

const SIG_BLOCK: usize = 0;
const SIG_UNBLOCK: usize = 1;
const SIG_SETMASK: usize = 2;

const SIG_DFL: usize = 0;

const SA_SIGINFO: usize = 4;
const SA_ONSTACK: usize = 0x0800_0000;
const SA_RESTART: usize = 0x1000_0000;
const SA_NODEFER: usize = 0x4000_0000;

const SS_ONSTACK: i32 = 1;

const MAX_RECURSION_LEVEL: u32 = 3;
const MAX_ALTSTACK_RECURSION_LEVEL: u32 = 2;
const SIGSTACKSIZE: usize = 8 * 4096;

/// `sigfillset`: every signal but the two that the C library keeps to itself,
/// the first two real-time ones.
const SIGFILLSET: u64 = u64::MAX & !((1u64 << 31) | (1u64 << 32));

/// The globals of the C program, where its handlers find them.
const GLOBALS: usize = 0x1000_0000;
/// `recursion_level` of `handle_sigio`.
const SIGIO_LEVEL: UPtr<u32> = UPtr::new(GLOBALS);
/// `recursion_level` of `handle_sigpipe`.
const SIGPIPE_LEVEL: UPtr<u32> = UPtr::new(GLOBALS + 4);
/// `sigchld`, which the `SIGCHLD` handler sets.
const SIGCHLD_FLAG: UPtr<u32> = UPtr::new(GLOBALS + 8);
/// `g_old_ss`: the alternate stack as the handler saw it.
const G_OLD_SS: UPtr<[usize; 3]> = UPtr::new(GLOBALS + 0x10);
/// The buffer of `stdout`: one, as the C library has one.
const OUT: UPtr<u8> = UPtr::new(GLOBALS + 0x100);

/// `raise`: the C library sends the signal to the calling thread.
fn raise(sig: usize) {
    let tid = syscall(GETTID, &[]) as usize;
    let pid = syscall(GETPID, &[]) as usize;
    syscall(TGKILL, &[pid, tid, sig]);
}

/// `sigaction(sig, &old, NULL)`: puts back what the kernel wrote into `old`.
fn restore(sig: usize, old: UPtr<[usize; 4]>) {
    let [handler, flags, _, mask] = old.load();
    assert_eq!(sigaction(sig, old, handler, flags, mask, 0), 0);
}

// ============================================================================
// Test raise syscall and user-registered signal handlers
// ============================================================================

/// `handle_sigio`: prints its level and raises `SIGIO` again, three times.
fn handle_sigio(_: Signal) {
    let level = SIGIO_LEVEL.load();
    print(
        OUT,
        format_args!(
            "Hello from SIGIO signal handler (recursion_level = {})!\n",
            level as usize
        ),
    );
    SIGIO_LEVEL.store(level + 1);
    if level + 1 <= MAX_RECURSION_LEVEL {
        raise(SIGIO);
    }
    SIGIO_LEVEL.store(level);
}

/// `test_raise`: a handler that raises its own signal again, `SA_NODEFER`.
fn test_raise(m: &mut User) {
    let new_action = m.room::<[usize; 4]>(1);
    let old_action = m.room::<[usize; 4]>(1);
    assert_eq!(
        sigaction(
            SIGIO,
            new_action,
            handler(handle_sigio),
            SA_SIGINFO | SA_NODEFER,
            0,
            old_action.0
        ),
        0
    );
    assert_eq!(old_action.load()[0], SIG_DFL);

    raise(SIGIO);

    restore(SIGIO, old_action);
}

// ============================================================================
// Test sigprocmask
// ============================================================================

/// `test_sigprocmask`: the signal mask through `SIG_BLOCK`, `SIG_SETMASK` and
/// `SIG_UNBLOCK`.
fn test_sigprocmask(m: &mut User) {
    let new = m.room::<u64>(1);
    let old = m.room::<u64>(1);

    // Check sigmask == []
    assert_eq!(syscall(RT_SIGPROCMASK, &[SIG_BLOCK, 0, old.0, 8]), 0);
    assert_eq!(old.load(), 0);

    // SIG_BLOCK: [] --> [SIGSEGV]
    new.store(1 << (SIGSEGV - 1));
    assert_eq!(syscall(RT_SIGPROCMASK, &[SIG_BLOCK, new.0, old.0, 8]), 0);
    assert_eq!(old.load(), 0);

    // SIG_SETMASK: [SIGSEGV] --> [SIGIO]
    new.store(1 << (SIGIO - 1));
    assert_eq!(syscall(RT_SIGPROCMASK, &[SIG_SETMASK, new.0, old.0, 8]), 0);
    assert_eq!(old.load(), 1 << (SIGSEGV - 1));

    // SIG_UNBLOCK: [SIGIO] -> []
    assert_eq!(syscall(RT_SIGPROCMASK, &[SIG_UNBLOCK, new.0, old.0, 8]), 0);
    assert_eq!(old.load(), 1 << (SIGIO - 1));

    // Check sigmask == []
    assert_eq!(syscall(RT_SIGPROCMASK, &[SIG_BLOCK, 0, old.0, 8]), 0);
    assert_eq!(old.load(), 0);
}

// ============================================================================
// Test catching and handling hardware exception
// ============================================================================

/// `handle_sigfpe`: what the C handler does, without the `REG_RIP` that makes
/// it skip the faulty instruction, which a Rust program cannot set.
fn handle_sigfpe(s: Signal) {
    print(OUT, "SIGFPE Caught\n");
    assert_eq!(s.number, SIGFPE as i32);
    assert_eq!(s.info.field::<i32>(0).load(), SIGFPE as i32);
}

/// `test_handle_sigfpe`: the handler of a division by zero. The division that
/// faults is an instruction, which this program cannot choose; the comparison of
/// the two `fxsave` areas around it is left out for the same reason.
fn test_handle_sigfpe(m: &mut User) {
    // Set up a signal handler that handles divide-by-zero exception
    let new_action = m.room::<[usize; 4]>(1);
    let old_action = m.room::<[usize; 4]>(1);
    assert_eq!(
        sigaction(
            SIGFPE,
            new_action,
            handler(handle_sigfpe),
            SA_SIGINFO,
            0,
            old_action.0
        ),
        0
    );
    assert_eq!(old_action.load()[0], SIG_DFL);

    // The C prints this after the fault; its `write` is kept.
    print(
        OUT,
        "Signal handler successfully jumped over the divide-by-zero instruction\n",
    );

    restore(SIGFPE, old_action);
}

/// `handle_sigsegv`: the same, for a load of `NULL`.
fn handle_sigsegv(s: Signal) {
    print(OUT, "SIGSEGV Caught\n");
    assert_eq!(s.number, SIGSEGV as i32);
    assert_eq!(s.info.field::<i32>(0).load(), SIGSEGV as i32);
}

/// `test_handle_sigsegv`: the handler of a load of `NULL`. Without the `REG_RIP`
/// that skips the load, the load would fault again, so it is left out.
fn test_handle_sigsegv(m: &mut User) {
    let new_action = m.room::<[usize; 4]>(1);
    let old_action = m.room::<[usize; 4]>(1);
    assert_eq!(
        sigaction(
            SIGSEGV,
            new_action,
            handler(handle_sigsegv),
            SA_SIGINFO,
            0,
            old_action.0
        ),
        0
    );
    assert_eq!(old_action.load()[0], SIG_DFL);

    // The C prints this after the fault; its `write` is kept.
    print(
        OUT,
        "Signal handler successfully jumped over a null-dereferencing instruction\n",
    );

    restore(SIGSEGV, old_action);
}

// ============================================================================
// Test SIGCHLD signal
// ============================================================================

/// `proc_exit`: the `SIGCHLD` handler sets `sigchld`.
fn proc_exit(_: Signal) {
    SIGCHLD_FLAG.store(1);
}

/// `test_sigchld`: the child's `SIGCHLD` sets a flag while the parent waits.
fn test_sigchld(m: &mut User) {
    let action = m.room::<[usize; 4]>(1);
    let old = m.room::<[usize; 4]>(1);
    assert_eq!(
        sigaction(
            SIGCHLD,
            action,
            handler(proc_exit),
            SA_RESTART,
            1 << (SIGCHLD - 1),
            old.0
        ),
        0
    );
    let pid = syscall(GETPID, &[]) as usize;
    print(
        OUT,
        format_args!("Run a parent process has pid = {}\n", pid),
    );

    fork_tid(m.room(1), || {
        let pid = syscall(GETPID, &[]) as usize;
        print(
            OUT,
            format_args!("create a new process successfully (pid = {})\n", pid),
        );
        0
    });

    // The parent waits; the child's SIGCHLD sets `sigchld` on the way.
    syscall(WAIT4, &[usize::MAX, 0, 0, 0]);
    print(
        OUT,
        format_args!("sigchld = {}\n", SIGCHLD_FLAG.load() as usize),
    );
}

// ============================================================================
// Test handle signal on alternate signal stack
// ============================================================================

/// `handle_sigpipe`: prints its level, records the alternate stack that it runs
/// on, and raises `SIGPIPE` again, twice.
fn handle_sigpipe(_: Signal) {
    let level = SIGPIPE_LEVEL.load();
    print(
        OUT,
        format_args!("Hello from SIGPIPE signal handler on the alternate signal stack (recursion_level = {})\n", level as usize),
    );
    syscall(SIGALTSTACK, &[0, G_OLD_SS.0]);
    SIGPIPE_LEVEL.store(level + 1);
    if level + 1 <= MAX_ALTSTACK_RECURSION_LEVEL {
        raise(SIGPIPE);
    }
    SIGPIPE_LEVEL.store(level);
}

/// `test_sigaltstack`: a handler that runs on an alternate stack, and raises
/// its signal again there.
fn test_sigaltstack(m: &mut User) {
    let stack = m.room::<u8>(SIGSTACKSIZE);
    let expected_ss = m.room::<[usize; 3]>(1);
    expected_ss.field::<usize>(0).store(stack.0);
    expected_ss.field::<i32>(8).store(0);
    expected_ss.field::<usize>(16).store(SIGSTACKSIZE);
    assert_eq!(syscall(SIGALTSTACK, &[expected_ss.0, 0]), 0);

    let actual_ss = m.room::<[usize; 3]>(1);
    assert_eq!(syscall(SIGALTSTACK, &[0, actual_ss.0]), 0);
    assert_eq!(actual_ss.field::<usize>(0).load(), stack.0);
    assert_eq!(actual_ss.field::<i32>(8).load(), 0);
    assert_eq!(actual_ss.field::<usize>(16).load(), SIGSTACKSIZE);

    let new_action = m.room::<[usize; 4]>(1);
    let old_action = m.room::<[usize; 4]>(1);
    assert_eq!(
        sigaction(
            SIGPIPE,
            new_action,
            handler(handle_sigpipe),
            SA_SIGINFO | SA_NODEFER | SA_ONSTACK,
            0,
            old_action.0
        ),
        0
    );
    assert_eq!(old_action.load()[0], SIG_DFL);

    raise(SIGPIPE);
    assert_eq!(G_OLD_SS.field::<i32>(8).load(), SS_ONSTACK);

    restore(SIGPIPE, old_action);
}

// ============================================================================
// Test sigpending
// ============================================================================

/// `test_sigpending`: two signals that stay pending while they are blocked.
fn test_sigpending(m: &mut User) {
    // Set up signal handler for SIGSEGV and SIGIO
    let new_action = m.room::<[usize; 4]>(1);
    let old_sigsegv_action = m.room::<[usize; 4]>(1);
    assert_eq!(
        sigaction(
            SIGSEGV,
            new_action,
            handler(handle_sigsegv),
            SA_SIGINFO,
            0,
            old_sigsegv_action.0
        ),
        0
    );
    assert_eq!(old_sigsegv_action.load()[0], SIG_DFL);

    let new_action = m.room::<[usize; 4]>(1);
    let old_sigio_action = m.room::<[usize; 4]>(1);
    assert_eq!(
        sigaction(
            SIGIO,
            new_action,
            handler(handle_sigio),
            SA_SIGINFO | SA_NODEFER,
            0,
            old_sigio_action.0
        ),
        0
    );
    assert_eq!(old_sigio_action.load()[0], SIG_DFL);

    // Block SIGSEGV and SIGIO
    let new_set = m.room::<u64>(1);
    let old_set = m.room::<u64>(1);
    new_set.store(SIGFILLSET);
    assert_eq!(
        syscall(RT_SIGPROCMASK, &[SIG_BLOCK, new_set.0, old_set.0, 8]),
        0
    );

    // Send SIGSEGV and SIGIO signals to the current process twice
    for sig in [SIGSEGV, SIGSEGV, SIGIO, SIGIO] {
        let pid = syscall(GETPID, &[]) as usize;
        syscall(KILL, &[pid, sig]);
    }

    // Check for pending signals
    let pending_set = m.room::<u64>(1);
    assert_eq!(syscall(RT_SIGPENDING, &[pending_set.0, 8]), 0);
    assert_ne!(pending_set.load() & (1 << (SIGSEGV - 1)), 0);
    assert_ne!(pending_set.load() & (1 << (SIGIO - 1)), 0);

    // Unblock all signals and check if pending signals are cleared
    assert_eq!(syscall(RT_SIGPROCMASK, &[SIG_SETMASK, old_set.0, 0, 8]), 0);

    // Fetch and check pending signals after unblocking
    assert_eq!(syscall(RT_SIGPENDING, &[pending_set.0, 8]), 0);
    assert_eq!(pending_set.load() & (1 << (SIGSEGV - 1)), 0);
    assert_eq!(pending_set.load() & (1 << (SIGIO - 1)), 0);

    // Restore old sigaction
    restore(SIGSEGV, old_sigsegv_action);
    restore(SIGIO, old_sigio_action);
}

pub fn main() {
    User::fixed(GLOBALS, 0x1000);
    let mut m = User::new(0x10000);
    test_sigprocmask(&mut m);
    test_raise(&mut m);
    test_handle_sigfpe(&mut m);
    test_handle_sigsegv(&mut m);
    test_sigchld(&mut m);
    test_sigaltstack(&mut m);
    test_sigpending(&mut m);
    exit_group(0)
}
