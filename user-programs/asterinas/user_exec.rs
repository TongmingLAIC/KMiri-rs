//! A child that execs the program `/worker` (exec_worker.rs), which prints a
//! line and exits with 7.
#![forbid(unsafe_code)]

use kmiri_user::*;

const EXECVE: usize = 59;
const WAIT4: usize = 61;

pub fn main() {
    let mut m = User::new(0x1000);
    let path = m.str("/worker");
    // `argv` and, at its end, the empty `envp`.
    let argv = m.value([path, 0, 0]);
    let child = fork(move || {
        syscall(EXECVE, &[path, argv.0, argv.0 + 8]);
        unreachable!("the execve returned")
    });
    assert!(child > 0);
    let status = m.value(-1i32);
    assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
    assert_eq!(status.load(), 7 << 8);
    exit_group(0)
}
