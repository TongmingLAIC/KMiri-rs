//! DragonOS, `proc_self_limits.cc`: `setrlimit(RLIMIT_NOFILE)` shows in the
//! `Max open files` line of `/proc/self/limits`, whose soft and hard columns
//! are taken as `std::getline` finds them, and the old limit is restored.
//! From `proc_self_limits.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

use core::fmt;

const READ: usize = 0;
const CLOSE: usize = 3;
const OPENAT: usize = 257;
const PRLIMIT64: usize = 302;

const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;

/// `RLIMIT_NOFILE`.
const RLIMIT_NOFILE: usize = 7;
/// `RLIM_INFINITY`, which is also `(rlim_t)-1`.
const RLIM_INFINITY: u64 = u64::MAX;

/// `kProcSelfLimits`.
const PATH: &str = "/proc/self/limits";

/// The buffer of the `std::ifstream`, of which `xsgetn` asks for one byte less.
const READ_CAP: usize = 8191;
/// The width of a column of `/proc/self/limits`.
const COLUMN: usize = 20;
/// Where the soft limit begins in a line, and the hard limit after it.
const SOFT_AT: usize = 26;
const HARD_AT: usize = 47;
/// `line.size() < 67`: a line that holds the two columns.
const LINE_MIN: usize = HARD_AT + COLUMN;

/// Room for a `std::string` of the test: `unlimited`, or twenty digits.
const VALUE_CAP: usize = 24;

/// A `std::string` of the C program: its bytes, and how many there are.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Text {
    bytes: [u8; VALUE_CAP],
    len: usize,
}

impl Text {
    fn new(bytes: &[u8]) -> Self {
        assert!(bytes.len() <= VALUE_CAP);
        let mut text = Text {
            bytes: [0; VALUE_CAP],
            len: bytes.len(),
        };
        text.bytes[..bytes.len()].copy_from_slice(bytes);
        text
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

/// The `not_space` of `Trim`.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// `Trim(s)`: `s` without the blanks that surround it.
fn trim(mut bytes: &[u8]) -> &[u8] {
    while let [first, rest @ ..] = bytes {
        if !is_space(*first) {
            break;
        }
        bytes = rest;
    }
    while let [rest @ .., last] = bytes {
        if !is_space(*last) {
            break;
        }
        bytes = rest;
    }
    bytes
}

/// `FormatLimitValue`: `unlimited`, or the digits of the value.
fn format_limit(value: u64) -> Text {
    if value == RLIM_INFINITY {
        return Text::new(b"unlimited");
    }
    let mut digits = [0u8; VALUE_CAP];
    let mut count = 0;
    let mut rest = value;
    loop {
        count += 1;
        digits[VALUE_CAP - count] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    Text::new(&digits[VALUE_CAP - count..])
}

/// `line.rfind(needle, 0) == 0`.
fn starts_with(p: UPtr<u8>, at: usize, end: usize, needle: &[u8]) -> bool {
    end - at >= needle.len()
        && needle
            .iter()
            .enumerate()
            .all(|(i, &byte)| p.at(at + i).load() == byte)
}

/// `Trim(line.substr(offset, COLUMN))`: a column of a line.
fn column(p: UPtr<u8>, line: usize, offset: usize) -> Text {
    let mut bytes = [0u8; COLUMN];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = p.at(line + offset + i).load();
    }
    Text::new(trim(&bytes))
}

/// `ReadNoFileFromProc`: the soft and the hard limit of the `Max open files`
/// line, or `None` where the C returns `false`.
fn read_no_file_from_proc(m: &mut User) -> Option<(Text, Text)> {
    let path = m.str(PATH);
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    if fd < 0 {
        return None;
    }
    let fd = fd as usize;

    let buffer = m.room::<u8>(READ_CAP);
    let count = syscall(READ, &[fd, buffer.0, READ_CAP]);
    syscall(CLOSE, &[fd]);
    if count <= 0 {
        return None;
    }
    let count = count as usize;

    // `while (std::getline(in, line))`: a line ends at `\n`, which is not a
    // part of it.
    let mut at = 0;
    while at < count {
        let end = (at..count)
            .find(|&i| buffer.at(i).load() == b'\n')
            .unwrap_or(count);
        if starts_with(buffer, at, end, b"Max open files") {
            if end - at < LINE_MIN {
                return None;
            }
            return Some((column(buffer, at, SOFT_AT), column(buffer, at, HARD_AT)));
        }
        at = end + 1;
    }
    None
}

/// `ProcSelfLimits.ReflectsSetRlimitNoFile`.
fn reflects_set_rlimit_no_file(m: &mut User) {
    let old_limit = m.room::<[u64; 2]>(1);
    let rc = syscall(PRLIMIT64, &[0, RLIMIT_NOFILE, 0, old_limit.0]);
    assert_eq!(rc, 0, "getrlimit failed: errno={}", -rc);

    let [old_cur, old_max] = old_limit.load();
    let new_cur = if old_cur == 0 || old_cur == RLIM_INFINITY {
        let mut candidate = 1024;
        if old_max != RLIM_INFINITY && candidate > old_max {
            candidate = old_max;
        }
        candidate
    } else {
        old_cur - 1
    };
    let new_limit = m.value([new_cur, old_max]);

    let rc = syscall(PRLIMIT64, &[0, RLIMIT_NOFILE, new_limit.0, 0]);
    assert_eq!(rc, 0, "setrlimit failed: errno={}", -rc);

    let parsed = read_no_file_from_proc(m);
    assert!(
        parsed.is_some(),
        "failed to parse 'Max open files' from {PATH}"
    );
    let (proc_soft, proc_hard) = parsed.unwrap();

    let expect_soft = format_limit(new_cur);
    let expect_hard = format_limit(old_max);

    assert_eq!(expect_soft, proc_soft);
    assert_eq!(expect_hard, proc_hard);

    let rc = syscall(PRLIMIT64, &[0, RLIMIT_NOFILE, old_limit.0, 0]);
    assert_eq!(rc, 0, "restore setrlimit failed: errno={}", -rc);
}

pub fn main() {
    let mut m = User::new(0x8000);
    reflects_set_rlimit_no_file(&mut m);
    exit_group(0)
}
