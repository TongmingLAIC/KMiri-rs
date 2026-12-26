//! Asterinas, `fs/procfs/fd.c`: `open` of the entries of `/proc/self/fd` whose
//! name is `INT_MAX`, a number that does not fit in an `int`, or a negative one.
//! The name is read as an `int`, so none of these names a descriptor of the
//! process, and every one of them gives `ENOENT`.
//! From `fs/procfs/fd.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

const OPENAT: usize = 257;

// The flags of the call (`fcntl.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;

const ENOENT: isize = 2;

/// `open(path, O_RDONLY)`: `openat(AT_FDCWD, path, O_RDONLY)`, with no mode,
/// since the flags have no `O_CREAT`.
fn open(m: &mut User, path: &str) -> isize {
    syscall(OPENAT, &[AT_FDCWD as usize, m.str(path), O_RDONLY])
}

/// `test_invalid_fd`.
fn test_invalid_fd(m: &mut User) {
    // `INT_MAX`, and one and two past it.
    assert_eq!(open(m, "/proc/self/fd/2147483647"), -ENOENT);
    assert_eq!(open(m, "/proc/self/fd/2147483648"), -ENOENT);
    assert_eq!(open(m, "/proc/self/fd/2147483649"), -ENOENT);

    // `UINT_MAX`, and one and two past it.
    assert_eq!(open(m, "/proc/self/fd/4294967295"), -ENOENT);
    assert_eq!(open(m, "/proc/self/fd/4294967296"), -ENOENT);
    assert_eq!(open(m, "/proc/self/fd/4294967297"), -ENOENT);

    // `-1`, `INT_MIN`, and `-(UINT_MAX + 1)`.
    assert_eq!(open(m, "/proc/self/fd/-1"), -ENOENT);
    assert_eq!(open(m, "/proc/self/fd/-2147483648"), -ENOENT);
    assert_eq!(open(m, "/proc/self/fd/-4294967296"), -ENOENT);
}

pub fn main() {
    let mut m = User::new(0x8000);
    test_invalid_fd(&mut m);
    exit_group(0)
}
