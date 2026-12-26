//! Asterinas, `fs/pseudofs/memfd_access_err.c`: what a memfd that is opened
//! again through `/proc/self/fd` allows depends on the flags of that `open`:
//! `O_PATH` allows nothing, `O_RDONLY` no changes, `O_WRONLY` no reading and no
//! mapping.
//! From `fs/pseudofs/memfd_access_err.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const MMAP: usize = 9;
const IOCTL: usize = 16;
const FCNTL: usize = 72;
const FTRUNCATE: usize = 77;
const OPENAT: usize = 257;
const FALLOCATE: usize = 285;
const MEMFD_CREATE: usize = 319;

// The flags and commands of the calls.
const AT_FDCWD: usize = -100isize as usize;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 0o1;
const O_RDWR: usize = 0o2;
const O_ACCMODE: isize = 0o3;
const O_PATH: usize = 0o10000000;
const MFD_ALLOW_SEALING: usize = 2;
const F_GETFL: usize = 3;
const F_ADD_SEALS: usize = 1033;
const F_GET_SEALS: usize = 1034;
const F_SEAL_SEAL: isize = 1;
const SEEK_SET: usize = 0;
const TCGETS: usize = 0x5401;
const PROT_READ: usize = 1;
const MAP_PRIVATE: usize = 2;

// Errors.
const EPERM: isize = 1;
const EBADF: isize = 9;
const EACCES: isize = 13;
const EINVAL: isize = 22;
const ENOTTY: isize = 25;

/// `char buf[10]` of the tests.
const BUF_SIZE: usize = 10;
/// `char memfd_path[64]`.
const PATH_SIZE: usize = 64;
const PAGE: usize = 4096;

/// Makes the memfd, and writes its path under `/proc/self/fd` at `memfd_path`.
fn create(m: &mut User, memfd_path: UPtr<u8>) {
    let name = m.str("test_memfd");
    let fd = syscall(MEMFD_CREATE, &[name, MFD_ALLOW_SEALING]);
    assert!(fd >= 0);
    assert!(syscall(FTRUNCATE, &[fd as usize, PAGE]) >= 0);
    let len = put_text(memfd_path, format_args!("/proc/self/fd/{fd}"));
    assert!(len > 0 && len < PATH_SIZE);
    memfd_path.at(len).store(0);
}

/// `open(memfd_path, flags)`, which must succeed.
fn open(memfd_path: UPtr<u8>, flags: usize) -> usize {
    let fd = syscall(OPENAT, &[AT_FDCWD, memfd_path.0, flags]);
    assert!(fd >= 0);
    fd as usize
}

fn add_seals(fd: usize) -> isize {
    syscall(FCNTL, &[fd, F_ADD_SEALS, F_SEAL_SEAL as usize])
}

fn get_seals(fd: usize) -> isize {
    syscall(FCNTL, &[fd, F_GET_SEALS])
}

fn map(fd: usize) -> isize {
    syscall(MMAP, &[0, PAGE, PROT_READ, MAP_PRIVATE, fd, 0])
}

fn path(m: &mut User, memfd_path: UPtr<u8>) {
    let fd = open(memfd_path, O_PATH | O_RDWR);
    let buf = m.room::<u8>(BUF_SIZE);

    let flags = syscall(FCNTL, &[fd, F_GETFL]);
    assert!(flags >= 0);
    assert_eq!(flags & O_ACCMODE, O_RDONLY as isize);

    assert_eq!(add_seals(fd), -EBADF);
    assert_eq!(get_seals(fd), -EBADF);
    assert_eq!(syscall(READ, &[fd, buf.0, BUF_SIZE]), -EBADF);
    assert_eq!(syscall(WRITE, &[fd, buf.0, BUF_SIZE]), -EBADF);
    assert_eq!(syscall(FTRUNCATE, &[fd, 0]), -EBADF);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_SET]), -EBADF);
    assert_eq!(syscall(FALLOCATE, &[fd, 0, 0, 100]), -EBADF);
    assert_eq!(syscall(IOCTL, &[fd, TCGETS, 0]), -EBADF);
    assert_eq!(map(fd), -EBADF);

    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

fn readonly(m: &mut User, memfd_path: UPtr<u8>) {
    let fd = open(memfd_path, O_RDONLY);
    let buf = m.room::<u8>(BUF_SIZE);

    assert_eq!(add_seals(fd), -EPERM);
    assert_eq!(get_seals(fd), 0);
    assert!(syscall(READ, &[fd, buf.0, BUF_SIZE]) >= 0);
    assert_eq!(syscall(WRITE, &[fd, buf.0, BUF_SIZE]), -EBADF);
    assert_eq!(syscall(FTRUNCATE, &[fd, 0]), -EINVAL);
    assert!(syscall(LSEEK, &[fd, 0, SEEK_SET]) >= 0);
    assert_eq!(syscall(FALLOCATE, &[fd, 0, 0, 100]), -EBADF);
    assert_eq!(syscall(IOCTL, &[fd, TCGETS, 0]), -ENOTTY);
    assert!(map(fd) > 0);

    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

fn writeonly(m: &mut User, memfd_path: UPtr<u8>) {
    let fd = open(memfd_path, O_WRONLY);
    let buf = m.room::<u8>(BUF_SIZE);

    assert!(add_seals(fd) >= 0);
    assert_eq!(get_seals(fd), F_SEAL_SEAL);
    assert_eq!(syscall(READ, &[fd, buf.0, BUF_SIZE]), -EBADF);
    assert!(syscall(WRITE, &[fd, buf.0, BUF_SIZE]) >= 0);
    assert_eq!(syscall(FTRUNCATE, &[fd, 0]), 0);
    assert!(syscall(LSEEK, &[fd, 0, SEEK_SET]) >= 0);
    assert_eq!(syscall(FALLOCATE, &[fd, 0, 0, 100]), 0);
    assert_eq!(syscall(IOCTL, &[fd, TCGETS, 0]), -ENOTTY);
    assert_eq!(map(fd), -EACCES);

    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let memfd_path = m.room::<u8>(PATH_SIZE);
    create(&mut m, memfd_path);
    path(&mut m, memfd_path);
    readonly(&mut m, memfd_path);
    writeonly(&mut m, memfd_path);
    exit_group(0)
}
