//! Asterinas, `device/full.c`: `/dev/full` is character device 1:7 of mode
//! 0666; it reads as zeros, every write fails with `ENOSPC`, also one of
//! nothing, and it polls as readable and writable.
//! From `device/full.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const POLL: usize = 7;
const PWRITE64: usize = 18;
const OPENAT: usize = 257;

// The flags of the calls.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;
const POLLIN: u16 = 0x001;
const POLLOUT: u16 = 0x004;
const S_IFMT: u32 = 0o170_000;
const S_IFCHR: u32 = 0o020_000;

// Errors.
const EFAULT: isize = 14;
const ENOSPC: isize = 28;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at 24 and
/// `st_rdev` at 40.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;
const ST_RDEV: usize = 40;

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6.
const POLLFD_SIZE: usize = 8;
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;

const READ_SIZE: usize = 100;

/// `makedev(0x1, 0x7)`.
const FULL_DEVICE: u64 = 0x107;

/// `fstat`.
fn test_fstat(m: &mut User, fd: usize) {
    let stat = m.room::<u8>(STAT_SIZE);
    assert!(syscall(FSTAT, &[fd, stat.0]) >= 0);
    let mode = stat.field::<u32>(ST_MODE).load();
    assert_eq!(mode & S_IFMT, S_IFCHR);
    assert_eq!(stat.field::<u64>(ST_RDEV).load(), FULL_DEVICE);
    assert_eq!(mode & 0o777, 0o666);
}

/// `read`: zeros; a `NULL` buffer matters only when something is read.
fn test_read(fd: usize, buffer: UPtr<u8>) {
    buffer.put(&[1; READ_SIZE]);

    assert_eq!(
        syscall(READ, &[fd, buffer.0, READ_SIZE]),
        READ_SIZE as isize
    );
    assert!(buffer.holds(&[0; READ_SIZE]));
    assert_eq!(syscall(READ, &[fd, buffer.0, 0]), 0);

    assert_eq!(syscall(READ, &[fd, 0, 1]), -EFAULT);
    assert_eq!(syscall(READ, &[fd, 0, 0]), 0);
}

/// `write`, also positional: there is no space.
fn test_write(fd: usize, buffer: UPtr<u8>) {
    assert_eq!(syscall(WRITE, &[fd, buffer.0, 1]), -ENOSPC);
    assert_eq!(syscall(WRITE, &[fd, buffer.0, 0]), -ENOSPC);

    assert_eq!(syscall(WRITE, &[fd, 0, 1]), -ENOSPC);
    assert_eq!(syscall(WRITE, &[fd, 0, 0]), -ENOSPC);

    assert_eq!(syscall(PWRITE64, &[fd, buffer.0, 0, 0]), -ENOSPC);
    assert_eq!(syscall(PWRITE64, &[fd, buffer.0, 1, 0]), -ENOSPC);
}

/// `poll`.
fn test_poll(m: &mut User, fd: usize) {
    let pfd = m.room::<u8>(POLLFD_SIZE);
    pfd.field::<i32>(POLLFD_FD).store(fd as i32);
    pfd.field::<u16>(POLLFD_EVENTS).store(POLLIN | POLLOUT);
    assert!(syscall(POLL, &[pfd.0, 1, 0]) >= 0);
    assert_eq!(pfd.field::<u16>(POLLFD_REVENTS).load(), POLLIN | POLLOUT);
}

pub fn main() {
    let mut m = User::new(0x8000);
    // The global `buffer` of the test.
    let buffer = m.room::<u8>(READ_SIZE);

    // `setup_open`.
    let path = m.str("/dev/full");
    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDWR, 0]));

    test_fstat(&mut m, fd);
    test_read(fd, buffer);
    test_write(fd, buffer);
    test_poll(&mut m, fd);

    // `setup_close`.
    assert!(syscall(CLOSE, &[fd]) >= 0);

    exit_group(0)
}
