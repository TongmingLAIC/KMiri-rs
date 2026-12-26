//! Asterinas, `fs/inotify/inotify_close.c`: the descriptor that `close_range`
//! closes, and the one that `dup2` replaces, are reported as closed
//! (`IN_CLOSE_NOWRITE`) to the watch on their directory.
//! From `fs/inotify/inotify_close.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const DUP2: usize = 33;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const INOTIFY_ADD_WATCH: usize = 254;
const OPENAT: usize = 257;
const INOTIFY_INIT1: usize = 294;
const CLOSE_RANGE: usize = 436;

// The flags of the calls (`fcntl.h`, `sys/inotify.h`).
const AT_FDCWD: usize = -100isize as usize;
const O_RDONLY: usize = 0;
const O_CREAT: usize = 0o100;
const O_NONBLOCK: usize = 0o4000;
const IN_CLOSE_NOWRITE: u32 = 0x10;

const TEST_DIR: &str = "/tmp/inotify_close";
const CLOSE_RANGE_FILE: &str = "/tmp/inotify_close/close_range_file";
const CLOSE_RANGE_NAME: &[u8] = b"close_range_file\0";
const DUP2_FILE: &str = "/tmp/inotify_close/dup2_file";
const DUP2_NAME: &[u8] = b"dup2_file\0";

/// `struct inotify_event`: 16 bytes before the name, with `mask` at 4.
const EVENT_SIZE: usize = 16;
const EVENT_MASK: usize = 4;
const EVENT_BUF_SIZE: usize = EVENT_SIZE + 64;

fn init(m: &mut User) -> usize {
    assert!(syscall(MKDIR, &[m.str(TEST_DIR), 0o700]) >= 0);
    let inotify_fd = syscall(INOTIFY_INIT1, &[O_NONBLOCK]);
    assert!(inotify_fd >= 0);
    let inotify_fd = inotify_fd as usize;
    let dir = m.str(TEST_DIR);
    let mask = IN_CLOSE_NOWRITE as usize;
    assert!(syscall(INOTIFY_ADD_WATCH, &[inotify_fd, dir, mask]) >= 0);
    inotify_fd
}

/// Reads the next event and accepts only the close event of `name`, which ends
/// with its 0; returns 0 or -1.
fn read_close_event(m: &mut User, inotify_fd: usize, name: &[u8]) -> isize {
    let event = m.room::<u8>(EVENT_BUF_SIZE);

    let len = syscall(READ, &[inotify_fd, event.0, EVENT_BUF_SIZE]);
    if len < EVENT_SIZE as isize {
        return -1;
    }

    if event.field::<u32>(EVENT_MASK).load() != IN_CLOSE_NOWRITE {
        return -1;
    }

    if !event.at(EVENT_SIZE).holds(name) {
        return -1;
    }

    0
}

/// `open(path, flags, 0600)`, which must succeed.
fn open(m: &mut User, path: &str, flags: usize) -> usize {
    let path = m.str(path);
    let fd = if flags & O_CREAT != 0 {
        syscall(OPENAT, &[AT_FDCWD, path, flags, 0o600])
    } else {
        syscall(OPENAT, &[AT_FDCWD, path, flags])
    };
    assert!(fd >= 0);
    fd as usize
}

fn close_range_reports_close(m: &mut User, inotify_fd: usize) {
    let fd = open(m, CLOSE_RANGE_FILE, O_CREAT | O_RDONLY);

    assert_eq!(syscall(CLOSE_RANGE, &[fd, fd, 0]), 0);
    assert_eq!(read_close_event(m, inotify_fd, CLOSE_RANGE_NAME), 0);
}

fn dup2_reports_replaced_fd_close(m: &mut User, inotify_fd: usize) {
    let old_fd = open(m, "/dev/null", O_RDONLY);
    let new_fd = open(m, DUP2_FILE, O_CREAT | O_RDONLY);

    assert_eq!(syscall(DUP2, &[old_fd, new_fd]), new_fd as isize);
    assert_eq!(read_close_event(m, inotify_fd, DUP2_NAME), 0);
    assert_eq!(syscall(CLOSE, &[old_fd]), 0);
    assert_eq!(syscall(CLOSE, &[new_fd]), 0);
}

fn cleanup(m: &mut User, inotify_fd: usize) {
    assert!(syscall(CLOSE, &[inotify_fd]) >= 0);
    assert!(syscall(UNLINK, &[m.str(CLOSE_RANGE_FILE)]) >= 0);
    assert!(syscall(UNLINK, &[m.str(DUP2_FILE)]) >= 0);
    assert!(syscall(RMDIR, &[m.str(TEST_DIR)]) >= 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let inotify_fd = init(&mut m);
    close_range_reports_close(&mut m, inotify_fd);
    dup2_reports_replaced_fd_close(&mut m, inotify_fd);
    cleanup(&mut m, inotify_fd);
    exit_group(0)
}
