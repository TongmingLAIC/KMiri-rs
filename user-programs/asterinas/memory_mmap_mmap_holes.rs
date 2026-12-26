//! Asterinas, `memory/mmap/mmap_holes.c`: `mprotect`, `madvise` and `msync`
//! on a range that has a hole in it fail with `ENOMEM`. `mprotect` still takes
//! effect for the pages before the hole, and `madvise` for the pages before and
//! after it. From `mmap_holes.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const MSYNC: usize = 26;
const MADVISE: usize = 28;

// Errors.
const ENOMEM: isize = 12;

// `mmap` and `madvise`.
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;
const MADV_DONTNEED: usize = 4;

const PAGE_SIZE: usize = 4096;

/// `setup_init`: four pages, of which the third is unmapped again.
fn setup_init() -> UPtr<u8> {
    let start_addr = ok(syscall(
        MMAP,
        &[
            0,
            PAGE_SIZE * 4,
            PROT_READ,
            MAP_PRIVATE | MAP_ANONYMOUS,
            0,
            0,
        ],
    ));
    assert_eq!(syscall(MUNMAP, &[start_addr + PAGE_SIZE * 2, PAGE_SIZE]), 0);
    UPtr::new(start_addr)
}

/// `test_mprotect`: `mprotect` takes effect only for pages before the hole.
fn test_mprotect(start_addr: UPtr<u8>) {
    let start = start_addr.0;
    let prot = PROT_READ | PROT_WRITE;
    assert_eq!(
        syscall(MPROTECT, &[start + PAGE_SIZE, PAGE_SIZE * 3, prot]),
        -ENOMEM
    );
    start_addr.at(PAGE_SIZE).store(12);
    assert_eq!(start_addr.at(PAGE_SIZE).load(), 12);

    assert_eq!(
        syscall(MPROTECT, &[start + PAGE_SIZE * 2, PAGE_SIZE * 2, prot]),
        -ENOMEM
    );
    assert_eq!(
        syscall(MPROTECT, &[start + PAGE_SIZE * 3, PAGE_SIZE, prot]),
        0
    );
    start_addr.at(PAGE_SIZE * 3).store(45);
    assert_eq!(start_addr.at(PAGE_SIZE * 3).load(), 45);
}

/// `test_madvise`: `madvise` takes effect for pages before and after the hole.
fn test_madvise(start_addr: UPtr<u8>) {
    assert_eq!(
        syscall(
            MADVISE,
            &[start_addr.0 + PAGE_SIZE, PAGE_SIZE * 3, MADV_DONTNEED]
        ),
        -ENOMEM
    );

    assert_eq!(start_addr.at(PAGE_SIZE).load(), 0);
    assert_eq!(start_addr.at(PAGE_SIZE * 3).load(), 0);
}

/// `test_msync`: `msync` fails over the hole, and succeeds after it.
fn test_msync(start_addr: UPtr<u8>) {
    let start = start_addr.0;
    assert_eq!(
        syscall(MSYNC, &[start + PAGE_SIZE, PAGE_SIZE * 3, 0]),
        -ENOMEM
    );
    assert_eq!(
        syscall(MSYNC, &[start + PAGE_SIZE * 2, PAGE_SIZE * 2, 0]),
        -ENOMEM
    );
    assert_eq!(syscall(MSYNC, &[start + PAGE_SIZE * 3, PAGE_SIZE, 0]), 0);
}

/// `setup_cleanup`: unmaps what is left of the four pages.
fn setup_cleanup(start_addr: UPtr<u8>) {
    assert_eq!(syscall(MUNMAP, &[start_addr.0, PAGE_SIZE * 4]), 0);
}

pub fn main() {
    let start_addr = setup_init();
    test_mprotect(start_addr);
    test_madvise(start_addr);
    test_msync(start_addr);
    setup_cleanup(start_addr);
    exit_group(0)
}
