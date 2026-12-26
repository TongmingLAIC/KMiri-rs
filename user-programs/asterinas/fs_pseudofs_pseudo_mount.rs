//! Asterinas, `fs/pseudofs/pseudo_mount.c`: the `mnt_id` that
//! `/proc/self/fdinfo` shows is the same for the pipes, for the sockets and for
//! the anonymous inodes, and differs between these groups, the memfd, the
//! pidfd and the namespace file.
//! From `fs/pseudofs/pseudo_mount.c` (`fs/pseudofs/pseudo_file_create.h`,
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
const READ: usize = 0;

/// `struct stat`: 144 bytes, with `st_blksize` at 56.
const STAT_SIZE: usize = 144;
const ST_BLKSIZE: usize = 56;
/// `BUFSIZ`, the largest buffer of a stream.
const BUFSIZ: usize = 8192;
/// `char line[256]`.
const LINE_SIZE: usize = 256;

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

/// The stream of `fopen`: the descriptor and its buffer, which the C library
/// makes as large as `st_blksize` when it is first read.
struct Stream {
    fd: usize,
    buffer: UPtr<u8>,
    size: usize,
    next: usize,
    end: usize,
}

impl Stream {
    fn open(m: &mut User, fd: usize) -> Self {
        let st = m.room::<u8>(STAT_SIZE);
        let mut size = BUFSIZ;
        if syscall(FSTAT, &[fd, st.0]) == 0 {
            let block = st.field::<i64>(ST_BLKSIZE).load();
            if block > 0 && (block as usize) < BUFSIZ {
                size = block as usize;
            }
        }
        Stream {
            fd,
            buffer: m.room(size),
            size,
            next: 0,
            end: 0,
        }
    }

    /// `fgets`: the next line, with its newline, and its length; 0 at the end.
    fn line(&mut self, line: &mut [u8; LINE_SIZE]) -> usize {
        let mut len = 0;
        while len < LINE_SIZE - 1 {
            if self.next == self.end {
                let got = syscall(READ, &[self.fd, self.buffer.0, self.size]);
                if got <= 0 {
                    break;
                }
                self.next = 0;
                self.end = got as usize;
            }
            line[len] = self.buffer.at(self.next).load();
            self.next += 1;
            len += 1;
            if line[len - 1] == b'\n' {
                break;
            }
        }
        len
    }
}

/// `sscanf(line, "mnt_id:\t%d", &mnt_id)`: 1 if it stored a number, 0 if the
/// line is another one, -1 if the line ends before the number.
fn scan_mnt_id(line: &[u8], mnt_id: &mut i32) -> isize {
    let prefix = b"mnt_id:";
    let common = line.len().min(prefix.len());
    if line[..common] != prefix[..common] {
        return 0;
    }
    let rest = line[common..].trim_ascii_start();
    if common < prefix.len() || rest.is_empty() {
        return -1;
    }
    let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
    if digits == 0 {
        return 0;
    }
    *mnt_id = rest[..digits]
        .iter()
        .fold(0, |n, &digit| n * 10 + i32::from(digit - b'0'));
    1
}

/// The `mnt_id` of `/proc/self/fdinfo/<fd>`, -1 if it is not shown; `None` if
/// the file cannot be opened.
fn read_fdinfo_mnt_id(m: &User, fd: usize) -> Option<i32> {
    // What the call uses is free again when it returns.
    let mut m = *m;
    let path = m.room::<u8>(PATH_SIZE);
    let len = put_text(path, format_args!("/proc/self/fdinfo/{fd}"));
    assert!(len > 0 && len < PATH_SIZE);
    path.at(len).store(0);

    let file = syscall(OPENAT, &[AT_FDCWD, path.0, O_RDONLY]);
    if file < 0 {
        return None;
    }
    let mut stream = Stream::open(&mut m, file as usize);

    let mut mnt_id = -1;
    let mut line = [0; LINE_SIZE];
    loop {
        let len = stream.line(&mut line);
        if len == 0 {
            break;
        }
        let scanned = scan_mnt_id(&line[..len], &mut mnt_id);
        assert!(scanned >= 0);
        if scanned == 1 {
            break;
        }
    }
    assert!(syscall(CLOSE, &[stream.fd]) >= 0);

    Some(mnt_id)
}

fn pseudo_mount(m: &mut User, f: Fixture) {
    let anon = [
        f.epoll_fd,
        f.event_fd,
        f.timer_fd,
        f.signal_fd,
        f.inotify_fd,
    ];
    let groups: [&[usize]; 6] = [
        &f.pipe_1,
        &f.sock,
        &anon,
        &[f.mem_fd],
        &[f.pid_fd],
        &[f.ns_uts_fd],
    ];
    let mut mnt_ids = [-1; 6];

    for (fds, mnt_id) in groups.iter().zip(&mut mnt_ids) {
        let base = read_fdinfo_mnt_id(m, fds[0]);
        assert!(base.is_some());
        for &fd in &fds[1..] {
            assert_eq!(read_fdinfo_mnt_id(m, fd), base);
        }
        *mnt_id = base.unwrap();
    }

    for i in 0..mnt_ids.len() {
        for j in i + 1..mnt_ids.len() {
            assert_ne!(mnt_ids[i], mnt_ids[j]);
        }
    }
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
    pseudo_mount(&mut m, f);
    cleanup(f);
    exit_group(0)
}
