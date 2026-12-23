//! A file that the program creates, writes and reads back, a descriptor that is
//! none, and a while in user mode, where the timer's interrupts arrive.
#![forbid(unsafe_code)]

use kmiri_user::*;

const READ: usize = 0;
const WRITE: usize = 1;
const OPEN: usize = 2;
const LSEEK: usize = 8;

const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const EBADF: isize = 9;

pub fn main() {
    let mut m = User::new(0x1000);
    let text = m.bytes(b"hello\n");
    let fd = ok(syscall(
        OPEN,
        &[m.str("/hello.txt"), O_RDWR | O_CREAT, 0o644],
    ));
    assert_eq!(syscall(WRITE, &[fd, text.0, 6]), 6);
    assert_eq!(syscall(WRITE, &[fd + 1, text.0, 6]), -EBADF);
    spin(200);
    assert_eq!(syscall(LSEEK, &[fd, 0, 0]), 0);
    let got = m.room::<u8>(6);
    assert_eq!(syscall(READ, &[fd, got.0, 6]), 6);
    assert!(got.holds(b"hello\n"));
    exit_group(0)
}
