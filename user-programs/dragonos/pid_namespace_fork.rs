//! What `pid_namespace_fork.cc` tests: a PID namespace for children whose first
//! process has died takes no new process. After `unshare(CLONE_NEWPID)` the
//! first child is the namespace's init; once it has exited, `fork` fails with
//! `ENOMEM` and the creation of a thread with `EINVAL`, without a panic of the
//! kernel.
//! From `pid_namespace_fork.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const MMAP: usize = 9;
const WAIT4: usize = 61;
const UNSHARE: usize = 272;
const CLONE3: usize = 435;

// Errors.
const ENOMEM: isize = 12;
const EINVAL: isize = 22;

// Their flags.
const CLONE_NEWPID: usize = 0x2000_0000;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;
/// `CLONE_VM | CLONE_FS | CLONE_FILES | CLONE_SIGHAND | CLONE_THREAD |
/// CLONE_SYSVSEM | CLONE_SETTLS | CLONE_PARENT_SETTID | CLONE_CHILD_CLEARTID`
const THREAD_FLAGS: usize = 0x3d_0f00;

// `struct clone_args`: eleven words.
const CLONE_ARGS_SIZE: usize = 88;

const THREAD_STACK: usize = 0x8000;

/// `fork_worker`: what the thread would run, if the kernel made it.
fn fork_worker(tid: UPtr<u32>) {
    let pid = fork_tid(tid, || 0);
    if pid > 0 {
        syscall(WAIT4, &[pid as usize, 0, 0, 0]);
    }
}

/// `pthread_create(&thread, nullptr, fork_worker, nullptr)` where it can fail:
/// the thread's stack and the `clone3`, and what that returns. The memory of the
/// thread lies at the end of its stack's mapping, as in the C library.
fn create_thread(m: &mut User) -> isize {
    let tid = m.room::<u32>(1);
    let stack = ok(syscall(
        MMAP,
        &[
            0,
            THREAD_STACK,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    let size = THREAD_STACK - 0x100;
    let word = stack + size;
    let args = m.room::<[usize; 11]>(1);
    // The flags, the pidfd, child_tid, parent_tid, the signal at the exit, the
    // stack and its size, the TLS pointer; set_tid and cgroup are not used.
    args.store([THREAD_FLAGS, 0, word, word, 0, stack, size, word, 0, 0, 0]);
    clone(
        CLONE3,
        [args.0, CLONE_ARGS_SIZE, 0, 0, 0, 0],
        Some((stack, stack + size)),
        move || {
            fork_worker(tid);
            exit(0)
        },
    )
}

/// `PidNamespaceFork.DeadPidNamespaceForChildrenDoesNotPanic`.
fn dead_pid_namespace_for_children_does_not_panic(m: &mut User) {
    // The C test skips where this fails.
    if syscall(UNSHARE, &[CLONE_NEWPID]) != 0 {
        skip("there is no new PID namespace");
        return;
    }

    let first = fork_tid(m.room(1), || 0);
    assert!(first >= 0);
    assert_eq!(syscall(WAIT4, &[first as usize, 0, 0, 0]), first);

    let second = fork_tid(m.room(1), || 0);
    assert_eq!(
        second, -ENOMEM,
        "fork in a dead child PID namespace: {second}"
    );

    // `pthread_create` returns the error that `clone3` had.
    let rc = create_thread(m);
    assert_ne!(rc, 0);
    assert_eq!(rc, -EINVAL, "clone3 in a dead child PID namespace: {rc}");
}

pub fn main() {
    let mut m = User::new(0x8000);
    dead_pid_namespace_for_children_does_not_panic(&mut m);
    exit_group(0)
}
