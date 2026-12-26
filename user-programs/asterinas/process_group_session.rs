//! Asterinas, `process/group_session.c`: which process group a process may be
//! put in, and what `getpgid`, `getsid` and `setsid` say about a caller and its
//! two children once they are in two sessions. The two children sleep through
//! the tests; the caller moves them from group to group, makes itself a session
//! leader, and kills them at the end.
//! From `process/group_session.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

const GETPID: usize = 39;
const WAIT4: usize = 61;
const KILL: usize = 62;
const SETPGID: usize = 109;
const GETPPID: usize = 110;
const SETSID: usize = 112;
const GETPGID: usize = 121;
const GETSID: usize = 124;
const CLOCK_NANOSLEEP: usize = 230;

const SIGKILL: usize = 9;
const CLOCK_REALTIME: usize = 0;

const EPERM: isize = 1;
const ESRCH: isize = 3;
const EINVAL: isize = 22;

/// `EXIT_FAILURE`, with which a child that has slept ends.
const EXIT_FAILURE: usize = 1;

/// A pid, and a pgid, that no process has.
const ABSENT: usize = 0x3c3c_3c3c;

/// `sleep(60)`, which the C library makes as a `clock_nanosleep` whose request
/// and remaining time are the same `struct timespec`.
fn sleep_60s(request: UPtr<[i64; 2]>) {
    syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, request.0, request.0]);
}

/// `test_setpgid_invalid`: a negative pid or pgid, a process group that does
/// not exist, a process that does not exist, and a process that is neither the
/// caller nor its child.
fn setpgid_invalid(current: usize, child1: usize, child2: usize) {
    // Negative PIDs or PGIDs
    assert_eq!(syscall(SETPGID, &[usize::MAX, current]), -EINVAL);
    assert_eq!(syscall(SETPGID, &[current, usize::MAX]), -EINVAL);

    // Non-present process groups
    assert_eq!(syscall(SETPGID, &[child1, child2]), -EPERM);
    assert_eq!(syscall(SETPGID, &[child2, child1]), -EPERM);
    assert_eq!(syscall(SETPGID, &[child1, ABSENT]), -EPERM);
    assert_eq!(syscall(SETPGID, &[child2, ABSENT]), -EPERM);

    // Non-present processes
    assert_eq!(syscall(SETPGID, &[ABSENT, current]), -ESRCH);
    assert_eq!(syscall(SETPGID, &[ABSENT, current]), -ESRCH);

    // Non-current and non-child processes
    let ppid = syscall(GETPPID, &[]) as usize;
    assert_eq!(syscall(SETPGID, &[ppid, 0]), -ESRCH);
    let ppid = syscall(GETPPID, &[]) as usize;
    assert_eq!(syscall(SETPGID, &[ppid, ABSENT]), -ESRCH);
}

/// `test_setpgid_getpgid`: the caller makes itself a process group leader and
/// moves its children from group to group; `getpgid` reports the group of each
/// of the three.
fn setpgid_getpgid(current: usize, child1: usize, child2: usize) {
    // Process groups: [current] = { current, child1, child2 }
    assert_eq!(syscall(SETPGID, &[0, 0]), 0);
    assert_eq!(syscall(SETPGID, &[0, current]), 0);
    assert_eq!(syscall(SETPGID, &[current, 0]), 0);
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(syscall(SETPGID, &[current, pid]), 0);

    assert_eq!(syscall(SETPGID, &[child1, child2]), -EPERM);
    assert_eq!(syscall(SETPGID, &[child2, child1]), -EPERM);

    assert_eq!(syscall(GETPGID, &[current]), current as isize);
    assert_eq!(syscall(GETPGID, &[child1]), current as isize);
    assert_eq!(syscall(GETPGID, &[child2]), current as isize);

    // Process groups: [current] = { current, child2 }, [child1] = { child1 }
    assert_eq!(syscall(SETPGID, &[child1, 0]), 0);

    assert_eq!(syscall(GETPGID, &[current]), current as isize);
    assert_eq!(syscall(GETPGID, &[child1]), child1 as isize);
    assert_eq!(syscall(GETPGID, &[child2]), current as isize);

    // Process groups: [current] = { current }, [child1] = { child1, child2 }
    assert_eq!(syscall(SETPGID, &[child2, child1]), 0);

    assert_eq!(syscall(GETPGID, &[current]), current as isize);
    assert_eq!(syscall(GETPGID, &[child1]), child1 as isize);
    assert_eq!(syscall(GETPGID, &[child2]), child1 as isize);

    // Process groups: [current] = { current, child1 }, [child1] = { child2 }
    assert_eq!(syscall(SETPGID, &[child1, current]), 0);

    assert_eq!(syscall(GETPGID, &[current]), current as isize);
    assert_eq!(syscall(GETPGID, &[child1]), current as isize);
    assert_eq!(syscall(GETPGID, &[child2]), child1 as isize);

    // Process groups: [current] = { current }, [child1] = { child1, child2 }
    assert_eq!(syscall(SETPGID, &[child1, child1]), 0);

    assert_eq!(syscall(GETPGID, &[current]), current as isize);
    assert_eq!(syscall(GETPGID, &[child1]), child1 as isize);
    assert_eq!(syscall(GETPGID, &[child2]), child1 as isize);
}

/// `test_setsid_group_leader`: a process that leads a process group cannot
/// make a new session, and neither can it after it has moved to another group
/// while a process group with its number still exists (its child is in it).
fn setsid_group_leader(current: usize, child1: usize, child2: usize) {
    // Process groups: [current] = { current }, [child1] = { child1, child2 }
    assert_eq!(syscall(SETSID, &[]), -EPERM);

    // Process groups: [current] = { child1 }, [child1] = { current, child2 }
    assert_eq!(syscall(SETPGID, &[child1, current]), 0);
    assert_eq!(syscall(SETPGID, &[current, child1]), 0);

    assert_eq!(syscall(GETPGID, &[current]), child1 as isize);
    assert_eq!(syscall(GETPGID, &[child1]), current as isize);
    assert_eq!(syscall(GETPGID, &[child2]), child1 as isize);

    assert_eq!(syscall(SETSID, &[]), -EPERM);
}

/// `test_setsid`: once the child has left the process group that has the
/// caller's number, so that this group no longer exists, `setsid` makes the
/// caller the leader of a new session.
fn setsid(current: usize, child1: usize, child2: usize) {
    // Process groups: [child1] = { current, child1, child2 }
    assert_eq!(syscall(SETPGID, &[child1, child1]), 0);

    assert_eq!(syscall(GETPGID, &[current]), child1 as isize);
    assert_eq!(syscall(GETPGID, &[child1]), child1 as isize);
    assert_eq!(syscall(GETPGID, &[child2]), child1 as isize);

    // Process groups (old session): [child1] = { child1, child2 }
    // Process groups (new session): [current] = { current }
    let sid = syscall(SETSID, &[]);
    assert!(sid >= 0);
}

/// `test_setsid_session_leader`: the caller now leads its session, so it
/// cannot make another.
fn setsid_session_leader() {
    assert_eq!(syscall(SETSID, &[]), -EPERM);
}

/// `test_setpgid_two_sessions`: no process may set the process group of a
/// process that is in another session.
fn setpgid_two_sessions(current: usize, child1: usize, child2: usize) {
    // Setting process groups in another session should never succeed
    assert_eq!(syscall(SETPGID, &[child1, child1]), -EPERM);
    assert_eq!(syscall(SETPGID, &[child2, child2]), -EPERM);

    assert_eq!(syscall(SETPGID, &[child1, current]), -EPERM);
    assert_eq!(syscall(SETPGID, &[child2, current]), -EPERM);

    assert_eq!(syscall(SETPGID, &[child2, child1]), -EPERM);
}

/// `test_getpgid_two_sessions`: `getpgid` still reports the group of a process
/// that is in another session.
fn getpgid_two_sessions(current: usize, child1: usize, child2: usize) {
    assert_eq!(syscall(GETPGID, &[current]), current as isize);
    assert_eq!(syscall(GETPGID, &[child1]), child1 as isize);
    assert_eq!(syscall(GETPGID, &[child2]), child1 as isize);
}

/// `test_getsid_two_sessions`: `getsid` reports the session of a process that
/// is in another session, and the two children are in the same one.
fn getsid_two_sessions(current: usize, child1: usize, child2: usize) {
    assert_eq!(syscall(GETSID, &[current]), current as isize);

    let old_sid = syscall(GETSID, &[child1]);
    assert!(old_sid >= 0);
    assert_eq!(syscall(GETSID, &[child2]), old_sid);
}

/// `test_getpgid_invalid`: a negative pid, and a process that does not exist.
fn getpgid_invalid() {
    // Negative PIDs
    assert_eq!(syscall(GETPGID, &[usize::MAX]), -ESRCH);

    // Non-present processes
    assert_eq!(syscall(GETPGID, &[ABSENT]), -ESRCH);
}

/// `test_getsid_invalid`: a negative pid, and a process that does not exist.
fn getsid_invalid() {
    // Negative PIDs
    assert_eq!(syscall(GETSID, &[usize::MAX]), -ESRCH);

    // Non-present processes
    assert_eq!(syscall(GETSID, &[ABSENT]), -ESRCH);
}

/// `setup_kill_child`: each child is killed, and `wait` returns its pid.
fn kill_child(child1: usize, child2: usize) {
    assert_eq!(syscall(KILL, &[child1, SIGKILL]), 0);
    assert_eq!(syscall(WAIT4, &[usize::MAX, 0, 0, 0]), child1 as isize);

    assert_eq!(syscall(KILL, &[child2, SIGKILL]), 0);
    assert_eq!(syscall(WAIT4, &[usize::MAX, 0, 0, 0]), child2 as isize);
}

pub fn main() {
    let mut m = User::new(0x8000);

    // `setup_setpgrp`: the program makes itself a process group leader before
    // the first test runs.
    assert_eq!(syscall(SETPGID, &[0, 0]), 0);

    // `setup_spawn_child`: two children that sleep through the tests.
    let current = ok(syscall(GETPID, &[]));
    let sleep_spec = m.value([60i64, 0i64]);
    let child1 = fork_tid(m.room(1), move || {
        sleep_60s(sleep_spec);
        EXIT_FAILURE
    });
    assert!(child1 >= 0);
    let child1 = child1 as usize;
    let child2 = fork_tid(m.room(1), move || {
        sleep_60s(sleep_spec);
        EXIT_FAILURE
    });
    assert!(child2 >= 0);
    let child2 = child2 as usize;

    setpgid_invalid(current, child1, child2);
    setpgid_getpgid(current, child1, child2);
    setsid_group_leader(current, child1, child2);
    setsid(current, child1, child2);
    setsid_session_leader();
    setpgid_two_sessions(current, child1, child2);
    getpgid_two_sessions(current, child1, child2);
    getsid_two_sessions(current, child1, child2);
    getpgid_invalid();
    getsid_invalid();

    kill_child(child1, child2);
    exit_group(0)
}
