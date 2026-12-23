//! A pending signal does not make an eventfd fail: with `SIGUSR1` queued and
//! blocked, a write that fits the counter succeeds, and the signal is taken
//! afterwards with `sigtimedwait`, with what it carried.
//! From `eventfd_pending_signal.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const RT_SIGPROCMASK: usize = 14;
const GETPID: usize = 39;
const GETUID: usize = 102;
const RT_SIGQUEUEINFO: usize = 129;
const RT_SIGTIMEDWAIT: usize = 128;
const EVENTFD2: usize = 290;
const WRITE: usize = 1;
const READ: usize = 0;
const CLOSE: usize = 3;

// The signal, and how `sigprocmask` changes the mask.
const SIGUSR1: usize = 10;
const SIG_BLOCK: usize = 0;
const SIG_SETMASK: usize = 2;

// `struct siginfo_t`: `si_signo`, `si_errno`, `si_code`, a padding `int`, then
// `si_pid`, `si_uid` and `si_value`.
const SIGINFO: usize = 128;
const SI_SIGNO: usize = 0;
const SI_ERRNO: usize = 4;
const SI_CODE: usize = 8;
const SI_PID: usize = 16;
const SI_UID: usize = 20;
const SI_VALUE: usize = 24;
const SI_QUEUE: i32 = -1;

// The flags of the calls, and what the test writes and expects.
const EFD_NONBLOCK: usize = 0x800;
const VALUE: u64 = 1;
const SIVAL: i32 = 0xefd;
const TIMEOUT_SEC: i64 = 2;

/// `BlockSignal`: block `signum`, saving the mask that was in force.
fn block_signal(m: &mut User, signum: usize, old_mask: UPtr<u64>) {
    let blocked = m.value(1u64 << (signum - 1));
    assert_eq!(
        syscall(RT_SIGPROCMASK, &[SIG_BLOCK, blocked.0, old_mask.0, 8]),
        0
    );
}

/// `RestoreSigmask`: put `old_mask` back.
fn restore_sigmask(old_mask: UPtr<u64>) {
    assert_eq!(syscall(RT_SIGPROCMASK, &[SIG_SETMASK, old_mask.0, 0, 8]), 0);
}

/// `SendQueuedSignalToSelf`: queue `signum` to the process itself, carrying
/// `0xefd`, as `SI_QUEUE` does.
fn send_queued_signal_to_self(m: &mut User, signum: usize) {
    let info = m.bytes(&[0; SIGINFO]);
    info.field::<i32>(SI_SIGNO).store(signum as i32);
    info.field::<i32>(SI_ERRNO).store(0);
    info.field::<i32>(SI_CODE).store(SI_QUEUE);
    info.field::<i32>(SI_PID).store(syscall(GETPID, &[]) as i32);
    info.field::<u32>(SI_UID).store(syscall(GETUID, &[]) as u32);
    info.field::<i32>(SI_VALUE).store(SIVAL);

    let ret = syscall(
        RT_SIGQUEUEINFO,
        &[syscall(GETPID, &[]) as usize, signum, info.0],
    );
    assert_eq!(ret, 0);
}

/// `ExpectQueuedSignal`: take `signum` out of the air and check what it
/// carried.
fn expect_queued_signal(m: &mut User, signum: usize) {
    let waitset = m.value(1u64 << (signum - 1));
    let received = m.bytes(&[0; SIGINFO]);
    let timeout = m.value([TIMEOUT_SEC, 0i64]);

    let ret = syscall(RT_SIGTIMEDWAIT, &[waitset.0, received.0, timeout.0, 8]);
    assert_eq!(ret, signum as isize);
    assert_eq!(received.field::<i32>(SI_CODE).load(), SI_QUEUE);
    assert_eq!(received.field::<i32>(SI_VALUE).load(), SIVAL);
}

/// `EventFdPendingSignal.WriteSucceedsWhenCounterHasSpace`.
fn write_succeeds_when_counter_has_space(m: &mut User) {
    let old_mask = m.room::<u64>(1);
    block_signal(m, SIGUSR1, old_mask);
    send_queued_signal_to_self(m, SIGUSR1);

    let fd = syscall(EVENTFD2, &[0, EFD_NONBLOCK]);
    assert!(fd >= 0);

    let value = m.value(VALUE);
    let written = syscall(WRITE, &[fd as usize, value.0, 8]);
    assert_eq!(written, 8);

    let observed = m.value(0u64);
    let read_bytes = syscall(READ, &[fd as usize, observed.0, 8]);
    assert_eq!(read_bytes, 8);
    assert_eq!(observed.load(), VALUE);

    expect_queued_signal(m, SIGUSR1);
    restore_sigmask(old_mask);
    syscall(CLOSE, &[fd as usize]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    write_succeeds_when_counter_has_space(&mut m);
    exit_group(0)
}
