//! Asterinas, `fs/pseudofs/pseudo_dentry.c`: what `readlink` of
//! `/proc/self/fd` shows for pipes, sockets, anonymous inodes, a memfd and a
//! namespace file, and that the number in such a name is the inode number.
//! From `fs/pseudofs/pseudo_dentry.c` (`fs/pseudofs/pseudo_file_create.h`,
//! `pseudo_file_cleanup.h`).
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const PAUSE: usize = 34;
const SOCKETPAIR: usize = 53;
const WAIT4: usize = 61;
const KILL: usize = 62;
const OPENAT: usize = 257;
const TIMERFD_CREATE: usize = 283;
const SIGNALFD4: usize = 289;
const EVENTFD2: usize = 290;
const EPOLL_CREATE1: usize = 291;
const PIPE2: usize = 293;
const INOTIFY_INIT1: usize = 294;
const MEMFD_CREATE: usize = 319;
const PIDFD_OPEN: usize = 434;

// The flags of the calls. The `*_CLOEXEC` flags of all of them are
// `O_CLOEXEC`.
const AT_FDCWD: usize = -100isize as usize;
const O_RDONLY: usize = 0;
const CLOEXEC: usize = 0o2000000;
const MFD_CLOEXEC: usize = 1;
const AF_UNIX: usize = 1;
const SOCK_STREAM: usize = 1;
const CLOCK_MONOTONIC: usize = 1;
const SIGKILL: usize = 9;
const SIGUSR1: usize = 10;

/// `char path[64]`.
const PATH_SIZE: usize = 64;
const READLINK: usize = 89;

/// `char buf[256]`.
const BUF_SIZE: usize = 256;
/// `struct stat`: 144 bytes, with `st_ino` at 8.
const STAT_SIZE: usize = 144;
const ST_INO: usize = 8;

/// The descriptors and the child that the setup makes.
#[derive(Clone, Copy)]
struct Fixture {
    pipe_1: [usize; 2],
    pipe_2: [usize; 2],
    sock: [usize; 2],
    epoll_fd: usize,
    event_fd: usize,
    timer_fd: usize,
    signal_fd: usize,
    inotify_fd: usize,
    pid_fd: usize,
    mem_fd: usize,
    ns_uts_fd: usize,
    child: usize,
}

/// The result of a call of the setup, which must not fail.
#[track_caller]
fn check(result: isize) -> usize {
    assert!(result >= 0);
    result as usize
}

/// `pipe`.
fn pipe(m: &mut User) -> [usize; 2] {
    let fds = m.room::<[u32; 2]>(1);
    check(syscall(PIPE2, &[fds.0, 0]));
    fds.load().map(|fd| fd as usize)
}

/// `FN_SETUP(create)` of `pseudo_file_create.h`.
fn create(m: &mut User) -> Fixture {
    let pipe_1 = pipe(m);
    let pipe_2 = pipe(m);
    let pair = m.room::<[u32; 2]>(1);
    check(syscall(SOCKETPAIR, &[AF_UNIX, SOCK_STREAM, 0, pair.0]));
    let sock = pair.load().map(|fd| fd as usize);

    let epoll_fd = check(syscall(EPOLL_CREATE1, &[CLOEXEC]));
    let event_fd = check(syscall(EVENTFD2, &[0, CLOEXEC]));
    let timer_fd = check(syscall(TIMERFD_CREATE, &[CLOCK_MONOTONIC, CLOEXEC]));
    let inotify_fd = check(syscall(INOTIFY_INIT1, &[0]));
    let name = m.str("test_memfd");
    let mem_fd = check(syscall(MEMFD_CREATE, &[name, MFD_CLOEXEC]));

    // The signal set with `SIGUSR1` alone.
    let mask = m.value(1u64 << (SIGUSR1 - 1));
    let signal_fd = check(syscall(SIGNALFD4, &[usize::MAX, mask.0, 8, CLOEXEC]));

    let child = check(fork_tid(m.room(1), || {
        syscall(PAUSE, &[]);
        // `exit(-1)`.
        usize::MAX
    }));
    let pid_fd = check(syscall(PIDFD_OPEN, &[child, 0]));

    let uts = m.str("/proc/self/ns/uts");
    let ns_uts_fd = check(syscall(OPENAT, &[AT_FDCWD, uts, O_RDONLY]));

    Fixture {
        pipe_1,
        pipe_2,
        sock,
        epoll_fd,
        event_fd,
        timer_fd,
        signal_fd,
        inotify_fd,
        pid_fd,
        mem_fd,
        ns_uts_fd,
        child,
    }
}

/// Whether the link of `fd` in `/proc/self/fd` starts with `expect_prefix` and,
/// with `check_ino`, goes on with the inode number of `fd` and a `]`; returns 0
/// or -1.
fn readlink_check(m: &User, fd: usize, expect_prefix: &str, check_ino: bool) -> isize {
    // What the call uses is free again when it returns.
    let mut m = *m;
    let path = m.room::<u8>(PATH_SIZE);
    let buf = m.room::<u8>(BUF_SIZE);
    let st = m.room::<u8>(STAT_SIZE);

    let written = put_text(path, format_args!("/proc/self/fd/{fd}"));
    assert!(written > 0 && written < PATH_SIZE);
    path.at(written).store(0);

    let len = syscall(READLINK, &[path.0, buf.0, BUF_SIZE - 1]);
    if len < 0 {
        return -1;
    }
    buf.at(len as usize).store(0);

    if !buf.holds(expect_prefix.as_bytes()) {
        return -1;
    }

    if check_ino {
        // `strtoul` of what follows the prefix.
        let ino_p = buf.at(expect_prefix.len());
        let mut ino = 0u64;
        let mut end = 0;
        while ino_p.at(end).load().is_ascii_digit() {
            ino = ino * 10 + u64::from(ino_p.at(end).load() - b'0');
            end += 1;
        }
        if end == 0 || ino_p.at(end).load() != b']' || ino_p.at(end + 1).load() != 0 {
            return -1;
        }
        if syscall(FSTAT, &[fd, st.0]) < 0 || st.field::<u64>(ST_INO).load() != ino {
            return -1;
        }
    }

    0
}

fn pseudo_dentry(m: &mut User, f: Fixture) {
    assert_eq!(readlink_check(m, f.pipe_1[0], "pipe:[", true), 0);
    assert_eq!(readlink_check(m, f.pipe_1[1], "pipe:[", true), 0);

    assert_eq!(readlink_check(m, f.sock[0], "socket:[", true), 0);
    assert_eq!(readlink_check(m, f.sock[1], "socket:[", true), 0);

    let anon = [
        (f.epoll_fd, "anon_inode:[eventpoll]"),
        (f.event_fd, "anon_inode:[eventfd]"),
        (f.timer_fd, "anon_inode:[timerfd]"),
        (f.signal_fd, "anon_inode:[signalfd]"),
        (f.inotify_fd, "anon_inode:inotify"),
        (f.pid_fd, "anon_inode:[pidfd]"),
        (f.mem_fd, "/memfd:test_memfd"),
    ];
    for (fd, name) in anon {
        assert_eq!(readlink_check(m, fd, name, false), 0, "{name}");
    }

    assert_eq!(readlink_check(m, f.ns_uts_fd, "uts:[", true), 0);
}

/// `FN_SETUP(cleanup)` of `pseudo_file_cleanup.h`.
fn cleanup(f: Fixture) {
    for fd in [
        f.pipe_1[0],
        f.pipe_1[1],
        f.pipe_2[0],
        f.pipe_2[1],
        f.sock[0],
        f.sock[1],
        f.epoll_fd,
        f.event_fd,
        f.timer_fd,
        f.signal_fd,
        f.inotify_fd,
        f.pid_fd,
        f.mem_fd,
        f.ns_uts_fd,
    ] {
        assert!(syscall(CLOSE, &[fd]) >= 0);
    }
    assert!(syscall(KILL, &[f.child, SIGKILL]) >= 0);
    assert!(syscall(WAIT4, &[f.child, 0, 0, 0]) >= 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let f = create(&mut m);
    pseudo_dentry(&mut m, f);
    cleanup(f);
    exit_group(0)
}
