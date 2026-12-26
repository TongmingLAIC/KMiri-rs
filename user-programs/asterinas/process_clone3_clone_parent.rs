//! Asterinas, `process/clone3/clone_parent.c`: a child made with
//! `CLONE_PARENT` is a child of the cloner's parent: it has the process group
//! and the session of the cloner and the files of the moment of the clone, the
//! cloner's parent collects it with `wait4`, and the cloner itself has no child
//! to wait for. The second test makes threads with `clone`, which takes an exit
//! signal that `clone3` refuses.
//! From `process/clone3/clone_parent.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

const CLONE: usize = 56;
const CLONE3: usize = 435;
const GETPID: usize = 39;
const GETPPID: usize = 110;
const GETPGRP: usize = 111;
const GETSID: usize = 124;
const SETSID: usize = 112;
const WAIT4: usize = 61;
const PIPE2: usize = 293;
const CLOSE: usize = 3;
const READ: usize = 0;
const WRITE: usize = 1;
const PRCTL: usize = 157;

const CLONE_VM: usize = 0x0000_0100;
const CLONE_SIGHAND: usize = 0x0000_0800;
const CLONE_PARENT: usize = 0x0000_8000;
const CLONE_THREAD: usize = 0x0001_0000;
/// `CLONE_PARENT | CLONE_THREAD | CLONE_VM | CLONE_SIGHAND`: a thread whose
/// parent is the parent of the process.
const THREAD_OF_PARENT: usize = CLONE_PARENT | CLONE_THREAD | CLONE_VM | CLONE_SIGHAND;
const SIGCHLD: usize = 17;

const EINVAL: isize = 22;
const ECHILD: isize = 10;

const PR_SET_CHILD_SUBREAPER: usize = 36;
const PR_GET_CHILD_SUBREAPER: usize = 37;

/// The offsets of the fields of `struct clone_args` that the test sets, and
/// the size of the structure, which `clone3` gets.
const ARGS_FLAGS: usize = 0;
const ARGS_EXIT_SIGNAL: usize = 32;
const CLONE_ARGS_SIZE: usize = 88;

/// `STACK_SIZE`: the stack of each thread of the second test.
const STACK_SIZE: usize = 1024 * 1024;

/// The globals of the C program, at addresses that its thread finds: the
/// `pipefds` that the thread reads.
const GLOBALS: usize = 0x1000_0000;
const PIPEFDS: UPtr<[i32; 2]> = UPtr::new(GLOBALS);

/// `sys_clone3`: the system call with the `clone_args` at `args`; in the child
/// that it makes `child` runs. Where the test expects the call to fail, no
/// child runs.
fn sys_clone3<F: FnOnce() + Copy + 'static>(args: UPtr<[usize; 11]>, child: F) -> isize {
    clone(CLONE3, [args.0, CLONE_ARGS_SIZE, 0, 0, 0, 0], None, child)
}

/// `FN_TEST(clone_process)`: the child of a `fork` clones with `CLONE_PARENT`
/// three times, and each child that it gets is a child of the grandparent: the
/// first has the process group and the session of the cloner, the second the
/// files of the moment of the clone, the third is not a subreaper. The
/// grandparent collects its four children with `wait4`, and the cloner, which
/// has none, gets `ECHILD`.
fn clone_process(m: &mut User) {
    let pid = syscall(GETPID, &[]);
    assert_eq!(syscall(WAIT4, &[usize::MAX, 0, 0, 0]), -ECHILD);

    // What the child uses; it gets a copy of it.
    let args = m.value([0usize; 11]);
    let pipefds = m.value([0i32; 2]);
    let byte = m.value(b'a');
    let buf = m.value(0u8);
    let subreaper = m.value(0i32);

    let child_pid = fork_tid(m.room(1), move || {
        assert_eq!(syscall(GETPPID, &[]), pid);

        // `struct clone_args args = { .flags = CLONE_PARENT,
        //                               .exit_signal = SIGCHLD }`
        args.field::<usize>(ARGS_FLAGS).store(CLONE_PARENT);
        args.field::<usize>(ARGS_EXIT_SIGNAL).store(SIGCHLD);
        // CLONE_PARENT cannot be used if exit_signal is not 0.
        assert_eq!(sys_clone3(args, || exit_group(0)), -EINVAL);

        args.field::<usize>(ARGS_EXIT_SIGNAL).store(0);

        // Check process group and session.
        let sid = syscall(SETSID, &[]);
        assert!(sid >= 0);
        let pgid = syscall(GETPGRP, &[]);
        assert!(pgid >= 0);
        let grandchild_pid = sys_clone3(args, move || {
            assert_eq!(syscall(GETPPID, &[]), pid);
            assert_eq!(syscall(GETPGRP, &[]), pgid);
            assert_eq!(syscall(GETSID, &[0]), sid);
            exit_group(0);
        });
        assert!(grandchild_pid >= 0);

        // Check files.
        assert!(syscall(PIPE2, &[pipefds.0, 0]) >= 0);
        let [read_end, write_end] = pipefds.load();
        let grandchild_pid = sys_clone3(args, move || {
            assert!(syscall(CLOSE, &[read_end as usize]) >= 0);
            byte.store(b'a');
            assert_eq!(syscall(WRITE, &[write_end as usize, byte.0, 1]), 1);
            exit_group(0);
        });
        assert!(grandchild_pid >= 0);

        assert!(syscall(CLOSE, &[write_end as usize]) >= 0);
        assert_eq!(syscall(READ, &[read_end as usize, buf.0, 1]), 1);
        assert_eq!(buf.load(), b'a');

        // Check child subreaper.
        assert!(syscall(PRCTL, &[PR_SET_CHILD_SUBREAPER, 1]) >= 0);
        assert!(syscall(PRCTL, &[PR_GET_CHILD_SUBREAPER, subreaper.0]) >= 0);
        assert_eq!(subreaper.load(), 1);

        let grandchild_pid = sys_clone3(args, move || {
            assert!(syscall(PRCTL, &[PR_GET_CHILD_SUBREAPER, subreaper.0]) >= 0);
            assert_eq!(subreaper.load(), 0);
            exit_group(0);
        });
        assert!(grandchild_pid >= 0);

        assert_eq!(syscall(WAIT4, &[usize::MAX, 0, 0, 0]), -ECHILD);
        exit_group(0)
    });
    assert!(child_pid >= 0);

    // The parent collects its child and the three children of that child.
    let status = m.value(0i32);
    for _ in 0..4 {
        assert!(syscall(WAIT4, &[usize::MAX, status.0, 0, 0]) >= 0);
        assert_eq!(status.load() & 0x7f, 0);
        assert_eq!((status.load() & 0xff00) >> 8, 0);
    }
    assert_eq!(syscall(WAIT4, &[usize::MAX, 0, 0, 0]), -ECHILD);
}

/// `child_function`: the thread writes one 'a' into the pipe and ends.
fn child_function(byte: UPtr<u8>) {
    byte.store(b'a');
    let [_, write_end] = PIPEFDS.load();
    assert!(syscall(WRITE, &[write_end as usize, byte.0, 1]) >= 0);
    exit(0)
}

/// `FN_TEST(clone_thread)`: two threads made with `clone` and `CLONE_PARENT`,
/// the second with `SIGCHLD` as its exit signal, write into the pipe that the
/// process reads; `clone3` refuses a thread that has an exit signal, with
/// `CLONE_PARENT` and without it.
fn clone_thread(m: &mut User) {
    // `char child_stack[2][STACK_SIZE]`
    let first = m.room::<u8>(STACK_SIZE).0;
    let second = m.room::<u8>(STACK_SIZE).0;

    let buf = m.value(0u8);
    assert!(syscall(PIPE2, &[PIPEFDS.0, 0]) >= 0);
    let [read_end, _] = PIPEFDS.load();

    // Clone.
    let byte = m.value(b'a');
    let tid = clone(
        CLONE,
        [THREAD_OF_PARENT, first + STACK_SIZE, 0, 0, 0, 0],
        Some((first, first + STACK_SIZE)),
        move || child_function(byte),
    );
    assert!(tid >= 0);
    assert!(syscall(READ, &[read_end as usize, buf.0, 1]) >= 0);
    assert_eq!(buf.load(), b'a');

    // Clone, with SIGCHLD.
    let byte = m.value(b'a');
    let tid = clone(
        CLONE,
        [THREAD_OF_PARENT | SIGCHLD, second + STACK_SIZE, 0, 0, 0, 0],
        Some((second, second + STACK_SIZE)),
        move || child_function(byte),
    );
    assert!(tid >= 0);
    assert!(syscall(READ, &[read_end as usize, buf.0, 1]) >= 0);
    assert_eq!(buf.load(), b'a');

    // Clone3.
    let args = m.value([0usize; 11]);
    args.field::<usize>(ARGS_FLAGS).store(THREAD_OF_PARENT);
    args.field::<usize>(ARGS_EXIT_SIGNAL).store(SIGCHLD);
    assert_eq!(sys_clone3(args, || exit_group(0)), -EINVAL);

    // Clone3, without CLONE_PARENT.
    args.field::<usize>(ARGS_FLAGS)
        .store(CLONE_THREAD | CLONE_VM | CLONE_SIGHAND);
    assert_eq!(sys_clone3(args, || exit_group(0)), -EINVAL);
}

pub fn main() {
    User::fixed(GLOBALS, 0x1000);
    let mut m = User::new(2 * STACK_SIZE + 0x8000);
    clone_process(&mut m);
    clone_thread(&mut m);
    exit_group(0)
}
