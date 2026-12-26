//! DragonOS, `kthread_selftest.cc`: `/sys/kernel/debug/kthread/selftest` is
//! the report of the kernel thread self-test. The program reads it whole and
//! checks that every stage of it says `ok`, taking the branch that the report's
//! own skip lines select. From `kthread_selftest.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const OPENAT: usize = 257;

const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;

/// `char buf[256]` of `ReadAll`.
const CHUNK: usize = 256;
/// Room for the report; the kernel's is 338 bytes.
const REPORT_CAP: usize = 0x4000;

/// `std::string::find`: where `needle` lies in the first `len` bytes of
/// `report`, or `None` for `std::string::npos`.
fn find(report: UPtr<u8>, len: usize, needle: &[u8]) -> Option<usize> {
    if needle.len() > len {
        return None;
    }
    let mut i = 0;
    while i + needle.len() <= len {
        if report.at(i).holds(needle) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// `ReadAll`: the file at `path`, appended to `report`; its length.
fn read_all(m: &mut User, path: usize, report: UPtr<u8>) -> usize {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    assert!(fd >= 0, "openat failed: {}", -fd);
    let fd = fd as usize;

    let chunk = m.room::<u8>(CHUNK);
    let mut bytes = [0u8; CHUNK];
    let mut len = 0;
    loop {
        let n = syscall(READ, &[fd, chunk.0, CHUNK]);
        if n == 0 {
            break;
        }
        assert!(n > 0, "read failed: {}", -n);
        let n = n as usize;
        assert!(len + n <= REPORT_CAP, "the report does not fit");
        chunk.get(&mut bytes);
        report.at(len).put(&bytes[..n]);
        len += n;
    }

    assert_eq!(syscall(CLOSE, &[fd]), 0);
    len
}

/// `KthreadSelftest.CreateRunStopAndReapHandshakes`.
fn create_run_stop_and_reap_handshakes(m: &mut User) {
    let path = m.str("/sys/kernel/debug/kthread/selftest");
    let report = m.room::<u8>(REPORT_CAP);
    let len = read_all(m, path, report);
    assert!(len != 0, "the report is empty");

    assert!(find(report, len, b"status=ok\n").is_some());
    // Unsupported clockevent platforms report explicit unavailability; on
    // capable platforms both real deadline checks must have run.
    let deadline_unavailable =
        find(report, len, b"deadline_generation=skip_unavailable\n").is_some();
    if deadline_unavailable {
        assert!(find(report, len, b"deadline_fallback=skip_unavailable\n").is_some());
    } else {
        assert!(find(report, len, b"deadline_generation=ok\n").is_some());
        assert!(find(report, len, b"deadline_fallback=ok\n").is_some());
    }
    // Ordinary kernels skip the private scheduler fixture; a sched_selftest
    // build must pass its real pick and cleanup contract.
    if find(report, len, b"group_switch=skip_sched_disabled\n").is_none() {
        assert!(find(report, len, b"group_switch=ok\n").is_some());
        assert!(find(report, len, b"group_switch_setup=true ").is_some());
        assert!(find(report, len, b" cleanup=true ").is_some());
    }
    assert!(find(report, len, b"pid_membership_lifetime=ok\n").is_some());
    assert!(find(report, len, b"task_destruction=ok\n").is_some());
    assert!(find(report, len, b"task_reaped=true remaining_owners=0\n").is_some());
    assert!(find(report, len, b"sched_entity_destruction=ok\n").is_some());
    assert!(find(report, len, b"sched_entity_remaining_owners=0\n").is_some());
    assert!(find(report, len, b"create_stopped_stop=ok\n").is_some());
    assert!(find(report, len, b"create_and_run_stop=ok\n").is_some());
    assert!(find(report, len, b"quick_exit_512=ok\n").is_some());
    assert!(find(report, len, b"quick_exit_completed=512\n").is_some());
}

pub fn main() {
    let mut m = User::new(0x8000);
    create_run_stop_and_reap_handshakes(&mut m);
    exit_group(0)
}
