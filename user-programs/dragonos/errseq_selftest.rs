//! DragonOS, `errseq_selftest.cc`: `/sys/kernel/debug/errseq/selftest` reports
//! `ok` for every case of the errseq selftest, and reading it again gives the
//! same report.
//! From `errseq_selftest.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

const READ: usize = 0;
const CLOSE: usize = 3;
const OPENAT: usize = 257;

const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;

/// `kErrSeqSelftestPath`.
const PATH: &str = "/sys/kernel/debug/errseq/selftest";

/// `char buf[256]` of `ReadAll`.
const READ_BUF: usize = 256;
/// Room for the report that `ReadAll` gathers: a line per case, each short.
const REPORT_CAP: usize = 4096;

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

    /// `report.find(needle) != std::string::npos`.
    fn contains(self, needle: &[u8]) -> bool {
        if needle.len() > self.len {
            return false;
        }
        (0..=self.len - needle.len()).any(|at| self.bytes.at(at).holds(needle))
    }
}

/// `first == second`.
fn same(first: Report, second: Report) -> bool {
    first.len == second.len
        && (0..first.len).all(|i| first.bytes.at(i).load() == second.bytes.at(i).load())
}

/// `ReadAll(path)`.
fn read_all(m: &mut User, path: usize) -> Report {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    assert!(fd >= 0, "open({PATH}) failed: errno={}", -fd);

    let content = m.room::<u8>(REPORT_CAP);
    let buf = m.room::<u8>(READ_BUF);
    let mut len = 0;
    loop {
        let n = syscall(READ, &[fd as usize, buf.0, READ_BUF]);
        if n == 0 {
            break;
        }
        assert!(n > 0, "read({PATH}) failed: errno={}", -n);
        assert!(
            len + n as usize <= REPORT_CAP,
            "the report does not fit in {REPORT_CAP} bytes"
        );
        for i in 0..n as usize {
            content.at(len + i).store(buf.at(i).load());
        }
        len += n as usize;
    }

    let closed = syscall(CLOSE, &[fd as usize]);
    assert_eq!(closed, 0, "close({PATH}) failed: errno={}", -closed);
    Report {
        bytes: content,
        len,
    }
}

/// `ExpectReportOk(report)`.
fn expect_report_ok(report: Report) {
    assert!(report.contains(b"status=ok\n"), "status=ok");
    assert!(report.contains(b"unseen_sample=ok\n"), "unseen_sample=ok");
    assert!(report.contains(b"multi_watcher=ok\n"), "multi_watcher=ok");
    assert!(report.contains(b"late_sample=ok\n"), "late_sample=ok");
    assert!(
        report.contains(b"pagecache_multi_fd=ok\n"),
        "pagecache_multi_fd=ok"
    );
    assert!(
        report.contains(b"syncfs_sb_cursor=ok\n"),
        "syncfs_sb_cursor=ok"
    );
    assert!(
        report.contains(b"sync_file_range_wait=ok\n"),
        "sync_file_range_wait=ok"
    );
    assert!(report.contains(b"msync_range=ok\n"), "msync_range=ok");
}

/// `ErrSeqSelftest.ReportIsPresentAndSuccessful`.
fn report_is_present_and_successful(m: &mut User, path: usize) {
    let report = read_all(m, path);
    assert!(!report.empty(), "report.empty()");
    expect_report_ok(report);
}

/// `ErrSeqSelftest.ReportIsStableAcrossReads`.
fn report_is_stable_across_reads(m: &mut User, path: usize) {
    let first = read_all(m, path);
    let second = read_all(m, path);

    assert!(!first.empty(), "first.empty()");
    assert!(!second.empty(), "second.empty()");
    expect_report_ok(first);
    expect_report_ok(second);
    assert!(same(first, second), "first == second");
}

pub fn main() {
    let mut m = User::new(0x8000);
    let path = m.str(PATH);
    report_is_present_and_successful(&mut m, path);
    report_is_stable_across_reads(&mut m, path);
    exit_group(0)
}
