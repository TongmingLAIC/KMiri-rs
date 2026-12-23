//! The program that user_exec.rs execs.
#![forbid(unsafe_code)]

use kmiri_user::*;

pub fn main() {
    let mut m = User::new(0x1000);
    print(m.room(16), "worker: runs\n");
    assert!(syscall(39, &[]) > 1);
    exit_group(7)
}
