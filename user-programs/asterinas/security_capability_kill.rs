//! Asterinas, `security/capability/kill.c`: a process of another uid can be
//! signalled only with `CAP_KILL`. A child closes the ends of the pipes that it
//! does not use, drops to uid and gid 1000, and tells its parent through a pipe
//! that it is ready; the parent, still root, sends it signal 0 successfully,
//! then drops `CAP_KILL` from its own sets with `capset` and gets `EPERM`. It
//! releases the child through the second pipe, and reaps it with `wait4`.
//! From `security/capability/kill.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const WAIT4: usize = 61;
const KILL: usize = 62;
const SETRESUID: usize = 117;
const SETRESGID: usize = 119;
const CAPGET: usize = 125;
const CAPSET: usize = 126;
const PIPE2: usize = 293;

// The `errno`s.
const EPERM: isize = 1;

// The uid and the gid that the child takes.
const UNPRIVILEGED: usize = 1000;

// `CAP_KILL`, and the structures of `capget` and `capset`: a header of two
// `__u32`s, then two data structures of three.
const CAP_KILL: u32 = 5;
const CAP_VERSION_3: u32 = 0x2008_0522;
const CAP_DATA_SIZE: usize = 24;

/// `WIFEXITED(status)`.
fn wifexited(status: i32) -> bool {
    status & 0x7f == 0
}

/// `WEXITSTATUS(status)`.
fn wexitstatus(status: i32) -> i32 {
    (status >> 8) & 0xff
}

/// `drop_capability` of `common/capability.h`: `capget` the three sets, clear
/// the bit of `capability` in each of them, and `capset` them back.
fn drop_capability(m: &mut User, capability: u32) {
    let header = m.value([CAP_VERSION_3, 0]);
    let data = m.bytes(&[0u8; CAP_DATA_SIZE]);

    assert_eq!(syscall(CAPGET, &[header.0, data.0]), 0);

    let index = (capability / 32) as usize;
    let mask = 1u32 << (capability % 32);
    let set = data.field::<u32>(index * 12);
    for i in 0..3 {
        let word = set.at(i);
        word.store(word.load() & !mask);
    }

    assert_eq!(syscall(CAPSET, &[header.0, data.0]), 0);
}

/// The child: close the ends of the pipes that it does not use, drop to uid and
/// gid 1000, tell the parent that it is ready, and wait for its release.
fn child(
    ready_pipe: [usize; 2],
    release_pipe: [usize; 2],
    byte: UPtr<u8>,
    token: UPtr<u8>,
) -> usize {
    assert_eq!(syscall(CLOSE, &[ready_pipe[0]]), 0);
    assert_eq!(syscall(CLOSE, &[release_pipe[1]]), 0);
    assert_eq!(
        syscall(SETRESGID, &[UNPRIVILEGED, UNPRIVILEGED, UNPRIVILEGED]),
        0
    );
    assert_eq!(
        syscall(SETRESUID, &[UNPRIVILEGED, UNPRIVILEGED, UNPRIVILEGED]),
        0
    );
    assert_eq!(syscall(WRITE, &[ready_pipe[1], token.0, 1]), 1);
    assert_eq!(syscall(CLOSE, &[ready_pipe[1]]), 0);
    assert_eq!(syscall(READ, &[release_pipe[0], byte.0, 1]), 1);
    assert_eq!(syscall(CLOSE, &[release_pipe[0]]), 0);
    0
}

/// `test_kill_requires_cap_kill_for_other_uid`: the root parent can send
/// signal 0 to the child of uid 1000, and cannot once it has dropped
/// `CAP_KILL`; the child lives until the parent releases it, and exits with 0.
fn kill_requires_cap_kill_for_other_uid(m: &mut User) {
    let ready_pipe = m.room::<i32>(2);
    let release_pipe = m.room::<i32>(2);

    assert_eq!(syscall(PIPE2, &[ready_pipe.0, 0]), 0);
    assert_eq!(syscall(PIPE2, &[release_pipe.0, 0]), 0);

    let ready = [
        ready_pipe.at(0).load() as usize,
        ready_pipe.at(1).load() as usize,
    ];
    let release = [
        release_pipe.at(0).load() as usize,
        release_pipe.at(1).load() as usize,
    ];
    let ready_byte = m.value(0u8);
    let byte = m.value(0u8);
    let ready_token = m.value(b'r');
    let release_token = m.value(b'x');
    let status = m.value(0i32);

    let pid = fork_tid(m.room(1), move || child(ready, release, byte, ready_token));
    assert!(pid >= 0);

    assert_eq!(syscall(CLOSE, &[ready[1]]), 0);
    assert_eq!(syscall(CLOSE, &[release[0]]), 0);
    assert_eq!(syscall(READ, &[ready[0], ready_byte.0, 1]), 1);
    assert_eq!(syscall(CLOSE, &[ready[0]]), 0);

    assert_eq!(syscall(KILL, &[pid as usize, 0]), 0);

    drop_capability(m, CAP_KILL);
    assert_eq!(syscall(KILL, &[pid as usize, 0]), -EPERM);

    assert_eq!(syscall(WRITE, &[release[1], release_token.0, 1]), 1);
    assert_eq!(syscall(CLOSE, &[release[1]]), 0);

    assert_eq!(syscall(WAIT4, &[pid as usize, status.0, 0, 0]), pid);
    let status = status.load();
    assert!(wifexited(status));
    assert_eq!(wexitstatus(status), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    kill_requires_cap_kill_for_other_uid(&mut m);
    exit_group(0)
}
