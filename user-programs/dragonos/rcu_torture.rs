//! DragonOS, `rcu_torture.cc`: a write of `seed=.. rounds=..` to
//! `/sys/kernel/debug/rcu/torture` runs the RCU torture test, and the report
//! that a read of the file gives names the seed and the rounds, and says that
//! the readers, the callbacks and the reclaims of the run were counted without
//! a premature, a duplicate or a corrupt one. From `rcu_torture.cc`.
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

/// `kTorturePath`.
const TORTURE: &str = "/sys/kernel/debug/rcu/torture";
/// What glibc's `sysconf(_SC_NPROCESSORS_ONLN)` reads.
const CPU_ONLINE: &str = "/sys/devices/system/cpu/online";

/// `kRounds`.
const ROUNDS: u64 = 256;
/// The seeds of `RcuTorture.ReproducibleBoundedSeeds`.
const SEEDS: [u64; 2] = [0x1, 0xdeadbeefcafebabe];

/// `char buf[512]` of `ReadAll`.
const READ_CAP: usize = 512;
/// Room for the report that `ReadAll` gathers; the kernel's is 485 bytes.
const REPORT_CAP: usize = 0x1000;
/// `char command[96]`.
const COMMAND_CAP: usize = 96;
/// The `char buf[1024]` with which glibc's `__get_nprocs` reads the CPUs.
const CPU_CAP: usize = 1024;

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

    /// `report.find(needle, from)`: where `needle` lies at or after `from`, or
    /// `None` for `std::string::npos`.
    fn find(self, needle: &[u8], from: usize) -> Option<usize> {
        if needle.len() > self.len {
            return None;
        }
        (from..=self.len - needle.len()).find(|&at| self.bytes.at(at).holds(needle))
    }

    /// `report.find(parts.concat())`: where the parts lie one after the other.
    fn find_parts(self, parts: &[&[u8]], from: usize) -> Option<usize> {
        let total: usize = parts.iter().map(|part| part.len()).sum();
        if total > self.len {
            return None;
        }
        'at: for at in from..=self.len - total {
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

    /// `report.find(needle) != std::string::npos`.
    fn contains(self, needle: &[u8]) -> bool {
        self.find(needle, 0).is_some()
    }
}

/// `ReadAll`: the file at `path`, as `std::string::append` gathers it.
fn read_all(m: &mut User, path: usize) -> Report {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    assert!(fd >= 0, "open({TORTURE}) failed: errno={}", -fd);
    let fd = fd as usize;

    let content = m.room::<u8>(REPORT_CAP);
    let buf = m.room::<u8>(READ_CAP);
    let mut len = 0;
    loop {
        let n = syscall(READ, &[fd, buf.0, READ_CAP]);
        if n == 0 {
            break;
        }
        assert!(n > 0, "read({TORTURE}) failed: errno={}", -n);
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
    assert_eq!(closed, 0, "close({TORTURE}) failed: errno={}", -closed);
    Report {
        bytes: content,
        len,
    }
}

/// `isspace` in the C locale.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `strtoull(value.c_str(), &parse_end, 0)`: the value, where the number ends,
/// and whether it does not fit in an `unsigned long long`, which sets `errno`
/// to `ERANGE`. Where there is no number, the end is the start of the value, as
/// the C's `endptr` is.
fn strtoull(bytes: UPtr<u8>, at: usize, end: usize) -> (u64, usize, bool) {
    let mut i = at;
    while i < end && is_space(bytes.at(i).load()) {
        i += 1;
    }

    let mut negative = false;
    if i < end && matches!(bytes.at(i).load(), b'+' | b'-') {
        negative = bytes.at(i).load() == b'-';
        i += 1;
    }

    // Base 0: `0x` is hexadecimal when a hex digit follows, and a leading `0`
    // is octal. The `0` is a digit of the number, so it is not skipped.
    let mut base = 10u64;
    if i < end && bytes.at(i).load() == b'0' {
        if i + 2 < end
            && (bytes.at(i + 1).load() | 0x20) == b'x'
            && bytes.at(i + 2).load().is_ascii_hexdigit()
        {
            base = 16;
            i += 2;
        } else {
            base = 8;
        }
    }

    let mut value = 0u64;
    let mut digits = 0;
    let mut range_error = false;
    while i < end {
        let byte = bytes.at(i).load();
        let digit = match byte {
            b'0'..=b'9' => u64::from(byte - b'0'),
            b'a'..=b'f' if base == 16 => u64::from(byte - b'a' + 10),
            b'A'..=b'F' if base == 16 => u64::from(byte - b'A' + 10),
            _ => break,
        };
        let (product, product_over) = value.overflowing_mul(base);
        let (sum, sum_over) = product.overflowing_add(digit);
        range_error |= product_over || sum_over;
        value = sum;
        digits += 1;
        i += 1;
    }

    if digits == 0 {
        return (0, at, false);
    }
    if negative {
        value = value.wrapping_neg();
    }
    (value, i, range_error)
}

/// `Field(report, name)`: the number after the first `name=` of the report, as
/// `strtoull(.., 0)` reads it, with the checks that the C makes of it.
fn field(report: Report, name: &str) -> u64 {
    let start = report.find_parts(&[name.as_bytes(), b"="], 0);
    assert!(start.is_some(), "the report has no {name}=");
    let at = start.unwrap() + name.len() + 1;
    let end = report.find(b"\n", at).unwrap_or(report.len);

    let (value, parse_end, range_error) = strtoull(report.bytes, at, end);
    assert!(!range_error, "Field({name}): errno=ERANGE");
    assert_ne!(parse_end, at, "Field({name}): no number");
    assert_eq!(
        parse_end, end,
        "Field({name}): the number does not end the value"
    );
    value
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
/// file names. On failure it gives 0, as glibc does.
fn nprocessors_onln(m: &mut User, path: usize) -> isize {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY | O_CLOEXEC, 0]);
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

/// `RunSeed(seed)`.
fn run_seed(m: &mut User, path: usize, cpu_path: usize, seed: u64) {
    // `snprintf(command, sizeof(command), "seed=0x%016llx rounds=%zu", ..)`.
    let command = m.room::<u8>(COMMAND_CAP);
    let length = put_text(
        command,
        format_args!("seed=0x{:016x} rounds={}", seed, ROUNDS),
    );
    assert!(length > 0);
    assert!(length < COMMAND_CAP);

    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_WRONLY, 0]);
    assert!(fd >= 0, "open({TORTURE}) failed: errno={}", -fd);
    let fd = fd as usize;
    let written = syscall(WRITE, &[fd, command.0, length]);
    let closed = syscall(CLOSE, &[fd]);
    assert_eq!(closed, 0, "close({TORTURE}) failed: errno={}", -closed);

    let report = read_all(m, path);
    assert!(!report.empty(), "report.empty()");
    assert_eq!(written, length as isize, "write errno={}", -written);
    assert!(report.contains(b"status=ok\n"), "status=ok");
    assert_eq!(seed, field(report, "seed"));
    assert_eq!(ROUNDS, field(report, "rounds"));
    assert_eq!(ROUNDS, field(report, "publishes"));

    let online_cpus = nprocessors_onln(m, cpu_path);
    assert!(online_cpus > 0, "sysconf(_SC_NPROCESSORS_ONLN) failed");

    let reported_cpus = field(report, "cpus");
    let readers = field(report, "readers");
    assert_eq!(online_cpus as u64, reported_cpus);
    assert!(readers >= 1);
    assert!(readers <= reported_cpus);
    if online_cpus > 1 {
        assert!(readers > 1);
    }
    assert!(field(report, "reads") > 0);
    assert!(field(report, "synchronize_calls") > 0);
    assert!(field(report, "barrier_calls") > 0);

    let admitted = field(report, "callbacks_admitted");
    let invoked = field(report, "callbacks_invoked");
    let sync_reclaims = field(report, "sync_reclaims");
    assert_eq!(admitted, invoked);
    assert_eq!(ROUNDS + 1, invoked + sync_reclaims);
    assert_eq!(field(report, "premature_reclaims"), 0);
    assert_eq!(field(report, "duplicate_reclaims"), 0);
    assert_eq!(field(report, "corrupt_reads"), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let path = m.str(TORTURE);
    let cpu_path = m.str(CPU_ONLINE);
    for seed in SEEDS {
        run_seed(&mut m, path, cpu_path, seed);
    }
    exit_group(0)
}
