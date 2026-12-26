//! Asterinas, `memory/mmap/mmap_and_mprotect.c`: `mprotect` cannot make a
//! shared mapping of a read-only file writable, can make a private one writable
//! with copy on write, rejects an unknown protection bit that `mmap` ignores,
//! and merges the two halves of a split mapping again. From
//! `mmap_and_mprotect.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const WRITE: usize = 1;
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const FTRUNCATE: usize = 77;
const UNLINK: usize = 87;
const OPENAT: usize = 257;

// Errors.
const EACCES: isize = 13;
const EINVAL: isize = 22;

// `open` and `mmap`.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_RDWR: usize = 0o2;
const O_CREAT: usize = 0o100;
const O_TRUNC: usize = 0o1000;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const PROT_EXEC: usize = 4;
const PROT_INVALID: usize = 0x20;
const MAP_SHARED: usize = 0x01;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;

const PAGE_SIZE: usize = 4096;
const FILENAME: &str = "testfile";

/// `open(filename, flags, mode)`, which must succeed.
fn open(filename: usize, flags: usize, mode: usize) -> usize {
    ok(syscall(OPENAT, &[AT_FDCWD as usize, filename, flags, mode]))
}

/// A new file of one page that starts with "AAAA".
fn create_file(m: &mut User, filename: usize) -> usize {
    let fd = open(filename, O_RDWR | O_CREAT | O_TRUNC, 0o600);
    assert_eq!(syscall(FTRUNCATE, &[fd, PAGE_SIZE]), 0);
    let content = m.bytes(b"AAAA\0");
    assert_eq!(syscall(WRITE, &[fd, content.0, 5]), 5);
    fd
}

fn mprotect_shared_writable_mapping_on_read_only_file(m: &mut User) {
    let filename = m.str(FILENAME);
    let fd = create_file(m, filename);

    assert_eq!(syscall(CLOSE, &[fd]), 0);
    let fd = open(filename, O_RDONLY, 0);

    let addr = ok(syscall(MMAP, &[0, PAGE_SIZE, PROT_READ, MAP_SHARED, fd, 0]));
    assert_eq!(
        syscall(MPROTECT, &[addr, PAGE_SIZE, PROT_READ | PROT_WRITE]),
        -EACCES
    );

    assert_eq!(syscall(MUNMAP, &[addr, PAGE_SIZE]), 0);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(syscall(UNLINK, &[filename]), 0);
}

fn mprotect_private_writable_mapping_copy_on_write(m: &mut User) {
    let filename = m.str(FILENAME);
    let fd = create_file(m, filename);

    let map = || {
        UPtr::<u8>::new(ok(syscall(
            MMAP,
            &[0, PAGE_SIZE, PROT_READ, MAP_PRIVATE, fd, 0],
        )))
    };
    let addr1 = map();
    let addr2 = map();
    assert!(addr1.holds(b"AAAA\0"));
    assert!(addr2.holds(b"AAAA\0"));
    assert_eq!(
        syscall(MPROTECT, &[addr1.0, PAGE_SIZE, PROT_READ | PROT_WRITE]),
        0
    );
    addr1.put(b"BBBB\0");
    assert!(addr1.holds(b"BBBB\0"));
    assert!(addr2.holds(b"AAAA\0"));

    assert_eq!(syscall(MUNMAP, &[addr1.0, PAGE_SIZE]), 0);
    assert_eq!(syscall(MUNMAP, &[addr2.0, PAGE_SIZE]), 0);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(syscall(UNLINK, &[filename]), 0);
}

fn mprotect_invalid_permission() {
    let addr = ok(syscall(
        MMAP,
        &[
            0,
            PAGE_SIZE,
            PROT_READ | PROT_WRITE | PROT_INVALID,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));

    assert_eq!(
        syscall(MPROTECT, &[addr, PAGE_SIZE, PROT_READ | PROT_EXEC]),
        0
    );
    assert_eq!(
        syscall(MPROTECT, &[addr, PAGE_SIZE, PROT_READ | PROT_INVALID]),
        -EINVAL
    );

    assert_eq!(syscall(MUNMAP, &[addr, PAGE_SIZE]), 0);
}

fn mprotect_merge_after_split_mapping() {
    let addr = ok(syscall(
        MMAP,
        &[
            0,
            2 * PAGE_SIZE,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));

    // Split the mapping into two.
    assert_eq!(syscall(MPROTECT, &[addr, PAGE_SIZE, PROT_READ]), 0);
    // After the first mapping is protected, the two mappings will merge.
    assert_eq!(
        syscall(MPROTECT, &[addr, 2 * PAGE_SIZE, PROT_READ | PROT_WRITE]),
        0
    );

    assert_eq!(syscall(MUNMAP, &[addr, 2 * PAGE_SIZE]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    mprotect_shared_writable_mapping_on_read_only_file(&mut m);
    mprotect_private_writable_mapping_copy_on_write(&mut m);
    mprotect_invalid_permission();
    mprotect_merge_after_split_mapping();
    exit_group(0)
}
