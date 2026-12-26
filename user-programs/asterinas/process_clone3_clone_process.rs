//! Asterinas, `process/clone3/clone_process.c`: a `clone3` with
//! `CLONE_PARENT_SETTID`: the child prints its pid and exits, and the kernel
//! stores the child's pid at the `parent_tid` of the parent, which prints it,
//! collects the child with `waitpid`, and checks that the stored pid is the
//! child's.
//! From `process/clone3/clone_process.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

const CLONE3: usize = 435;
const GETPID: usize = 39;
const WAIT4: usize = 61;
const CLOSE: usize = 3;

const CLONE_PARENT_SETTID: usize = 0x0010_0000;
const SIGCHLD: usize = 17;

/// The offsets of the fields of `struct clone_args` that the test sets, and
/// the size of the structure, which `clone3` gets.
const ARGS_FLAGS: usize = 0;
const ARGS_PARENT_TID: usize = 24;
const ARGS_EXIT_SIGNAL: usize = 32;
const CLONE_ARGS_SIZE: usize = 88;

/// `sys_clone3`: the system call with the `clone_args` at `args`; the child
/// runs `child`.
fn sys_clone3<F: FnOnce() + Copy + 'static>(args: UPtr<[usize; 11]>, child: F) -> isize {
    clone(CLONE3, [args.0, CLONE_ARGS_SIZE, 0, 0, 0, 0], None, child)
}

pub fn main() {
    let mut m = User::new(0x8000);
    let out = m.room::<u8>(64);

    let pidfd: isize = -1;
    // `struct clone_args args = { 0 }`, with the three fields that the test
    // sets; `parent_tid` is where the kernel stores the child's pid.
    let parent_tid = m.value(-1i32);
    let args = m.value([0usize; 11]);
    args.field::<usize>(ARGS_PARENT_TID).store(parent_tid.0);
    args.field::<usize>(ARGS_FLAGS).store(CLONE_PARENT_SETTID);
    args.field::<usize>(ARGS_EXIT_SIGNAL).store(SIGCHLD);

    let pid = sys_clone3(args, move || {
        print(
            out,
            format_args!("Child process with pid {}\n", syscall(GETPID, &[])),
        );
        exit_group(0);
    });
    assert!(pid >= 0, "Failed to create new process: errno={}", -pid);

    print(out, format_args!("Parent process: child's pid {}\n", pid));
    print(
        out,
        format_args!(
            "Parent process: child's pid {} in parent_tid\n",
            parent_tid.load()
        ),
    );

    // `waitpid(pid, NULL, 0)`
    syscall(WAIT4, &[pid as usize, 0, 0, 0]);

    assert_eq!(pid, parent_tid.load() as isize);

    // `close(pidfd)`, with the `pidfd` that was never set.
    syscall(CLOSE, &[pidfd as usize]);

    exit_group(0)
}
