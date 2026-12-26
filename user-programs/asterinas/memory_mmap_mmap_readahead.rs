//! Asterinas, `memory/mmap/mmap_readahead.c`: what a shared file mapping does
//! when every page of it is read in turn. The file is as long as the mapping
//! and empty, so the byte at the start of each page reads as zero. From
//! `mmap_readahead.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const OPENAT: usize = 257;
const UNLINK: usize = 87;
const MMAP: usize = 9;
const FTRUNCATE: usize = 77;

// `open` and `mmap`.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 0o2;
const O_CREAT: usize = 0o100;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_SHARED: usize = 1;

const PAGE_SIZE: usize = 4096;
const NR_PAGES: usize = 16;

/// `FILE_NAME` of the test.
const FILE_NAME: &str = "/tmp/mmap_readahead.txt";

/// `setup_mmap_readahead`: the file that the mapping is of, as long as the
/// mapping, and the mapping itself.
fn setup_mmap_readahead(m: &mut User) -> UPtr<u8> {
    let file_name = m.str(FILE_NAME);
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, file_name, O_RDWR | O_CREAT, 0o666],
    ));
    assert_eq!(syscall(UNLINK, &[file_name]), 0);
    assert_eq!(syscall(FTRUNCATE, &[fd, PAGE_SIZE * NR_PAGES]), 0);

    UPtr::new(ok(syscall(
        MMAP,
        &[
            0,
            PAGE_SIZE * NR_PAGES,
            PROT_READ | PROT_WRITE,
            MAP_SHARED,
            fd,
            0,
        ],
    )))
}

/// `test_mmap_readahead`: the byte at the start of every page reads as zero.
fn test_mmap_readahead(addr: UPtr<u8>) {
    for i in 0..NR_PAGES {
        assert_eq!(addr.at(i * PAGE_SIZE).load(), 0);
    }
}

pub fn main() {
    let mut m = User::new(0x8000);
    let addr = setup_mmap_readahead(&mut m);
    test_mmap_readahead(addr);
    exit_group(0)
}
