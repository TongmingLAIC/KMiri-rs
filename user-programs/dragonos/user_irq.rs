//! The first process computes, with a child that it has not yet waited for:
//! interrupts of the timer arrive from user mode, and may switch to the child.
#![forbid(unsafe_code)]

use kmiri_user::*;

pub fn main() {
    let mut m = User::new(0x1000);
    let status = m.value(-1i32);
    let child = fork(|| 0);
    assert!(child > 0);
    spin(200);
    assert_eq!(syscall(61, &[child as usize, status.0, 0, 0]), child);
    assert_eq!(status.load(), 0);
    power_off()
}
