//! Asterinas, `fs/sync/sync.c`: `syncfs` on a descriptor syncs the file system
//! that the file behind it is on. It succeeds on a file that the test makes and
//! on both ends of a pipe, and it refuses a descriptor that is not open, and one
//! that was opened with `O_PATH`, with `EBADF`.
//! From `fs/sync/sync.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const UNLINK: usize = 87;
const OPENAT: usize = 257;
const PIPE2: usize = 293;
const SYNCFS: usize = 306;

// The flags of `open`, and the error that the test expects.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_RDWR: usize = 0o2;
const O_CREAT: usize = 0o100;
const O_TRUNC: usize = 0o1000;
const O_PATH: usize = 0x20_0000;
const EBADF: isize = 9;

/// `TEST_FILE` of the test.
const TEST_FILE: &str = "/tmp/syncfs_test_file";

/// `test_syncfs_file`: a file is made, synced, closed and unlinked.
fn test_syncfs_file(m: &mut User) {
    let path = m.str(TEST_FILE);
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_TRUNC, 0o600],
    ));

    assert_eq!(syscall(SYNCFS, &[fd]), 0);

    assert_eq!(syscall(CLOSE, &[fd]), 0);

    assert_eq!(syscall(UNLINK, &[path]), 0);
}

/// `test_syncfs_pipe`: both ends of a pipe are synced, then closed.
fn test_syncfs_pipe(m: &mut User) {
    let fds = m.value([-1i32; 2]);
    assert_eq!(syscall(PIPE2, &[fds.0, 0]), 0);

    let [read_end, write_end] = fds.load();
    assert_eq!(syscall(SYNCFS, &[read_end as usize]), 0);
    assert_eq!(syscall(SYNCFS, &[write_end as usize]), 0);

    assert_eq!(syscall(CLOSE, &[read_end as usize]), 0);
    assert_eq!(syscall(CLOSE, &[write_end as usize]), 0);
}

/// `test_syncfs_bad_fd`: a descriptor that is not open is refused.
fn test_syncfs_bad_fd() {
    assert_eq!(syscall(SYNCFS, &[usize::MAX]), -EBADF);
}

/// `test_syncfs_opath_fd`: a descriptor that was opened with `O_PATH` is
/// refused as well; the file is unlinked after it.
fn test_syncfs_opath_fd(m: &mut User) {
    let path = m.str(TEST_FILE);
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_TRUNC, 0o600],
    ));
    assert_eq!(syscall(CLOSE, &[fd]), 0);

    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_RDONLY | O_PATH],
    ));
    assert_eq!(syscall(SYNCFS, &[fd]), -EBADF);
    assert_eq!(syscall(CLOSE, &[fd]), 0);

    assert_eq!(syscall(UNLINK, &[path]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    test_syncfs_file(&mut m);
    test_syncfs_pipe(&mut m);
    test_syncfs_bad_fd();
    test_syncfs_opath_fd(&mut m);
    exit_group(0)
}
