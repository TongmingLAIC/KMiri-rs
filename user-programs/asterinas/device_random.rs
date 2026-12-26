//! Asterinas, `device/random.c`: `/dev/random` and `/dev/urandom` are character
//! devices 1:8 and 1:9 of mode 0666; and a `read` of `/dev/random` into a
//! buffer that ends in an unmapped page returns the bytes up to that page, or
//! `EFAULT` if it starts there.
//! From `device/random.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MUNMAP: usize = 11;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;

// The flags of the calls.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;
const S_IFMT: u32 = 0o170_000;
const S_IFCHR: u32 = 0o020_000;

const EFAULT: isize = 14;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at 24 and
/// `st_rdev` at 40.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;
const ST_RDEV: usize = 40;

const PAGE_SIZE: usize = 4096;

/// The devices: the path, the major and the minor number.
const RANDOM_DEVICES: [(&str, u64, u64); 2] = [("/dev/random", 1, 8), ("/dev/urandom", 1, 9)];

/// `rdev_and_mode`.
fn rdev_and_mode(m: &mut User) {
    for (path, major, minor) in RANDOM_DEVICES {
        let stat = m.room::<u8>(STAT_SIZE);
        let path = m.str(path);
        assert!(syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, stat.0, 0]) >= 0);
        let mode = stat.field::<u32>(ST_MODE).load();
        assert_eq!(mode & S_IFMT, S_IFCHR);
        // `makedev` of numbers this small.
        assert_eq!(stat.field::<u64>(ST_RDEV).load(), major << 8 | minor);
        assert_eq!(mode & 0o777, 0o666);
    }
}

/// `short_rw`: reads at the end of a mapping.
fn short_rw(m: &mut User) {
    let path = m.str("/dev/random");
    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]));

    // Three pages, of which the last is unmapped again.
    let buf = ok(syscall(
        MMAP,
        &[
            0,
            PAGE_SIZE * 3,
            PROT_READ | PROT_WRITE,
            MAP_ANONYMOUS | MAP_PRIVATE,
            usize::MAX,
            0,
        ],
    ));
    let end = buf + PAGE_SIZE * 2;
    assert!(syscall(MUNMAP, &[end, PAGE_SIZE]) >= 0);

    // `read(fd, buf + PAGE_SIZE * 2 - before, count)`.
    let read = |before: usize, count: usize| syscall(READ, &[fd, end - before, count]);

    // Invalid address.
    assert_eq!(read(0, PAGE_SIZE), -EFAULT);
    assert_eq!(read(0, 0), 0);

    // Valid address, insufficient space.
    assert_eq!(read(1, PAGE_SIZE), 1);
    assert_eq!(read(PAGE_SIZE - 1, PAGE_SIZE + 2), (PAGE_SIZE - 1) as isize);
    assert_eq!(read(PAGE_SIZE, PAGE_SIZE + 2), PAGE_SIZE as isize);
    assert_eq!(read(PAGE_SIZE + 1, PAGE_SIZE + 2), (PAGE_SIZE + 1) as isize);

    // Valid address, sufficient space.
    assert_eq!(read(1, 1), 1);
    assert_eq!(read(PAGE_SIZE - 1, PAGE_SIZE - 2), (PAGE_SIZE - 2) as isize);
    assert_eq!(read(PAGE_SIZE, PAGE_SIZE - 1), (PAGE_SIZE - 1) as isize);
    assert_eq!(read(PAGE_SIZE + 1, PAGE_SIZE), PAGE_SIZE as isize);

    assert!(syscall(MUNMAP, &[buf, PAGE_SIZE * 2]) >= 0);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    rdev_and_mode(&mut m);
    short_rw(&mut m);
    exit_group(0)
}
