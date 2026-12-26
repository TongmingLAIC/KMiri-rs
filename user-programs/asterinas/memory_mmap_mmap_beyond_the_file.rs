//! Asterinas, `memory/mmap/mmap_beyond_the_file.c`: a shared mapping may be
//! longer than the file that it maps. The file is two pages, the mapping four;
//! the byte at the start of the second page, which is still inside the file,
//! reads as zero. The page past the end of the file is left alone, because a
//! load there faults.
//! From `mmap_beyond_the_file.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const OPENAT: usize = 257;
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MUNMAP: usize = 11;
const FTRUNCATE: usize = 77;
const UNLINK: usize = 87;

// The flags of `open` and `mmap`.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 0o2;
const O_CREAT: usize = 0o100;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_SHARED: usize = 1;

const PAGE_SIZE: usize = 4096;

/// `filename` of the test.
const TEST_FILE: &str = "mmap_test_file";

/// `mmap_beyond_the_file`: map four pages of a file of two pages, and read the
/// byte at the start of the second page.
fn mmap_beyond_the_file(m: &mut User) {
    let filename = m.str(TEST_FILE);
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, filename, O_CREAT | O_RDWR, 0o600],
    ));
    assert_eq!(syscall(FTRUNCATE, &[fd, 2 * PAGE_SIZE]), 0);

    let addr = UPtr::<u8>::new(ok(syscall(
        MMAP,
        &[0, 4 * PAGE_SIZE, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0],
    )));
    assert_eq!(addr.at(PAGE_SIZE).load(), 0);

    assert_eq!(syscall(MUNMAP, &[addr.0, 4 * PAGE_SIZE]), 0);

    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(syscall(UNLINK, &[filename]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    mmap_beyond_the_file(&mut m);
    exit_group(0)
}
