//! Asterinas, `io/file_io/file_err.c`: the errors of calls on file
//! descriptors. `open`, `dup` and `F_DUPFD` at and beyond `RLIMIT_NOFILE`
//! (also a limit of zero), `dup2` and `dup3` of bad descriptors, `F_SETLK`
//! ranges that do not fit in an offset, and `ftruncate` of a `memfd` to a very
//! large size.
//! From `io/file_io/file_err.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const DUP: usize = 32;
const DUP2: usize = 33;
const FCNTL: usize = 72;
const FTRUNCATE: usize = 77;
const OPENAT: usize = 257;
const DUP3: usize = 292;
const PRLIMIT64: usize = 302;
const MEMFD_CREATE: usize = 319;

// The flags and commands of the calls (`fcntl.h`, `sys/resource.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const RLIMIT_NOFILE: usize = 7;
const F_DUPFD: usize = 0;
const F_GETFD: usize = 1;
const F_SETLK: usize = 6;
const F_DUPFD_CLOEXEC: usize = 1030;
const FD_CLOEXEC: isize = 1;
const F_RDLCK: i16 = 0;
const SEEK_SET: i16 = 0;

/// The `int` -1 and `INT_MAX` as arguments of `fcntl`.
const MINUS_ONE: usize = u32::MAX as usize;
const INT_MAX: usize = i32::MAX as usize;

// Errors.
const EBADF: isize = 9;
const EINVAL: isize = 22;
const EMFILE: isize = 24;
const EOVERFLOW: isize = 75;

/// `struct flock`: 32 bytes, with `l_type` at 0, `l_whence` at 2, `l_start` at
/// 8 and `l_len` at 16.
const FLOCK_SIZE: usize = 32;
const L_TYPE: usize = 0;
const L_WHENCE: usize = 2;
const L_START: usize = 8;
const L_LEN: usize = 16;

/// `struct rlimit`: `rlim_cur` and `rlim_max`.
type Rlimit = [u64; 2];

/// `open("/etc/passwd", O_RDONLY)`.
fn open_passwd(m: &mut User) -> isize {
    let path = m.str("/etc/passwd");
    syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0])
}

/// `getrlimit(RLIMIT_NOFILE, old)`.
fn getrlimit(old: UPtr<Rlimit>) -> isize {
    syscall(PRLIMIT64, &[0, RLIMIT_NOFILE, 0, old.0])
}

/// `setrlimit(RLIMIT_NOFILE, new)`.
fn setrlimit(new: UPtr<Rlimit>) -> isize {
    syscall(PRLIMIT64, &[0, RLIMIT_NOFILE, new.0, 0])
}

/// `old` with `rlim_cur`, in user memory.
fn with_current(m: &mut User, old: UPtr<Rlimit>, current: u64) -> UPtr<Rlimit> {
    let [_, max] = old.load();
    m.value([current, max])
}

fn close(fd: usize) -> isize {
    syscall(CLOSE, &[fd])
}

fn fcntl(fd: usize, command: usize, argument: usize) -> isize {
    syscall(FCNTL, &[fd, command, argument])
}

/// `open_exceeds_rlimit`.
fn open_exceeds_rlimit(m: &mut User) {
    let old = m.room::<Rlimit>(1);
    assert_eq!(getrlimit(old), 0);
    let new_fd = ok(open_passwd(m));
    let rlim = with_current(m, old, new_fd as u64 + 1);
    assert_eq!(setrlimit(rlim), 0);

    assert_eq!(open_passwd(m), -EMFILE);

    // Closing an FD below the limit makes room for another open.
    assert_eq!(close(new_fd), 0);
    assert_eq!(open_passwd(m), new_fd as isize);

    assert_eq!(setrlimit(old), 0);
    assert_eq!(close(new_fd), 0);
}

/// `dup_out_of_range`: -1 is no descriptor.
fn dup_out_of_range(fd: usize) {
    assert_eq!(syscall(DUP2, &[fd, usize::MAX]), -EBADF);
}

/// `dup_invalid_old_preserves_new`.
fn dup_invalid_old_preserves_new(m: &mut User, fd: usize) {
    let buf = m.room::<u8>(1);
    let new_fd = ok(syscall(DUP, &[fd]));

    assert_eq!(syscall(DUP2, &[usize::MAX, new_fd]), -EBADF);
    assert_eq!(syscall(READ, &[new_fd, buf.0, 1]), 1);

    assert_eq!(syscall(DUP3, &[usize::MAX, new_fd, 0]), -EBADF);
    assert_eq!(syscall(READ, &[new_fd, buf.0, 1]), 1);

    assert_eq!(close(new_fd), 0);
}

/// `dupfd_exceeds_rlimit`.
fn dupfd_exceeds_rlimit(m: &mut User, fd: usize) {
    let old = m.room::<Rlimit>(1);
    assert_eq!(getrlimit(old), 0);
    let rlim = with_current(m, old, 64);
    assert_eq!(setrlimit(rlim), 0);

    // `F_DUPFD` and `F_DUPFD_CLOEXEC` fail with `EINVAL` if the minimum FD is
    // not below `RLIMIT_NOFILE`, instead of growing the FD table to that size.
    assert_eq!(fcntl(fd, F_DUPFD, 64), -EINVAL);
    assert_eq!(fcntl(fd, F_DUPFD_CLOEXEC, 64), -EINVAL);
    assert_eq!(fcntl(fd, F_DUPFD, INT_MAX), -EINVAL);

    assert_eq!(fcntl(fd, F_DUPFD, 63), 63);
    assert_eq!(fcntl(fd, F_DUPFD, 63), -EMFILE);
    assert_eq!(fcntl(fd, F_DUPFD_CLOEXEC, 63), -EMFILE);
    assert_eq!(close(63), 0);
    assert_eq!(fcntl(fd, F_DUPFD_CLOEXEC, 63), 63);
    assert_eq!(fcntl(63, F_GETFD, 0), FD_CLOEXEC);
    assert_eq!(close(63), 0);

    // Source-FD validation takes precedence over either invalid minimum.
    assert_eq!(fcntl(63, F_DUPFD, 64), -EBADF);
    assert_eq!(fcntl(63, F_DUPFD_CLOEXEC, 64), -EBADF);
    assert_eq!(fcntl(63, F_DUPFD, MINUS_ONE), -EBADF);
    assert_eq!(fcntl(63, F_DUPFD_CLOEXEC, MINUS_ONE), -EBADF);
    assert_eq!(fcntl(fd, F_DUPFD, MINUS_ONE), -EINVAL);
    assert_eq!(fcntl(fd, F_DUPFD_CLOEXEC, MINUS_ONE), -EINVAL);

    assert_eq!(setrlimit(old), 0);
}

/// `dup_zero_rlimit`.
fn dup_zero_rlimit(m: &mut User, fd: usize) {
    let closed_fd = ok(syscall(DUP, &[fd]));
    assert_eq!(close(closed_fd), 0);

    let old = m.room::<Rlimit>(1);
    assert_eq!(getrlimit(old), 0);
    let rlim = with_current(m, old, 0);
    assert_eq!(setrlimit(rlim), 0);

    // Existing FDs remain valid, but no new FD can be allocated.
    assert_eq!(syscall(DUP, &[fd]), -EMFILE);
    assert_eq!(fcntl(fd, F_DUPFD, 0), -EINVAL);
    assert_eq!(fcntl(fd, F_DUPFD_CLOEXEC, 0), -EINVAL);
    assert_eq!(syscall(DUP, &[closed_fd]), -EBADF);
    assert_eq!(fcntl(closed_fd, F_DUPFD, 0), -EBADF);
    assert_eq!(fcntl(closed_fd, F_DUPFD_CLOEXEC, 0), -EBADF);

    assert_eq!(setrlimit(old), 0);
}

/// `flock_overflow`.
fn flock_overflow(m: &mut User, fd: usize) {
    let fl = m.room::<u8>(FLOCK_SIZE);
    fl.field::<i16>(L_TYPE).store(F_RDLCK);
    fl.field::<i16>(L_WHENCE).store(SEEK_SET);

    // `l_start + l_len` underflows.
    fl.field::<i64>(L_START).store(-1);
    fl.field::<i64>(L_LEN).store(i64::MIN);
    assert_eq!(fcntl(fd, F_SETLK, fl.0), -EINVAL);

    // `l_start + l_len` overflows.
    fl.field::<i64>(L_START).store(2);
    fl.field::<i64>(L_LEN).store(i64::MAX);
    assert_eq!(fcntl(fd, F_SETLK, fl.0), -EOVERFLOW);
}

/// `ftruncate_large`: large expansions and shrinking.
fn ftruncate_large(m: &mut User) {
    let memfd = ok(syscall(MEMFD_CREATE, &[m.str("test_memfd"), 0]));

    assert_eq!(syscall(FTRUNCATE, &[memfd, 1 << 50]), 0);
    assert_eq!(syscall(FTRUNCATE, &[memfd, 0]), 0);

    assert_eq!(close(memfd), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);

    // `setup_open`.
    let fd = ok(open_passwd(&mut m));

    open_exceeds_rlimit(&mut m);
    dup_out_of_range(fd);
    dup_invalid_old_preserves_new(&mut m, fd);
    dupfd_exceeds_rlimit(&mut m, fd);
    dup_zero_rlimit(&mut m, fd);
    flock_overflow(&mut m, fd);
    ftruncate_large(&mut m);

    // `setup_cleanup`.
    assert!(close(fd) >= 0);

    exit_group(0)
}
