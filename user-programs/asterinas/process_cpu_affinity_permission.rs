//! Asterinas, `process/cpu_affinity/permission.c`: `sched_setaffinity` checks
//! the permissions of its caller. The root parent may set the affinity of its
//! child. The child, which has dropped to uid and gid 5000, may set its own
//! affinity, with pid 0 and with its own pid, but gets `EPERM` when it tries to
//! set the affinity of its parent, which is still root. They synchronize
//! through two pipes: the child reports that it is ready after its own calls,
//! and the parent releases it after setting the child's affinity.
//! From `process/cpu_affinity/permission.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const GETPID: usize = 39;
const WAIT4: usize = 61;
const GETPPID: usize = 110;
const SETRESUID: usize = 117;
const SETRESGID: usize = 119;
const SCHED_SETAFFINITY: usize = 203;
const SCHED_GETAFFINITY: usize = 204;
const PIPE2: usize = 293;

// The `errno`s.
const EPERM: isize = 1;

// The uid and the gid that the child takes.
const TEST_UID: usize = 5000;

// `sizeof(cpu_set_t)`.
const SIZEOF_CPU_SET_T: usize = 128;

/// `WIFEXITED(status)`.
fn wifexited(status: i32) -> bool {
    status & 0x7f == 0
}

/// `WEXITSTATUS(status)`.
fn wexitstatus(status: i32) -> i32 {
    (status >> 8) & 0xff
}

/// The child: close the ends of the pipes that it does not use, drop to uid and
/// gid `TEST_UID`, set its own affinity with pid 0 and with its own pid, get
/// `EPERM` for its parent, tell the parent that it is ready, and wait for its
/// release.
fn child(mask: UPtr<u8>, ready: UPtr<i32>, proceed: UPtr<i32>, byte: UPtr<u8>) -> usize {
    assert_eq!(syscall(CLOSE, &[ready.at(0).load() as usize]), 0);
    assert_eq!(syscall(CLOSE, &[proceed.at(1).load() as usize]), 0);

    assert_eq!(syscall(SETRESGID, &[TEST_UID, TEST_UID, TEST_UID]), 0);
    assert_eq!(syscall(SETRESUID, &[TEST_UID, TEST_UID, TEST_UID]), 0);

    assert_eq!(
        syscall(SCHED_SETAFFINITY, &[0, SIZEOF_CPU_SET_T, mask.0]),
        0
    );
    let me = syscall(GETPID, &[]);
    assert_eq!(
        syscall(SCHED_SETAFFINITY, &[me as usize, SIZEOF_CPU_SET_T, mask.0]),
        0
    );

    let parent = syscall(GETPPID, &[]);
    assert_eq!(
        syscall(
            SCHED_SETAFFINITY,
            &[parent as usize, SIZEOF_CPU_SET_T, mask.0]
        ),
        -EPERM
    );

    assert_eq!(syscall(WRITE, &[ready.at(1).load() as usize, byte.0, 1]), 1);
    assert_eq!(
        syscall(READ, &[proceed.at(0).load() as usize, byte.0, 1]),
        1
    );

    assert_eq!(syscall(CLOSE, &[ready.at(1).load() as usize]), 0);
    assert_eq!(syscall(CLOSE, &[proceed.at(0).load() as usize]), 0);
    0
}

/// `test_sched_setaffinity_permissions`: the parent, still root, may set the
/// affinity of its child, and the child may set its own, but not its parent's.
fn sched_setaffinity_permissions(m: &mut User) {
    let mask = m.room::<u8>(SIZEOF_CPU_SET_T);
    assert!(syscall(SCHED_GETAFFINITY, &[0, SIZEOF_CPU_SET_T, mask.0]) >= 0);

    let ready = m.room::<i32>(2);
    let proceed = m.room::<i32>(2);
    assert_eq!(syscall(PIPE2, &[ready.0, 0]), 0);
    assert_eq!(syscall(PIPE2, &[proceed.0, 0]), 0);

    let byte = m.value(0u8);
    let pid = fork_tid(m.room(1), move || child(mask, ready, proceed, byte));
    assert!(pid >= 0);

    assert_eq!(syscall(CLOSE, &[ready.at(1).load() as usize]), 0);
    assert_eq!(syscall(CLOSE, &[proceed.at(0).load() as usize]), 0);

    assert_eq!(syscall(READ, &[ready.at(0).load() as usize, byte.0, 1]), 1);

    assert_eq!(
        syscall(SCHED_SETAFFINITY, &[pid as usize, SIZEOF_CPU_SET_T, mask.0]),
        0
    );

    assert_eq!(
        syscall(WRITE, &[proceed.at(1).load() as usize, byte.0, 1]),
        1
    );

    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[pid as usize, status.0, 0, 0]), pid);
    let status = status.load();
    assert!(wifexited(status));
    assert_eq!(wexitstatus(status), 0);

    assert_eq!(syscall(CLOSE, &[ready.at(0).load() as usize]), 0);
    assert_eq!(syscall(CLOSE, &[proceed.at(1).load() as usize]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    sched_setaffinity_permissions(&mut m);
    exit_group(0)
}
