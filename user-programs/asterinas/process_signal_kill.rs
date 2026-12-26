//! Asterinas, `process/signal/kill.c`: a signal to a process, a process group
//! and a thread that have exited still succeeds; a signal to a process group
//! that never existed fails with `ESRCH`. A child that has exited, a child
//! that has made itself a process group and exited, and a child whose main
//! thread has exited while a second thread sleeps are each sent `SIGCHLD` by
//! their parent and reaped with `wait4`; the third is killed with `SIGKILL`,
//! which `wait4` reports.
//! From `process/signal/kill.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const GETPID: usize = 39;
const WAIT4: usize = 61;
const KILL: usize = 62;
const SETPGID: usize = 109;
const TKILL: usize = 200;
const CLOCK_NANOSLEEP: usize = 230;
const TGKILL: usize = 234;

// The signals, and the error of a signal to a process group that does not exist.
const SIGKILL: usize = 9;
const SIGCHLD: usize = 17;
const ESRCH: isize = 3;

/// `CLOCK_REALTIME`, which the C library's `usleep` and `sleep` sleep on.
const CLOCK_REALTIME: usize = 0;

/// `WIFEXITED(status)`.
fn wifexited(status: i32) -> bool {
    status & 0x7f == 0
}

/// `WEXITSTATUS(status)`.
fn wexitstatus(status: i32) -> i32 {
    (status >> 8) & 0xff
}

/// `WIFSIGNALED(status)`.
fn wifsignaled(status: i32) -> bool {
    !matches!(status & 0x7f, 0 | 0x7f)
}

/// `WTERMSIG(status)`.
fn wtermsig(status: i32) -> i32 {
    status & 0x7f
}

/// `-pid`, as the kernel gets it.
fn neg(pid: usize) -> usize {
    (pid as isize).wrapping_neg() as usize
}

/// `usleep(microseconds)`, which the C library makes as a `clock_nanosleep`
/// that has no place to put the remaining time.
fn usleep(m: &mut User, microseconds: i64) {
    let request = m.value([0i64, microseconds * 1000]);
    syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, request.0, 0]);
}

/// `background_thread`: `sleep(3600)`, which the C library makes as a
/// `clock_nanosleep` that writes what is left of the time back into the request.
fn background_thread(request: UPtr<[i64; 2]>) {
    syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, request.0, request.0]);
}

/// `test_kill_dead_process`: a child that has exited still takes a signal, and
/// a process group with its number, which it never made, does not exist
/// (`ESRCH`).
fn kill_dead_process(m: &mut User) {
    let ppid = ok(syscall(GETPID, &[]));
    let cpid = fork_tid(m.room(1), || 0);
    assert!(cpid >= 0);
    let cpid = cpid as usize;
    usleep(m, 200 * 1000);

    assert_eq!(syscall(KILL, &[ppid, SIGCHLD]), 0);
    assert_eq!(syscall(KILL, &[neg(ppid), SIGCHLD]), 0);

    assert_eq!(syscall(KILL, &[cpid, SIGCHLD]), 0);
    assert_eq!(syscall(KILL, &[neg(cpid), SIGCHLD]), -ESRCH);

    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[usize::MAX, status.0, 0, 0]), cpid as isize);
    let status = status.load();
    assert!(wifexited(status));
    assert_eq!(wexitstatus(status), 0);
}

/// `test_kill_dead_group`: a child that has made itself a process group and
/// exited still takes a signal, and so does its process group.
fn kill_dead_group(m: &mut User) {
    let ppid = ok(syscall(GETPID, &[]));
    let cpid = fork_tid(m.room(1), || {
        assert_eq!(syscall(SETPGID, &[0, 0]), 0);
        0
    });
    assert!(cpid >= 0);
    let cpid = cpid as usize;
    usleep(m, 200 * 1000);

    assert_eq!(syscall(KILL, &[ppid, SIGCHLD]), 0);
    assert_eq!(syscall(KILL, &[neg(ppid), SIGCHLD]), 0);

    assert_eq!(syscall(KILL, &[cpid, SIGCHLD]), 0);
    assert_eq!(syscall(KILL, &[neg(cpid), SIGCHLD]), 0);

    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[usize::MAX, status.0, 0, 0]), cpid as isize);
    let status = status.load();
    assert!(wifexited(status));
    assert_eq!(wexitstatus(status), 0);
}

/// `test_kill_dead_thread`: a process whose main thread has exited still takes
/// a signal, and so does the thread that has exited; `SIGKILL` then ends the
/// process, and `wait4` reports the signal.
fn kill_dead_thread(m: &mut User) {
    let request = m.value([3600i64, 0i64]);
    let cpid = fork_tid(m.room(1), move || {
        spawn(move || background_thread(request));
        exit(0)
    });
    assert!(cpid >= 0);
    let cpid = cpid as usize;
    usleep(m, 200 * 1000);

    assert_eq!(syscall(KILL, &[cpid, SIGCHLD]), 0);
    assert_eq!(syscall(TGKILL, &[cpid, cpid, SIGCHLD]), 0);
    assert_eq!(syscall(TKILL, &[cpid, SIGCHLD]), 0);

    assert_eq!(syscall(KILL, &[cpid, SIGKILL]), 0);

    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[usize::MAX, status.0, 0, 0]), cpid as isize);
    let status = status.load();
    assert!(wifsignaled(status));
    assert_eq!(wtermsig(status), SIGKILL as i32);
}

pub fn main() {
    let mut m = User::new(0x8000);
    // `setup_setpgrp`: the program makes itself a process group leader before
    // the first test runs.
    assert_eq!(syscall(SETPGID, &[0, 0]), 0);
    kill_dead_process(&mut m);
    kill_dead_group(&mut m);
    kill_dead_thread(&mut m);
    exit_group(0)
}
