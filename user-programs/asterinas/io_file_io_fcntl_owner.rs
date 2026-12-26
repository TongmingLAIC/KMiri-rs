//! Asterinas, `io/file_io/fcntl_owner.c`: the owner of an open file, which
//! `F_SETOWN` sets, is shared by the descriptors that refer to that open file,
//! so a `dup` of a descriptor sees the owner set through the other one, while
//! a second `open` of the same file does not; setting it to 0 through either
//! descriptor clears it for both.
//! From `io/file_io/fcntl_owner.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const DUP: usize = 32;
const GETPID: usize = 39;
const FCNTL: usize = 72;
const UNLINK: usize = 87;
const OPENAT: usize = 257;

// The commands of `fcntl`.
const F_SETOWN: usize = 8;
const F_GETOWN: usize = 9;

// The flags of `open`.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 0o2;
const O_CREAT: usize = 0o100;
const O_TRUNC: usize = 0o1000;

/// `TEST_FILE` of the test.
const TEST_FILE: &str = "/tmp/fcntl_owner_regression";

/// `setup_create`: the file that the test works on, made empty and closed.
fn setup_create(m: &mut User) {
    let path = m.str(TEST_FILE);
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_TRUNC, 0o666],
    ));
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_dup_shares_owner`: the owner set through one descriptor is what a
/// duplicate of it reads, and a separate `open` of the file reads 0.
fn dup_shares_owner(m: &mut User) {
    let path = m.str(TEST_FILE);
    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDWR]));
    let duplicated_fd = ok(syscall(DUP, &[fd]));
    let separate_fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDWR]));
    let pid = ok(syscall(GETPID, &[]));

    assert_eq!(syscall(FCNTL, &[fd, F_SETOWN, pid]), 0);
    assert_eq!(syscall(FCNTL, &[duplicated_fd, F_GETOWN, 0]), pid as isize);
    assert_eq!(syscall(FCNTL, &[separate_fd, F_GETOWN, 0]), 0);

    assert_eq!(syscall(FCNTL, &[duplicated_fd, F_SETOWN, 0]), 0);
    assert_eq!(syscall(FCNTL, &[fd, F_GETOWN, 0]), 0);

    assert_eq!(syscall(CLOSE, &[separate_fd]), 0);
    assert_eq!(syscall(CLOSE, &[duplicated_fd]), 0);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `setup_cleanup`: the file is removed.
fn setup_cleanup(m: &mut User) {
    let path = m.str(TEST_FILE);
    assert_eq!(syscall(UNLINK, &[path]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    setup_create(&mut m);
    dup_shares_owner(&mut m);
    setup_cleanup(&mut m);
    exit_group(0)
}
