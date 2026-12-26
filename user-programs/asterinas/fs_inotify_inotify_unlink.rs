//! Asterinas, `fs/inotify/inotify_unlink.c`: a file that `unlink` has deleted
//! keeps its descriptor, and the entry of `/proc/self/fd` for it leads to its
//! inode, but that inode is deleted, so `inotify_add_watch` on the entry
//! answers `ENOENT` and adds no watch on Asterinas (the C expects it to succeed
//! elsewhere).
//! From `fs/inotify/inotify_unlink.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const UNLINK: usize = 87;
const INOTIFY_ADD_WATCH: usize = 254;
const OPENAT: usize = 257;
const INOTIFY_INIT1: usize = 294;

// The flags of the calls (`fcntl.h`, `sys/inotify.h`).
const AT_FDCWD: isize = -100;
const O_WRONLY: usize = 0o1;
const O_CREAT: usize = 0o100;
/// `IN_NONBLOCK`, which `inotify_init1` takes; it is `O_NONBLOCK`.
const IN_NONBLOCK: usize = 0o4000;

/// `IN_DELETE_SELF` of `sys/inotify.h`.
const IN_DELETE_SELF: usize = 0x400;

// Errors.
const ENOENT: isize = 2;

/// `TEST_FILE` of the test.
const TEST_FILE: &str = "/tmp/test1";

/// The entry of `/proc/self/fd` for the descriptor that the test opens, whose
/// number the test asserts to be 4.
const PROC_FD: &str = "/proc/self/fd/4";

/// `unlink_add`: the file is unlinked while its descriptor is open, and the
/// watch on the deleted inode is refused.
fn unlink_add(m: &mut User) {
    let path = m.str(TEST_FILE);

    // `TEST_SUCC(inotify_init1(O_NONBLOCK))`: the call did not fail.
    let inotify_fd = syscall(INOTIFY_INIT1, &[IN_NONBLOCK]);
    assert!(inotify_fd >= 0, "inotify_init1: errno={}", -inotify_fd);
    let inotify_fd = inotify_fd as usize;

    // `TEST_RES(open(TEST_FILE, O_CREAT | O_WRONLY, 0644), _ret == 4)`.
    let fd = syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_WRONLY | O_CREAT, 0o644],
    );
    assert_eq!(fd, 4, "open: errno={}", -fd);

    // `TEST_SUCC(unlink(TEST_FILE))`.
    let unlinked = syscall(UNLINK, &[path]);
    assert_eq!(unlinked, 0, "unlink: errno={}", -unlinked);

    // `TEST_ERRNO(inotify_add_watch(inotify_fd, "/proc/self/fd/4",
    // IN_DELETE_SELF), ENOENT)`.
    let proc_fd = m.str(PROC_FD);
    let watch = syscall(INOTIFY_ADD_WATCH, &[inotify_fd, proc_fd, IN_DELETE_SELF]);
    assert_eq!(watch, -ENOENT, "inotify_add_watch: errno={}", -watch);

    // `TEST_SUCC(close(fd))` and `TEST_SUCC(close(inotify_fd))`.
    assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
    assert_eq!(syscall(CLOSE, &[inotify_fd]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    unlink_add(&mut m);
    exit_group(0)
}
