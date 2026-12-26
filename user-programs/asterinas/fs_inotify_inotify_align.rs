//! Asterinas, `fs/inotify/inotify_align.c`: the alignment of `inotify` events.
//! Files with names of 1 to 16 characters are created in a watched directory;
//! `FIONREAD` reports the size that `read` then returns, every event is 16
//! bytes of header and the name padded with zeros to a multiple of 16, and the
//! events carry the names in the order of creation.
//! From `fs/inotify/inotify_align.c`.
#![forbid(unsafe_code)]

use core::fmt::{self, Write};

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const IOCTL: usize = 16;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const CLOCK_NANOSLEEP: usize = 230;
const INOTIFY_ADD_WATCH: usize = 254;
const OPENAT: usize = 257;
const INOTIFY_INIT1: usize = 294;

// The flags of the calls.
const AT_FDCWD: isize = -100;
const O_WRONLY: usize = 0o1;
const O_CREAT: usize = 0o100;
const IN_CREATE: usize = 0x100;
const FIONREAD: usize = 0x541b;
const CLOCK_REALTIME: usize = 0;

const EEXIST: isize = 17;

/// `struct inotify_event`: `wd` at 0, `mask` at 4, `len` at 12 and the name
/// from 16; its alignment is 4.
const INOTIFY_EVENT_SIZE: usize = 16;
const EVENT_ALIGN: usize = 4;
const WD: usize = 0;
const MASK: usize = 4;
const LEN: usize = 12;
const NAME: usize = 16;

const BUF_SIZE: usize = 4096;
const OUT_SIZE: usize = 128;

const DIR: &str = "inotify_align_tmp";

/// Test files with different name lengths to test alignment.
const TEST_FILES: [&str; 6] = [
    "inotify_align_tmp/a",
    "inotify_align_tmp/ab",
    "inotify_align_tmp/abc",
    "inotify_align_tmp/abcd",
    "inotify_align_tmp/abcdefgh",
    "inotify_align_tmp/abcdefghijklmnop",
];

/// The names that the events carry; `None` is the `NULL` at the end.
const EXPECTED_NAMES: [Option<&str>; 7] = [
    Some("a"),
    Some("ab"),
    Some("abc"),
    Some("abcd"),
    Some("abcdefgh"),
    Some("abcdefghijklmnop"),
    None,
];

/// A name of `len` bytes at most, up to its first zero, for `%s`.
struct Name {
    bytes: UPtr<u8>,
    len: usize,
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for i in 0..self.len {
            match self.bytes.at(i).load() {
                0 => break,
                byte => f.write_char(byte as char)?,
            }
        }
        Ok(())
    }
}

/// `ensure_dir`: `mkdir(path, 0700)`, which may find the directory there.
fn ensure_dir(m: &mut User, path: &str) {
    let r = syscall(MKDIR, &[m.str(path), 0o700]);
    assert!(r >= 0 || r == -EEXIST);
}

/// `create_file`.
fn create_file(m: &mut User, path: &str) {
    let path = m.str(path);
    let fd = syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_CREAT | O_WRONLY, 0o600],
    );
    assert!(fd >= 0);
    syscall(CLOSE, &[fd as usize]);
}

/// Round up to the nearest multiple of 16.
fn round_to_16(n: usize) -> usize {
    (n + 15) & !15
}

/// The size of the event of a file of this name.
fn expected_event_size(name: Option<&str>) -> usize {
    // +1 for the null terminator.
    let name_len = name.map_or(0, |name| name.len() + 1);
    INOTIFY_EVENT_SIZE + round_to_16(name_len)
}

pub fn main() {
    let mut m = User::new(0x8000);

    ensure_dir(&mut m, DIR);

    let ifd = ok(syscall(INOTIFY_INIT1, &[0]));

    let dir = m.str(DIR);
    let wd = syscall(INOTIFY_ADD_WATCH, &[ifd, dir, IN_CREATE]);
    assert!(wd >= 0);

    // Create test files to generate events.
    for file in TEST_FILES {
        create_file(&mut m, file);
    }

    // Wait a bit for events to be queued.
    let ts = m.value([0u64, 100 * 1000 * 1000]);
    syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, ts.0, 0]);

    // Check `FIONREAD` before reading.
    let pending = m.value(0i32);
    assert!(syscall(IOCTL, &[ifd, FIONREAD, pending.0]) >= 0);

    let out = m.room::<u8>(OUT_SIZE);
    print(
        out,
        format_args!("FIONREAD reports {} bytes pending\n", pending.load()),
    );

    // Read all events.
    let buf = m.room::<u8>(BUF_SIZE);
    let total_read = syscall(READ, &[ifd, buf.0, BUF_SIZE]);
    assert!(total_read >= 0);

    print(out, format_args!("Read {total_read} bytes total\n"));

    // `FIONREAD` matches the size that was read.
    assert_eq!(total_read, pending.load() as isize);
    let total_read = total_read as usize;

    // Parse and verify the events.
    let mut offset = 0;
    let mut event_count = 0;
    while offset < total_read {
        assert!(offset + INOTIFY_EVENT_SIZE <= total_read);

        let event = buf.at(offset);
        let expected_name = EXPECTED_NAMES[event_count];

        // The event is aligned.
        assert_eq!(event.0 % EVENT_ALIGN, 0);

        // The `len` field is the padded length of the name.
        let len = event.field::<u32>(LEN).load() as usize;
        let actual_name_len = expected_name.map_or(0, |name| name.len() + 1);
        assert_eq!(len, round_to_16(actual_name_len));

        // The size of the event is a multiple of 16.
        let event_size = INOTIFY_EVENT_SIZE + len;
        assert_eq!(event_size, expected_event_size(expected_name));
        assert_eq!(event_size % INOTIFY_EVENT_SIZE, 0);

        // The name, and the zeros that pad it.
        let name = event.at(NAME);
        if let (Some(expected), true) = (expected_name, len > 0) {
            assert!(name.holds(expected.as_bytes()) && name.at(expected.len()).load() == 0);
            for i in expected.len() + 1..len {
                assert_eq!(name.at(i).load(), 0);
            }
        }

        let shown = Name { bytes: name, len };
        let none = if len > 0 { "" } else { "(none)" };
        print(
            out,
            format_args!(
                "Event {}: wd={}, mask=0x{:x}, len={}, name='{}{}', size={} (aligned: {})\n",
                event_count,
                event.field::<i32>(WD).load(),
                event.field::<u32>(MASK).load(),
                len,
                shown,
                none,
                event_size,
                if event_size % INOTIFY_EVENT_SIZE == 0 {
                    "yes"
                } else {
                    "no"
                }
            ),
        );

        // Move to the next event.
        offset += event_size;
        event_count += 1;

        // The next event is aligned.
        assert!(offset >= total_read || offset % INOTIFY_EVENT_SIZE == 0);
    }

    // Cleanup.
    syscall(CLOSE, &[ifd]);
    for file in TEST_FILES {
        syscall(UNLINK, &[m.str(file)]);
    }
    syscall(RMDIR, &[m.str(DIR)]);

    print(
        out,
        format_args!("\nAll alignment tests passed! Processed {event_count} events.\n"),
    );
    print(out, "Summary:\n");
    print(out, "  - FIONREAD matched actual read size: \u{2713}\n");
    print(out, "  - All events aligned to 16 bytes: \u{2713}\n");
    print(out, "  - All len fields correct (padded): \u{2713}\n");
    print(out, "  - All padding bytes are zero: \u{2713}\n");
    print(out, "  - Event offsets are aligned: \u{2713}\n");

    exit_group(0)
}
