//! DragonOS, `timekeeping_selftest.cc`: the report of
//! `/sys/kernel/debug/timekeeping/selftest` says `ok` for every check that it
//! has, is the same on two opens, and a write to it fails with `EPERM`.
//! From `timekeeping_selftest.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const OPENAT: usize = 257;

const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_CLOEXEC: usize = 0x80000;
const EPERM: isize = 1;

/// `kSelftestPath`.
const PATH: &str = "/sys/kernel/debug/timekeeping/selftest";

/// `char buffer[127]` of `ReadAll`.
const READ_CAP: usize = 127;
/// Room for the report that `ReadAll` gathers; the kernel's is 2333 bytes.
const REPORT_CAP: usize = 0x1000;

/// What `ReadAll` returns: the report in user memory, and how many bytes it is.
#[derive(Clone, Copy)]
struct Report {
    bytes: UPtr<u8>,
    len: usize,
}

impl Report {
    /// `report.empty()`.
    fn empty(self) -> bool {
        self.len == 0
    }

    /// `report.find(needle)`: where `needle` lies, or `None` for
    /// `std::string::npos`.
    fn find(self, needle: &[u8]) -> Option<usize> {
        if needle.len() > self.len {
            return None;
        }
        (0..=self.len - needle.len()).find(|&at| self.bytes.at(at).holds(needle))
    }

    /// `report.find(parts.concat())`: where the parts lie one after the other.
    fn find_parts(self, parts: &[&[u8]]) -> Option<usize> {
        let total: usize = parts.iter().map(|part| part.len()).sum();
        if total > self.len {
            return None;
        }
        'at: for at in 0..=self.len - total {
            let mut i = at;
            for part in parts {
                for &byte in *part {
                    if self.bytes.at(i).load() != byte {
                        continue 'at;
                    }
                    i += 1;
                }
            }
            return Some(at);
        }
        None
    }
}

/// `first == second`.
fn same(first: Report, second: Report) -> bool {
    first.len == second.len
        && (0..first.len).all(|i| first.bytes.at(i).load() == second.bytes.at(i).load())
}

/// `ReadAll(fd)`: the whole file that `fd` gives, in a report of its own.
fn read_all(m: &mut User, fd: usize) -> Report {
    let content = m.room::<u8>(REPORT_CAP);
    let buffer = m.room::<u8>(READ_CAP);
    let mut len = 0;
    loop {
        let n = syscall(READ, &[fd, buffer.0, READ_CAP]);
        if n == 0 {
            break;
        }
        assert!(n > 0, "read({PATH}) failed: errno={}", -n);
        let n = n as usize;
        assert!(len + n <= REPORT_CAP, "the report does not fit");
        for i in 0..n {
            content.at(len + i).store(buffer.at(i).load());
        }
        len += n;
    }
    Report {
        bytes: content,
        len,
    }
}

/// `TimekeepingSelftest.KernelPureAndTransactionalChecksPass`.
fn kernel_pure_and_transactional_checks_pass(m: &mut User, path: usize) {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY | O_CLOEXEC, 0]);
    assert!(fd >= 0, "open({PATH}) failed: errno={}", -fd);
    let report = read_all(m, fd as usize);
    assert_eq!(syscall(CLOSE, &[fd as usize]), 0);

    assert!(!report.empty(), "report.empty()");
    assert_eq!(report.find(b"status=ok\n"), Some(0));
    assert_eq!(report.find(b"=fail\n"), None);
    assert!(report.find(b"timekeeping.wrap_24=ok\n").is_some());
    for name in [
        "jiffies_phase_elapsed",
        "jiffies_fallback_gate",
        "jiffies_phase_overflow",
        "jiffies_source_handoff",
        "jiffies_unstable_handoff",
    ] {
        assert!(
            report
                .find_parts(&[b"timekeeping.", name.as_bytes(), b"=ok\n"])
                .is_some(),
            "timekeeping.{name}=ok"
        );
    }
    assert!(report.find(b"timekeeping.switch_continuity=ok\n").is_some());
    assert!(report
        .find(b"timekeeping.settimeofday_domains=ok\n")
        .is_some());
    assert!(report.find(b"rwlock.ticket_fifo=ok\n").is_some());
    assert!(report.find(b"rwlock.upgrader_reader_limit=ok\n").is_some());
    assert!(report
        .find(b"rwlock.pending_blocks_new_owners=ok\n")
        .is_some());
    for name in [
        "sched_clock",
        "rq_bounded",
        "rq_reset",
        "usage_balance",
        "usage_reset_with_balance",
        "zero_limit_observes_reset",
        "independent_consumers",
    ] {
        assert!(
            report
                .find_parts(&[b"virtual_time.", name.as_bytes(), b"=ok\n"])
                .is_some(),
            "virtual_time.{name}=ok"
        );
    }
    assert!(report
        .find(b"timekeeping.backward_delta_boundaries=ok\n")
        .is_some());
    assert!(report
        .find(b"timekeeping.backward_read_zero_elapsed=ok\n")
        .is_some());
    assert!(report
        .find(b"timekeeping.backward_forward_fraction_progress=ok\n")
        .is_some());
    // These five checks are not in the kernel built for KMiri:
    // `kvm_allocator.staged_success`,
    // `kvm_allocator.mapping_failure_releases_frame`,
    // `timekeeping.tsc_deadline_conversion`, `virtual_time.kvm_steal_reader` and
    // `virtual_time.kvm_shutdown_states`.
    if cfg!(not(miri)) {
        assert!(report.find(b"kvm_allocator.staged_success=ok\n").is_some());
        assert!(report
            .find(b"timekeeping.tsc_deadline_conversion=ok\n")
            .is_some());
        assert!(report.find(b"virtual_time.kvm_steal_reader=ok\n").is_some());
        assert!(report
            .find(b"virtual_time.kvm_shutdown_states=ok\n")
            .is_some());
        assert!(report
            .find(b"kvm_allocator.mapping_failure_releases_frame=ok\n")
            .is_some());
    }
    // The isolated timer queue fixture is compiled only for mm_selftest.
    // Regular production kernels retain the existing selftest report shape.
    if report.find(b"timer.queue_frontier=").is_some() {
        assert!(report.find(b"timer.queue_frontier=ok\n").is_some());
    }
    assert!(report.find(b"summary_fail=0\n").is_some());
}

/// `TimekeepingSelftest.ReportIsPerOpenSnapshotAndReadOnly`.
fn report_is_per_open_snapshot_and_read_only(m: &mut User, path: usize) {
    let first = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY | O_CLOEXEC, 0]);
    assert!(first >= 0);
    let first_report = read_all(m, first as usize);
    assert_eq!(syscall(CLOSE, &[first as usize]), 0);

    let second = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY | O_CLOEXEC, 0]);
    assert!(second >= 0);
    let second_report = read_all(m, second as usize);
    assert_eq!(syscall(CLOSE, &[second as usize]), 0);
    assert!(
        same(first_report, second_report),
        "first_report == second_report"
    );

    let writable = syscall(OPENAT, &[AT_FDCWD as usize, path, O_WRONLY | O_CLOEXEC, 0]);
    assert!(
        writable >= 0,
        "root open for callback test failed: errno={}",
        -writable
    );
    let x = m.value(b'x');
    assert_eq!(syscall(WRITE, &[writable as usize, x.0, 1]), -EPERM);
    assert_eq!(syscall(CLOSE, &[writable as usize]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let path = m.str(PATH);
    kernel_pure_and_transactional_checks_pass(&mut m, path);
    report_is_per_open_snapshot_and_read_only(&mut m, path);
    exit_group(0)
}
