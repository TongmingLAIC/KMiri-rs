//! Asterinas, `ipc/pipe/short_rw.c`: that a pipe stops at the end of a mapping.
//! A read and a write of two bytes at the last byte of a page fail with
//! `EFAULT`; one byte there is read and written.
//! From `short_rw.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const PIPE2: usize = 293;

/// The error that the test expects.
const EFAULT: isize = 14;

/// `PAGE_SIZE`, and the page that the setup maps at `0x20000000`.
const PAGE_SIZE: usize = 4096;
const PAGE: usize = 0x2000_0000;

/// `setup_short_read_and_write`: the page, a pipe, and `"ab"` written to it.
fn setup_short_read_and_write(m: &mut User) -> (usize, usize) {
    User::fixed(PAGE, PAGE_SIZE);

    let fildes = m.room::<i32>(2);
    assert_eq!(syscall(PIPE2, &[fildes.0, 0]), 0);
    let rfd = fildes.at(0).load() as usize;
    let wfd = fildes.at(1).load() as usize;

    assert_eq!(syscall(WRITE, &[wfd, m.bytes(b"ab").0, 2]), 2);
    (rfd, wfd)
}

/// `test_short_read_and_write`: two bytes at the end of the page fail, one
/// succeeds, and the byte that the read gets is the byte that the write sends.
fn test_short_read_and_write(rfd: usize, wfd: usize) {
    // `buf = page + PAGE_SIZE - 1`: the last byte of the page, from where two
    // bytes reach into the page after it, which is not mapped.
    let buf = UPtr::<u8>::new(PAGE + PAGE_SIZE - 1);
    buf.store(b'x');

    assert_eq!(syscall(READ, &[rfd, buf.0, 2]), -EFAULT);

    assert_eq!(syscall(READ, &[rfd, buf.0, 1]), 1);
    assert_eq!(buf.load(), b'a');

    assert_eq!(syscall(WRITE, &[wfd, buf.0, 2]), -EFAULT);

    assert_eq!(syscall(WRITE, &[wfd, buf.0, 1]), 1);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let (rfd, wfd) = setup_short_read_and_write(&mut m);
    test_short_read_and_write(rfd, wfd);
    exit_group(0)
}
