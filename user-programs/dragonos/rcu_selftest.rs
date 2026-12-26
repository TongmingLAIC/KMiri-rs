//! DragonOS, `rcu_selftest.cc`: the debugfs files of the RCU selftest. A read
//! of `/sys/kernel/debug/rcu/selftest` runs the RCU and SRCU selftests and
//! gives a report whose every phase is `ok`, and the same report again; the
//! snapshots of the callback queues, of the progress state and of its
//! statistics, and of the SRCU domains, have the fields that the test names.
//! From `rcu_selftest.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const OPENAT: usize = 257;

const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_CLOEXEC: usize = 0x80000;

/// `kRcuSelftestPath`.
const SELFTEST: &str = "/sys/kernel/debug/rcu/selftest";
/// `kRcuCallbacksPath`.
const CALLBACKS: &str = "/sys/kernel/debug/rcu/callbacks";
/// `kRcuStatePath`.
const STATE: &str = "/sys/kernel/debug/rcu/state";
/// `kRcuStatsPath`.
const STATS: &str = "/sys/kernel/debug/rcu/stats";
/// `kSrcuStatePath`.
const SRCU_STATE: &str = "/sys/kernel/debug/rcu/srcu/state";
/// What glibc's `sysconf(_SC_NPROCESSORS_ONLN)` reads.
const CPU_ONLINE: &str = "/sys/devices/system/cpu/online";

/// `char buf[256]` of `ReadAll`.
const READ_CAP: usize = 256;
/// Room for the report that `ReadAll` gathers; the kernel's largest is 333 bytes.
const REPORT_CAP: usize = 0x1000;
/// The `char buf[1024]` with which glibc's `__get_nprocs` reads the CPUs.
const CPU_CAP: usize = 1024;

/// A path of the test: its text, and where its C string lies in user memory.
#[derive(Clone, Copy)]
struct Path {
    text: &'static str,
    at: usize,
}

impl Path {
    /// `path`, in user memory.
    fn new(m: &mut User, text: &'static str) -> Self {
        Path {
            text,
            at: m.str(text),
        }
    }
}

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

    /// `report.substr(at, count)`, which the C clamps to the end of the string.
    fn slice(self, at: usize, count: usize) -> Report {
        let end = (at + count).min(self.len);
        Report {
            bytes: self.bytes.at(at),
            len: end - at,
        }
    }

    /// `report.find(needle, from)`: where `needle` lies at or after `from`, or
    /// `None` for `std::string::npos`.
    fn find(self, needle: &[u8], from: usize) -> Option<usize> {
        if needle.len() > self.len {
            return None;
        }
        (from..=self.len - needle.len()).find(|&at| self.bytes.at(at).holds(needle))
    }

    /// `report.find(needle) != std::string::npos`.
    fn contains(self, needle: &[u8]) -> bool {
        self.find(needle, 0).is_some()
    }
}

/// `first == second`.
fn same(first: Report, second: Report) -> bool {
    first.len == second.len
        && (0..first.len).all(|i| first.bytes.at(i).load() == second.bytes.at(i).load())
}

/// `ReadAll(path)`: the file, as `std::string::append` gathers it.
fn read_all(m: &mut User, path: Path) -> Report {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path.at, O_RDONLY, 0]);
    assert!(fd >= 0, "open({}) failed: errno={}", path.text, -fd);
    let fd = fd as usize;

    let content = m.room::<u8>(REPORT_CAP);
    let buf = m.room::<u8>(READ_CAP);
    let mut len = 0;
    loop {
        let n = syscall(READ, &[fd, buf.0, READ_CAP]);
        if n == 0 {
            break;
        }
        assert!(n > 0, "read({}) failed: errno={}", path.text, -n);
        let n = n as usize;
        assert!(
            len + n <= REPORT_CAP,
            "the report does not fit in {REPORT_CAP} bytes"
        );
        for i in 0..n {
            content.at(len + i).store(buf.at(i).load());
        }
        len += n;
    }

    let closed = syscall(CLOSE, &[fd]);
    assert_eq!(closed, 0, "close({}) failed: errno={}", path.text, -closed);
    Report {
        bytes: content,
        len,
    }
}

/// glibc's count of the CPUs that `/sys/devices/system/cpu/online` names:
/// ranges like `0-3`, and single numbers, separated by commas.
fn count_cpus(bytes: UPtr<u8>, len: usize) -> u64 {
    let mut count = 0;
    let mut i = 0;
    while i < len {
        if matches!(bytes.at(i).load(), b' ' | b'\t' | b',' | b'\n') {
            i += 1;
            continue;
        }
        let digits_at = i;
        let mut start = 0u64;
        while i < len && bytes.at(i).load().is_ascii_digit() {
            start = start * 10 + u64::from(bytes.at(i).load() - b'0');
            i += 1;
        }
        if i == digits_at {
            break;
        }
        let mut end = start;
        if i < len && bytes.at(i).load() == b'-' {
            i += 1;
            while i < len && bytes.at(i).load().is_ascii_digit() {
                end = end * 10 + u64::from(bytes.at(i).load() - b'0');
                i += 1;
            }
        }
        count += end - start + 1;
        while i < len && !matches!(bytes.at(i).load(), b',' | b'\n') {
            i += 1;
        }
    }
    count
}

/// `sysconf(_SC_NPROCESSORS_ONLN)`: glibc reads `/sys/devices/system/cpu/online`
/// with one `openat`, one `read` and one `close`, and counts the CPUs that the
/// ranges of the file name. When the file cannot be read it gives 0; glibc
/// would then ask `/proc/stat` and `sched_getaffinity`, which this program does
/// not.
fn nprocessors_onln(m: &mut User, path: Path) -> isize {
    let fd = syscall(
        OPENAT,
        &[AT_FDCWD as usize, path.at, O_RDONLY | O_CLOEXEC, 0],
    );
    if fd < 0 {
        return 0;
    }
    let fd = fd as usize;

    let buf = m.room::<u8>(CPU_CAP);
    let n = syscall(READ, &[fd, buf.0, CPU_CAP]);
    let _ = syscall(CLOSE, &[fd]);
    if n <= 0 {
        return 0;
    }
    count_cpus(buf, n as usize) as isize
}

/// `ExpectReportOk(report)`.
fn expect_report_ok(m: &mut User, cpu: Path, report: Report) {
    assert!(report.contains(b"status=ok\n"), "status=ok");
    assert!(report.contains(b"pr1=ok\n"), "pr1=ok");
    let online_cpus = nprocessors_onln(m, cpu);
    assert!(online_cpus > 0, "sysconf(_SC_NPROCESSORS_ONLN) failed");
    if online_cpus == 1 {
        assert!(
            report.contains(b"smp_litmus=skip:no-remote-cpu\n"),
            "smp_litmus=skip:no-remote-cpu"
        );
    } else {
        assert!(report.contains(b"smp_litmus=ok\n"), "smp_litmus=ok");
    }
    assert!(report.contains(b"pr2=ok\n"), "pr2=ok");
    assert!(report.contains(b"pr3=ok\n"), "pr3=ok");
    assert!(report.contains(b"pr5=ok\n"), "pr5=ok");
}

/// `RcuSelftest.ReportIsPresentAndSuccessful`.
fn report_is_present_and_successful(m: &mut User, selftest: Path, cpu: Path) {
    let report = read_all(m, selftest);
    assert!(!report.empty(), "report.empty()");
    expect_report_ok(m, cpu, report);
}

/// `RcuSelftest.ReportIsStableAcrossReads`.
fn report_is_stable_across_reads(m: &mut User, selftest: Path, cpu: Path) {
    let first = read_all(m, selftest);
    let second = read_all(m, selftest);

    assert!(!first.empty(), "first.empty()");
    assert!(!second.empty(), "second.empty()");
    expect_report_ok(m, cpu, first);
    expect_report_ok(m, cpu, second);
    assert!(same(first, second), "first == second");
}

/// `RcuSelftest.CallbackQueueSnapshotIsPresentAndStablePerOpen`.
fn callback_queue_snapshot_is_present_and_stable_per_open(m: &mut User, callbacks: Path) {
    let report = read_all(m, callbacks);
    assert!(!report.empty(), "report.empty()");
    for needle in [
        "aggregate total=",
        " done=",
        " wait=",
        " next_ready=",
        " next=",
        " executing=",
        "cpu=0 total=",
    ] {
        assert!(report.contains(needle.as_bytes()), "{needle}");
    }
}

/// `RcuSelftest.ProgressStateSnapshotIsPresent`.
fn progress_state_snapshot_is_present(m: &mut User, state: Path) {
    let report = read_all(m, state);
    assert!(!report.empty(), "report.empty()");
    for needle in [
        "active=",
        "current_seq=",
        "completed_seq=",
        "next_progress_ns=",
    ] {
        assert!(report.contains(needle.as_bytes()), "{needle}");
    }
}

/// `RcuSelftest.ProgressStatisticsArePresent`.
fn progress_statistics_are_present(m: &mut User, stats: Path) {
    let report = read_all(m, stats);
    assert!(!report.empty(), "report.empty()");
    for needle in [
        "gp_started=",
        "gp_completed=",
        "ipi_attempted=",
        "callback_time_budget_hits=",
        "slow_callbacks=",
    ] {
        assert!(report.contains(needle.as_bytes()), "{needle}");
    }
}

/// `RcuSelftest.SrcuDomainsArePresentAndQuiescent`.
fn srcu_domains_are_present_and_quiescent(m: &mut User, selftest: Path, srcu: Path, cpu: Path) {
    // Opening the shared selftest file runs the deterministic SRCU state and
    // runtime checks before this state snapshot is inspected.
    let selftest_report = read_all(m, selftest);
    assert!(!selftest_report.empty(), "selftest.empty()");
    expect_report_ok(m, cpu, selftest_report);

    let state = read_all(m, srcu);
    assert!(!state.empty(), "state.empty()");
    for name in ["name=tracepoint", "name=reboot_notifier"] {
        let start = state.find(name.as_bytes(), 0);
        assert!(start.is_some(), "the state has no {name}");
        let start = start.unwrap();
        let end = state.find(b"\n", start).unwrap_or(state.len);
        let line = state.slice(start, end - start);
        assert!(line.contains(b"active=true"), "{name}: active=true");
        assert!(line.contains(b"callbacks=0"), "{name}: callbacks=0");
        assert!(line.contains(b"executing=false"), "{name}: executing=false");
    }
}

pub fn main() {
    let mut m = User::new(0x10_000);
    let selftest = Path::new(&mut m, SELFTEST);
    let callbacks = Path::new(&mut m, CALLBACKS);
    let state = Path::new(&mut m, STATE);
    let stats = Path::new(&mut m, STATS);
    let srcu = Path::new(&mut m, SRCU_STATE);
    let cpu = Path::new(&mut m, CPU_ONLINE);

    report_is_present_and_successful(&mut m, selftest, cpu);
    report_is_stable_across_reads(&mut m, selftest, cpu);
    callback_queue_snapshot_is_present_and_stable_per_open(&mut m, callbacks);
    progress_state_snapshot_is_present(&mut m, state);
    progress_statistics_are_present(&mut m, stats);
    srcu_domains_are_present_and_quiescent(&mut m, selftest, srcu, cpu);
    exit_group(0)
}
