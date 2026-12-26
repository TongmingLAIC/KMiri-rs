//! DragonOS, `allocation_diagnostics.cc`: `/sys/kernel/debug/mm/allocation_stats`
//! is a complete and stable snapshot. It is read in chunks of 7 bytes, then
//! rewound and read in chunks of 256; the two reports are equal, and every
//! order appears for both zones and in the requests, with the pages that the
//! zone lines count equal to the `free_pages` lines. A kernel that is built
//! with `mm_selftest` also has `/sys/kernel/debug/mm/allocation_selftest`: its
//! report says that every check passed, two reads of it are equal, and the
//! statistics still hold afterwards; without the file that test is skipped.
//! From `allocation_diagnostics.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

use core::fmt;

const READ: usize = 0;
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;

const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const SEEK_SET: usize = 0;
const ENOENT: isize = 2;
/// `struct stat` of the x86-64 ABI: 144 bytes.
const STAT_SIZE: usize = 144;

/// `kStatsPath`.
const STATS_PATH: &str = "/sys/kernel/debug/mm/allocation_stats";

/// `kSelftestPath`.
const SELFTEST_PATH: &str = "/sys/kernel/debug/mm/allocation_selftest";

/// `kOrders`: the orders of the buddy allocator that the report names.
const ORDERS: usize = 19;
/// `char buffer[256]` of `ReadFd`.
const READ_CAP: usize = 256;
/// Room for a report of the file: 3153 bytes on DragonOS.
const REPORT_CAP: usize = 0x2000;
/// `%15s`: the longest name of a zone.
const ZONE_CAP: usize = 15;

/// A `std::string` of the C program: its bytes, and how many there are.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Text {
    bytes: [u8; REPORT_CAP],
    len: usize,
}

impl Text {
    /// `std::string report`, empty.
    fn new() -> Self {
        Text {
            bytes: [0; REPORT_CAP],
            len: 0,
        }
    }

    /// `report.append(buffer, count)`.
    fn append(&mut self, buffer: UPtr<u8>, count: usize) {
        assert!(
            self.len + count <= REPORT_CAP,
            "the report has more than {REPORT_CAP} bytes"
        );
        for i in 0..count {
            self.bytes[self.len + i] = buffer.at(i).load();
        }
        self.len += count;
    }

    /// `report.find(needle) != std::string::npos`.
    fn find(&self, needle: &[u8]) -> bool {
        self.bytes[..self.len]
            .windows(needle.len())
            .any(|window| window == needle)
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"")?;
        for &byte in &self.bytes[..self.len] {
            if (0x20..0x7f).contains(&byte) {
                write!(f, "{}", byte as char)?;
            } else {
                write!(f, "\\x{byte:02x}")?;
            }
        }
        f.write_str("\"")
    }
}

/// The whitespace that `sscanf` skips.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// A `sscanf` of one line of the report.
struct Scan<'a> {
    line: &'a [u8],
    at: usize,
}

impl<'a> Scan<'a> {
    /// The start of `line`.
    fn new(line: &'a [u8]) -> Self {
        Scan { line, at: 0 }
    }

    /// A space of the format: no whitespace at all, or any amount of it.
    fn space(&mut self) {
        while self.at < self.line.len() && is_space(self.line[self.at]) {
            self.at += 1;
        }
    }

    /// A word of the format: exactly these bytes.
    fn word(&mut self, text: &[u8]) -> bool {
        let end = self.at + text.len();
        if end <= self.line.len() && &self.line[self.at..end] == text {
            self.at = end;
            true
        } else {
            false
        }
    }

    /// A word of the format after a space.
    fn keyword(&mut self, text: &[u8]) -> bool {
        self.space();
        self.word(text)
    }

    /// `%15s`: at most `ZONE_CAP` bytes that are not whitespace.
    fn string(&mut self) -> Option<&'a [u8]> {
        self.space();
        let start = self.at;
        while self.at < self.line.len()
            && !is_space(self.line[self.at])
            && self.at - start < ZONE_CAP
        {
            self.at += 1;
        }
        (self.at > start).then(|| &self.line[start..self.at])
    }

    /// `%u`, `%llu`: an unsigned decimal number, with the sign that `sscanf`
    /// accepts.
    fn number(&mut self) -> Option<u64> {
        self.space();
        let mut at = self.at;
        let negative = self.line.get(at) == Some(&b'-');
        if self.line.get(at) == Some(&b'+') || self.line.get(at) == Some(&b'-') {
            at += 1;
        }
        let start = at;
        let mut value = 0u64;
        while let Some(&byte) = self.line.get(at) {
            if !byte.is_ascii_digit() {
                break;
            }
            value = value.wrapping_mul(10).wrapping_add((byte - b'0') as u64);
            at += 1;
        }
        if at == start {
            return None;
        }
        self.at = at;
        Some(if negative {
            value.wrapping_neg()
        } else {
            value
        })
    }
}

/// `strcmp(zone, name) == 0`.
fn is_zone(zone: &[u8], name: &[u8]) -> bool {
    zone == name
}

/// `sscanf(line, "zone %15s order %u free_blocks %llu attempts %llu misses %llu", ..)`.
fn zone_line(line: &[u8]) -> Option<(&[u8], usize, u64, u64, u64)> {
    let mut scan = Scan::new(line);
    if !scan.word(b"zone") {
        return None;
    }
    let zone = scan.string()?;
    if !scan.keyword(b"order") {
        return None;
    }
    let order = scan.number()?;
    if !scan.keyword(b"free_blocks") {
        return None;
    }
    let blocks = scan.number()?;
    if !scan.keyword(b"attempts") {
        return None;
    }
    let attempts = scan.number()?;
    if !scan.keyword(b"misses") {
        return None;
    }
    let misses = scan.number()?;
    Some((zone, order as usize, blocks, attempts, misses))
}

/// `sscanf(line, "free_pages %15s %llu", ..)`.
fn free_pages_line(line: &[u8]) -> Option<(&[u8], u64)> {
    let mut scan = Scan::new(line);
    if !scan.word(b"free_pages") {
        return None;
    }
    let zone = scan.string()?;
    let blocks = scan.number()?;
    Some((zone, blocks))
}

/// `sscanf(line, "request order %u attempts %llu failures %llu", ..)`.
fn request_line(line: &[u8]) -> Option<(usize, u64, u64)> {
    let mut scan = Scan::new(line);
    if !scan.word(b"request") {
        return None;
    }
    if !scan.keyword(b"order") {
        return None;
    }
    let order = scan.number()?;
    if !scan.keyword(b"attempts") {
        return None;
    }
    let attempts = scan.number()?;
    if !scan.keyword(b"failures") {
        return None;
    }
    let failures = scan.number()?;
    Some((order as usize, attempts, failures))
}

/// `ReadFd`: the whole file, read in chunks of `chunk` bytes.
fn read_fd(fd: usize, chunk: usize, m: &mut User) -> Text {
    let mut report = Text::new();
    let buffer = m.room::<u8>(READ_CAP);
    loop {
        let count = syscall(READ, &[fd, buffer.0, chunk]);
        if count == 0 {
            break;
        }
        assert!(count > 0, "read failed: {}", -count);
        if count < 0 {
            break;
        }
        report.append(buffer, count as usize);
    }
    report
}

/// `ReadPath`: the whole file at `path`.
fn read_path(m: &mut User, path: &str) -> Text {
    let at = m.str(path);
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, at, O_RDONLY, 0]);
    assert!(fd >= 0, "open {path} failed: {}", -fd);
    let fd = fd as usize;
    let report = read_fd(fd, 256, m);
    let rc = syscall(CLOSE, &[fd]);
    assert_eq!(rc, 0, "close failed: {}", -rc);
    report
}

/// `CheckStats`.
fn check_stats(report: &Text) {
    assert!(report.find(b"version=1\n"), "no version=1 in {report:?}");
    assert!(
        report.find(b"order_unit=base_pages\n"),
        "no order_unit=base_pages in {report:?}"
    );
    assert!(
        report.find(b"request_unit=buddy_attempt\n"),
        "no request_unit=buddy_attempt in {report:?}"
    );
    assert!(
        report.find(b"snapshot_end=1\n"),
        "no snapshot_end=1 in {report:?}"
    );

    let mut declared_pages = [0u64; 2];
    let mut counted_pages = [0u64; 2];
    let mut seen_zones = [[false; ORDERS]; 2];
    let mut seen_requests = [false; ORDERS];
    let mut free_page_lines = 0usize;
    let mut reason_lines = 0usize;

    // `while (std::getline(stream, line))`: a line ends at `\n`, which is not a
    // part of it.
    let mut at = 0;
    while at < report.len {
        let end = (at..report.len)
            .find(|&i| report.bytes[i] == b'\n')
            .unwrap_or(report.len);
        let line = &report.bytes[at..end];
        if let Some((zone, order, blocks, attempts, failures)) = zone_line(line) {
            assert!(
                is_zone(zone, b"DMA32") || is_zone(zone, b"Normal"),
                "a line for the zone {zone:?}"
            );
            let index = if is_zone(zone, b"DMA32") { 0 } else { 1 };
            assert!(order < ORDERS, "order {order}");
            assert!(
                !seen_zones[index][order],
                "the zone {zone:?} has order {order} twice"
            );
            seen_zones[index][order] = true;
            counted_pages[index] += blocks << order;
            assert!(
                failures <= attempts,
                "order {order}: {failures} misses of {attempts} attempts"
            );
        } else if let Some((zone, blocks)) = free_pages_line(line) {
            assert!(
                is_zone(zone, b"DMA32") || is_zone(zone, b"Normal"),
                "a line for the zone {zone:?}"
            );
            declared_pages[if is_zone(zone, b"DMA32") { 0 } else { 1 }] = blocks;
            free_page_lines += 1;
        } else if let Some((order, attempts, failures)) = request_line(line) {
            assert!(order < ORDERS, "order {order}");
            assert!(!seen_requests[order], "order {order} requested twice");
            seen_requests[order] = true;
            assert!(
                failures <= attempts,
                "order {order}: {failures} failures of {attempts} attempts"
            );
        } else if line.starts_with(b"failure ") {
            reason_lines += 1;
        }
        at = end + 1;
    }

    assert_eq!(free_page_lines, 2, "free_pages lines");
    assert_eq!(reason_lines, 6, "failure lines");
    assert_eq!(counted_pages, declared_pages);
    for order in 0..ORDERS {
        assert!(seen_requests[order], "no request line for order {order}");
        assert!(seen_zones[0][order], "no DMA32 line for order {order}");
        assert!(seen_zones[1][order], "no Normal line for order {order}");
    }
}

/// `AllocationDiagnostics.SnapshotIsCompleteAndStableAcrossPartialReads`.
fn snapshot_is_complete_and_stable_across_partial_reads(m: &mut User) {
    let path = m.str(STATS_PATH);
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    assert!(fd >= 0, "open {STATS_PATH} failed: {}", -fd);
    let fd = fd as usize;

    let report = read_fd(fd, 7, m);

    let offset = syscall(LSEEK, &[fd, 0, SEEK_SET]);
    assert_eq!(offset, 0, "lseek failed: {}", -offset);

    let reread = read_fd(fd, 256, m);

    let rc = syscall(CLOSE, &[fd]);
    assert_eq!(rc, 0, "close failed: {}", -rc);

    assert_eq!(report, reread);
    check_stats(&report);
}

/// `AllocationDiagnostics.PrivateArenaValidatesFailureClassesAndCountConservation`.
fn private_arena_validates_failure_classes_and_count_conservation(m: &mut User) {
    let path = m.str(SELFTEST_PATH);
    let info = m.room::<u8>(STAT_SIZE);
    let rc = syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, info.0, 0]);
    if rc == -ENOENT {
        // `GTEST_SKIP`: the kernel is built without `mm_selftest`.
        skip("the kernel is not built with mm_selftest");
        return;
    }
    assert_eq!(rc, 0, "stat({SELFTEST_PATH}) failed: {}", -rc);

    let first = read_path(m, SELFTEST_PATH);
    for line in [
        &b"status=ok\n"[..],
        b"fragmentation_and_capacity_diagnostics=ok\n",
        b"zone_reserve_and_address_diagnostics=ok\n",
        b"metadata_count_conservation=ok\n",
        b"reserve_scope_irq_fork=ok\n",
        b"summary_fail=0\n",
    ] {
        assert!(first.find(line), "a line is missing in {first:?}");
    }
    assert_eq!(first, read_path(m, SELFTEST_PATH));
    check_stats(&read_path(m, STATS_PATH));
}

pub fn main() {
    let mut m = User::new(0x8000);
    snapshot_is_complete_and_stable_across_partial_reads(&mut m);
    private_arena_validates_failure_classes_and_count_conservation(&mut m);
    exit_group(0)
}
