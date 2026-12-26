//! Asterinas, `process/job_control.c`: who may take a PTY as the controlling
//! terminal of a session, and what the foreground process group of the pair
//! is, in a session leader and in a process that is not one.
#![forbid(unsafe_code)]

use kmiri_user::*;

const OPENAT: usize = 257;
const IOCTL: usize = 16;
const WAIT4: usize = 61;
const SETSID: usize = 112;
const SETPGID: usize = 109;
const GETPID: usize = 39;
const CLOCK_NANOSLEEP: usize = 230;

const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;
const O_NOCTTY: usize = 0x100;
const CLOCK_REALTIME: usize = 0;
const STDIN: usize = 0;

const TIOCGPTN: usize = 0x8004_5430;
const TIOCSPTLCK: usize = 0x4004_5431;
const TIOCGPTPEER: usize = 0x5441;
const TIOCNOTTY: usize = 0x5422;
const TIOCSCTTY: usize = 0x540e;
const TIOCGSID: usize = 0x5429;
const TIOCGPGRP: usize = 0x540f;
const TIOCSPGRP: usize = 0x5410;

const SIGHUP: usize = 1;
const SIGTTIN: usize = 21;
const SIGTTOU: usize = 22;
const SIG_IGN: usize = 1;
const SA_RESTART: usize = 0x1000_0000;

const ENOTTY: isize = 25;
const EPERM: isize = 1;

const DEAD_BEEF: i32 = 0xdead_beefu32 as i32;
const SLEEP_NS: i64 = 100_000_000;

/// `setup_openpty`: the master and the slave of a PTY pair, as the C library's
/// `openpty` makes them.
fn openpty(m: &mut User) -> (usize, usize) {
    let path = m.str("/dev/ptmx");
    let master = ok(syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDWR, 0]));
    let number = m.value(0i32);
    assert_eq!(syscall(IOCTL, &[master, TIOCGPTN, number.0]), 0);
    let lock = m.value(0i32);
    assert_eq!(syscall(IOCTL, &[master, TIOCSPTLCK, lock.0]), 0);
    let slave = ok(syscall(IOCTL, &[master, TIOCGPTPEER, O_RDWR | O_NOCTTY]));
    (master, slave)
}

/// `signal(SIG, SIG_IGN)`, as the C library makes it.
fn ignore_signal(m: &mut User, signal: usize) {
    let act = m.room::<[usize; 4]>(1);
    let old = m.room::<[usize; 4]>(1);
    sigaction(signal, act, SIG_IGN, SA_RESTART, 1 << (signal - 1), old.0);
}

/// `is_leader()`: whether this process leads the session.
fn is_leader(sid: isize) -> bool {
    syscall(GETPID, &[]) == sid
}

/// `usleep(100 * 1000)`, which the C library makes as a `clock_nanosleep`.
fn sleep_100ms(m: &mut User) -> isize {
    let spec = m.value([0i64, SLEEP_NS]);
    syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, spec.0, 0])
}

/// `BARRIER(name)`: 100 ms, so that the two processes do not run the tests
/// that change the controlling terminal at the same time.
fn barrier(m: &mut User) {
    assert_eq!(sleep_100ms(m), 0);
}

/// `test_not_our_tty`: before a process takes the PTY, none of the three
/// descriptors is a controlling terminal of this process.
fn not_our_tty(m: &mut User, master: usize, slave: usize) {
    let arg = m.room::<i32>(1);

    // Operate on the controlling session
    assert_eq!(syscall(IOCTL, &[master, TIOCNOTTY, 0]), -ENOTTY);
    assert_eq!(syscall(IOCTL, &[slave, TIOCNOTTY, 0]), -ENOTTY);
    assert_eq!(syscall(IOCTL, &[STDIN, TIOCNOTTY, 0]), -ENOTTY);

    assert_eq!(syscall(IOCTL, &[master, TIOCGSID, arg.0]), -ENOTTY);
    assert_eq!(syscall(IOCTL, &[slave, TIOCGSID, arg.0]), -ENOTTY);
    assert_eq!(syscall(IOCTL, &[STDIN, TIOCGSID, arg.0]), -ENOTTY);

    // Operate on the foreground process group
    arg.store(DEAD_BEEF);
    assert_eq!(syscall(IOCTL, &[master, TIOCGPGRP, arg.0]), 0);
    assert_eq!(arg.load(), 0);
    assert_eq!(syscall(IOCTL, &[slave, TIOCGPGRP, arg.0]), -ENOTTY);
    assert_eq!(syscall(IOCTL, &[STDIN, TIOCGPGRP, arg.0]), -ENOTTY);

    assert_eq!(syscall(IOCTL, &[master, TIOCSPGRP, arg.0]), -ENOTTY);
    assert_eq!(syscall(IOCTL, &[slave, TIOCSPGRP, arg.0]), -ENOTTY);
    assert_eq!(syscall(IOCTL, &[STDIN, TIOCSPGRP, arg.0]), -ENOTTY);
}

/// `test_nonleader_set_tty`: only a session leader may take a terminal.
fn nonleader_set_tty(master: usize, slave: usize) {
    assert_eq!(syscall(IOCTL, &[master, TIOCSCTTY, 0]), -EPERM);
    assert_eq!(syscall(IOCTL, &[slave, TIOCSCTTY, 0]), -EPERM);
    assert_eq!(syscall(IOCTL, &[STDIN, TIOCSCTTY, 0]), -EPERM);
}

/// `test_leader_set_unset_tty`: the leader takes the master, then the slave,
/// as its controlling terminal, and gives them up.
fn leader_set_unset_tty(m: &mut User, master: usize, slave: usize, sid: isize) {
    let arg = m.room::<i32>(1);

    // We can use `TIOCSCTTY` on the master PTY
    assert_eq!(syscall(IOCTL, &[master, TIOCSCTTY, 0]), 0);
    arg.store(DEAD_BEEF);
    assert_eq!(syscall(IOCTL, &[master, TIOCGSID, arg.0]), 0);
    assert_eq!(arg.load() as isize, sid);
    arg.store(DEAD_BEEF);
    assert_eq!(syscall(IOCTL, &[slave, TIOCGSID, arg.0]), 0);
    assert_eq!(arg.load() as isize, sid);

    // `TIOCSCTTY` on the same TTY will succeed
    assert_eq!(syscall(IOCTL, &[master, TIOCSCTTY, 0]), 0);
    assert_eq!(syscall(IOCTL, &[slave, TIOCSCTTY, 0]), 0);

    // `TIOCSCTTY` on a different TTY will fail
    assert_eq!(syscall(IOCTL, &[STDIN, TIOCSCTTY, 0]), -EPERM);

    // `TIOCNOTTY` to clear the associated TTY
    assert_eq!(syscall(IOCTL, &[master, TIOCNOTTY, 0]), -ENOTTY);
    assert_eq!(syscall(IOCTL, &[slave, TIOCNOTTY, 0]), 0);
    assert_eq!(syscall(IOCTL, &[master, TIOCGSID, arg.0]), -ENOTTY);
    assert_eq!(syscall(IOCTL, &[slave, TIOCGSID, arg.0]), -ENOTTY);

    // We can also use `TIOCSCTTY` on the slave PTY
    assert_eq!(syscall(IOCTL, &[slave, TIOCSCTTY, 0]), 0);
    arg.store(DEAD_BEEF);
    assert_eq!(syscall(IOCTL, &[master, TIOCGSID, arg.0]), 0);
    assert_eq!(arg.load() as isize, sid);
    arg.store(DEAD_BEEF);
    assert_eq!(syscall(IOCTL, &[slave, TIOCGSID, arg.0]), 0);
    assert_eq!(arg.load() as isize, sid);
}

/// `test_query_foreground`: the foreground process group of the pair, which
/// the leader has set, is the leader's.
fn query_foreground(m: &mut User, master: usize, slave: usize, sid: isize) {
    let arg = m.room::<i32>(1);

    // All processes can use `TIOCGPGRP` on the master PTY
    assert_eq!(syscall(IOCTL, &[master, TIOCGPGRP, arg.0]), 0);
    assert_eq!(arg.load() as isize, sid);

    // The slave PTY is our controlling terminal, so `TIOCGPGRP` works
    assert_eq!(syscall(IOCTL, &[slave, TIOCGPGRP, arg.0]), 0);
    assert_eq!(arg.load() as isize, sid);
}

/// `test_set_foreground`: both processes may set the foreground process group
/// on the master and on the slave, and read it back from the other.
fn set_foreground(m: &mut User, master: usize, slave: usize, sid: isize, child: isize) {
    let arg = m.room::<i32>(1);

    // Make sure the tests won't be run concurrently
    if !is_leader(sid) {
        assert_eq!(sleep_100ms(m), 0);
    }

    // All processes can use `TIOCSPGRP` on the master PTY
    // The slave PTY is our controlling terminal, so `TIOCSPGRP` works
    arg.store(child as i32);
    assert_eq!(syscall(IOCTL, &[master, TIOCSPGRP, arg.0]), 0);
    arg.store(DEAD_BEEF);
    assert_eq!(syscall(IOCTL, &[slave, TIOCGPGRP, arg.0]), 0);
    assert_eq!(arg.load() as isize, child);

    arg.store(sid as i32);
    assert_eq!(syscall(IOCTL, &[master, TIOCSPGRP, arg.0]), 0);
    arg.store(DEAD_BEEF);
    assert_eq!(syscall(IOCTL, &[slave, TIOCGPGRP, arg.0]), 0);
    assert_eq!(arg.load() as isize, sid);

    arg.store(child as i32);
    assert_eq!(syscall(IOCTL, &[slave, TIOCSPGRP, arg.0]), 0);
    arg.store(DEAD_BEEF);
    assert_eq!(syscall(IOCTL, &[master, TIOCGPGRP, arg.0]), 0);
    assert_eq!(arg.load() as isize, child);

    arg.store(sid as i32);
    assert_eq!(syscall(IOCTL, &[slave, TIOCSPGRP, arg.0]), 0);
    arg.store(DEAD_BEEF);
    assert_eq!(syscall(IOCTL, &[master, TIOCGPGRP, arg.0]), 0);
    assert_eq!(arg.load() as isize, sid);

    // Make sure the tests won't be run concurrently
    if is_leader(sid) {
        assert_eq!(sleep_100ms(m), 0);
    }
}

/// `setup_kill_child`: the process that is not the leader ends here; the
/// leader waits for it and wants it to have exited with 0.
fn kill_child(m: &mut User, sid: isize) {
    if !is_leader(sid) {
        exit_group(0);
    }

    let status = m.value(-1i32);
    assert!(syscall(WAIT4, &[usize::MAX, status.0, 0, 0]) > 0);
    assert_eq!(status.load() & 0xff7f, 0);
}

/// The tests from `setup_run_child` to `setup_cleanup`, in a process whose
/// session leader is `sid`.
fn run_tests(m: &mut User, master: usize, slave: usize, sid: isize) {
    ignore_signal(m, SIGHUP);
    ignore_signal(m, SIGTTIN);
    ignore_signal(m, SIGTTOU);

    not_our_tty(m, master, slave);
    if !is_leader(sid) {
        nonleader_set_tty(master, slave);
    }

    barrier(m);

    if is_leader(sid) {
        leader_set_unset_tty(m, master, slave, sid);
    }

    kill_child(m, sid);

    // `setup_run_child_with_tty`: a process sees the controlling terminal it
    // had when it started, so the child is replaced by a new one.
    let memory = *m;
    let child = fork_tid(m.room(1), move || {
        let mut m = memory;
        let me = syscall(GETPID, &[]);
        assert_eq!(syscall(SETPGID, &[0, 0]), 0);
        ignore_signal(&mut m, SIGHUP);
        ignore_signal(&mut m, SIGTTIN);
        ignore_signal(&mut m, SIGTTOU);
        tests_with_tty(&mut m, master, slave, sid, me);
        0
    });
    assert!(child >= 0);
    ignore_signal(m, SIGHUP);
    ignore_signal(m, SIGTTIN);
    ignore_signal(m, SIGTTOU);
    tests_with_tty(m, master, slave, sid, child);
}

/// The tests that need the controlling terminal that the leader has taken:
/// `test_query_foreground`, the second `BARRIER` and `test_set_foreground`.
fn tests_with_tty(m: &mut User, master: usize, slave: usize, sid: isize, child: isize) {
    query_foreground(m, master, slave, sid);

    barrier(m);

    set_foreground(m, master, slave, sid, child);

    // `setup_cleanup`
    kill_child(m, sid);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let (master, slave) = openpty(&mut m);

    // `setup_run_in_new_session`: the child is the session leader that the
    // tests need; the parent waits for it.
    let memory = m;
    let leader = fork_tid(m.room(1), move || {
        let mut m = memory;
        let sid = syscall(SETSID, &[]);
        assert!(sid >= 0);

        // `setup_run_child`: the child is not a session leader; both go on.
        let memory = m;
        let child = fork_tid(m.room(1), move || {
            let mut m = memory;
            // `child = getpid()`, which only `set_foreground` would read.
            syscall(GETPID, &[]);
            assert_eq!(syscall(SETPGID, &[0, 0]), 0);
            run_tests(&mut m, master, slave, sid);
            0
        });
        assert!(child >= 0);
        run_tests(&mut m, master, slave, sid);
        0
    });
    assert!(leader >= 0);

    // The parent wants the session leader to have exited with 0.
    let status = m.value(-1i32);
    assert!(syscall(WAIT4, &[usize::MAX, status.0, 0, 0]) > 0);
    assert_eq!(status.load() & 0xff7f, 0);
    exit_group(0)
}
