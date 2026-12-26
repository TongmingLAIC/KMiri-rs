//! Asterinas, `fs/inotify/inotify_o_path.c`: opening and closing a file with
//! `O_PATH` makes no inotify event on a watch of its directory, while a normal
//! open does.
//! From `fs/inotify/inotify_o_path.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const POLL: usize = 7;
const UNLINK: usize = 87;
const INOTIFY_ADD_WATCH: usize = 254;
const INOTIFY_RM_WATCH: usize = 255;
const OPENAT: usize = 257;
const INOTIFY_INIT1: usize = 294;

// The flags of the calls (`fcntl.h`, `sys/inotify.h`, `poll.h`).
const AT_FDCWD: usize = -100isize as usize;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 0o1;
const O_CREAT: usize = 0o100;
const O_PATH: usize = 0o10000000;
const IN_NONBLOCK: usize = 0o4000;
const IN_CLOSE_NOWRITE: usize = 0x10;
const IN_OPEN: usize = 0x20;
const POLLIN: u32 = 1;

const TEST_DIR: &str = "/tmp";
const TEST_FILE: &str = "/tmp/inotify_o_path_test";

/// Opens the test file with `flags`, which must succeed, and closes it.
fn open_and_close(m: &mut User, flags: usize) {
    let path = m.str(TEST_FILE);
    let fd = if flags & O_CREAT != 0 {
        syscall(OPENAT, &[AT_FDCWD, path, flags, 0o644])
    } else {
        syscall(OPENAT, &[AT_FDCWD, path, flags])
    };
    assert!(fd >= 0);
    assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
}

/// Creates the target file, watches its directory, opens the file with
/// `flags` and asserts that `poll` finds `ready` descriptors with events.
fn open_and_poll(m: &mut User, flags: usize, ready: isize) {
    // Create the target file.
    open_and_close(m, O_CREAT | O_WRONLY);

    // Set up inotify on the parent directory.
    let ifd = syscall(INOTIFY_INIT1, &[IN_NONBLOCK]);
    assert!(ifd >= 0);
    let ifd = ifd as usize;
    let mask = IN_OPEN | IN_CLOSE_NOWRITE;
    let wd = syscall(INOTIFY_ADD_WATCH, &[ifd, m.str(TEST_DIR), mask]);
    assert!(wd >= 0);

    open_and_close(m, flags);

    // Poll the inotify descriptor. A `struct pollfd` is the descriptor and,
    // in one word here, `events` and `revents`.
    let pfd = m.value([ifd as u32, POLLIN]);
    assert_eq!(syscall(POLL, &[pfd.0, 1, 0]), ready);

    assert_eq!(syscall(INOTIFY_RM_WATCH, &[ifd, wd as usize]), 0);
    assert_eq!(syscall(CLOSE, &[ifd]), 0);
    assert_eq!(syscall(UNLINK, &[m.str(TEST_FILE)]), 0);
}

/// An `O_PATH` open must not generate any event.
fn o_path_open_suppresses_events(m: &mut User) {
    open_and_poll(m, O_PATH, 0);
}

/// A normal open generates `IN_OPEN`: a check that inotify itself works.
fn normal_open_generates_events(m: &mut User) {
    open_and_poll(m, O_RDONLY, 1);
}

pub fn main() {
    let mut m = User::new(0x8000);
    o_path_open_suppresses_events(&mut m);
    normal_open_generates_events(&mut m);
    exit_group(0)
}
