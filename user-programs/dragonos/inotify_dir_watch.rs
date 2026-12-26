//! DragonOS, `inotify_dir_watch.cc`: a watch on a directory delivers
//! `IN_CREATE` and the content events `IN_MODIFY` and `IN_CLOSE_WRITE` of its
//! children, with the child's name (it also asks for `IN_OPEN`, `IN_ACCESS` and
//! `IN_CLOSE_NOWRITE`, which are printed and not checked); a watch on a file
//! itself delivers its `IN_MODIFY`.
//! From `inotify_dir_watch.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const INOTIFY_ADD_WATCH: usize = 254;
const INOTIFY_RM_WATCH: usize = 255;
const OPENAT: usize = 257;
const INOTIFY_INIT1: usize = 294;

const AT_FDCWD: isize = -100;

// The flags of `open`, and those of `inotify_init1`.
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_TRUNC: usize = 0x200;
const IN_CLOEXEC: usize = 0x80000;
const IN_NONBLOCK: usize = 0x800;

// The events that a watch asks for (`sys/inotify.h`).
const IN_ACCESS: u32 = 0x1;
const IN_MODIFY: u32 = 0x2;
const IN_CLOSE_WRITE: u32 = 0x8;
const IN_CLOSE_NOWRITE: u32 = 0x10;
const IN_OPEN: u32 = 0x20;
const IN_CREATE: u32 = 0x100;

/// `struct inotify_event` of the x86-64 ABI: 16 bytes, with `mask` at 4,
/// `len` at 12, and `name` at 16.
const INOTIFY_EVENT_SIZE: usize = 16;
const IE_MASK: usize = 4;
const IE_LEN: usize = 12;
const IE_NAME: usize = 16;

/// `char buf[4096]` of `drain_events`.
const READ_BUF: usize = 4096;
/// `char rb[16]` of `exercise_child`.
const FILE_BUF: usize = 16;
/// The line that the test's `printf` makes, at most 256 bytes.
const LINE_CAP: usize = 256;

/// Room for the events of a 4096-byte read: 256 events of 16 bytes at least.
const EVENT_CAP: usize = 256;
/// A name of an event, `e->len` bytes of it, with its final 0.
const NAME_CAP: usize = 64;

/// The directory of the first test, its child, and the file of the second.
const DIR: &str = "/tmp/dunitest_inotify_dir";
const CHILD: &str = "f";
const SELF: &str = "/tmp/dunitest_inotify_self";

/// One event that `drain_events` gathers: its mask and its name, copied out
/// of the read buffer.
#[derive(Clone, Copy)]
struct Ev {
    mask: u32,
    name: [u8; NAME_CAP],
    name_len: usize,
}

impl Ev {
    const EMPTY: Self = Self {
        mask: 0,
        name: [0; NAME_CAP],
        name_len: 0,
    };
}

/// `std::string path = dir + "/" + base`, as a C string in user memory.
fn child_path(m: &mut User, dir: &str, base: &str) -> usize {
    let path = m.room::<u8>(dir.len() + 1 + base.len() + 1);
    let mut at = 0;
    for &byte in dir.as_bytes() {
        path.at(at).store(byte);
        at += 1;
    }
    path.at(at).store(b'/');
    at += 1;
    for &byte in base.as_bytes() {
        path.at(at).store(byte);
        at += 1;
    }
    path.at(at).store(0);
    path.0
}

/// `drain_events`: read the queued events of `ifd` until the nonblocking
/// descriptor is empty, copying them into `evs`; returns how many there are.
fn drain_events(m: &mut User, ifd: usize, evs: &mut [Ev; EVENT_CAP]) -> usize {
    let buf = m.room::<u8>(READ_BUF);
    let mut count = 0;
    loop {
        let n = syscall(READ, &[ifd, buf.0, READ_BUF]);
        if n <= 0 {
            break;
        }
        let n = n as usize;
        let mut at = 0;
        while at + INOTIFY_EVENT_SIZE <= n {
            let event = buf.at(at);
            let mask = event.field::<u32>(IE_MASK).load();
            let len = event.field::<u32>(IE_LEN).load() as usize;
            if count < EVENT_CAP {
                let mut name_len = 0;
                while name_len < len && name_len < NAME_CAP {
                    let byte = event.at(IE_NAME + name_len).load();
                    if byte == 0 {
                        break;
                    }
                    evs[count].name[name_len] = byte;
                    name_len += 1;
                }
                evs[count].mask = mask;
                evs[count].name_len = name_len;
                count += 1;
            }
            at += INOTIFY_EVENT_SIZE + len;
        }
    }
    count
}

/// `saw`: whether an event of `evs` has `bit` in its mask and `name` as its
/// name.
fn saw(evs: &[Ev], bit: u32, name: &[u8]) -> bool {
    evs.iter()
        .any(|e| e.mask & bit != 0 && &e.name[..e.name_len] == name)
}

/// `exercise_child`: create, write and close a file `base` of `dir`, then
/// open, read and close it.
fn exercise_child(m: &mut User, dir: &str, base: &str) {
    let path = child_path(m, dir, base);
    let fd = syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_WRONLY | O_CREAT | O_TRUNC, 0o644],
    );
    assert!(fd >= 0, "open create: errno={}", -fd);
    let fd = fd as usize;
    let hello = m.bytes(b"hello\n");
    assert_eq!(syscall(WRITE, &[fd, hello.0, 6]), 6);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    let rfd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    assert!(rfd >= 0, "open read: errno={}", -rfd);
    let rfd = rfd as usize;
    let rb = m.room::<u8>(FILE_BUF);
    let n = syscall(READ, &[rfd, rb.0, FILE_BUF]);
    assert!(n >= 0, "read: errno={}", -n);
    assert_eq!(syscall(CLOSE, &[rfd]), 0);
}

/// `InotifyDirWatch.ChildContentEventsReachDirWatch`.
fn child_content_events_reach_dir_watch(m: &mut User) {
    let dir = m.str(DIR);
    syscall(MKDIR, &[dir, 0o777]);

    let ifd = syscall(INOTIFY_INIT1, &[IN_NONBLOCK | IN_CLOEXEC]);
    assert!(ifd >= 0, "inotify_init1: errno={}", -ifd);
    let ifd = ifd as usize;

    let mask =
        (IN_CREATE | IN_MODIFY | IN_ACCESS | IN_OPEN | IN_CLOSE_WRITE | IN_CLOSE_NOWRITE) as usize;
    let wd = syscall(INOTIFY_ADD_WATCH, &[ifd, dir, mask]);
    assert!(wd >= 0, "inotify_add_watch: errno={}", -wd);

    exercise_child(m, DIR, CHILD);
    let mut evs = [Ev::EMPTY; EVENT_CAP];
    let count = drain_events(m, ifd, &mut evs);

    // Diagnostic: print what we actually saw.
    let out = m.room::<u8>(LINE_CAP);
    for e in &evs[..count] {
        let name = core::str::from_utf8(&e.name[..e.name_len]).unwrap_or("");
        print(
            out,
            format_args!("  saw mask=0x{:x} name=\"{}\"\n", e.mask, name),
        );
    }

    assert!(
        saw(&evs[..count], IN_CREATE, CHILD.as_bytes()),
        "dir watch missed child IN_CREATE"
    );
    assert!(
        saw(&evs[..count], IN_MODIFY, CHILD.as_bytes()),
        "dir watch missed child IN_MODIFY (issue B regression)"
    );
    assert!(
        saw(&evs[..count], IN_CLOSE_WRITE, CHILD.as_bytes()),
        "dir watch missed child IN_CLOSE_WRITE"
    );

    syscall(INOTIFY_RM_WATCH, &[ifd, wd as usize]);
    syscall(CLOSE, &[ifd]);
    syscall(UNLINK, &[child_path(m, DIR, CHILD)]);
    syscall(RMDIR, &[dir]);
}

/// `InotifySelfWatch.ModifyReachesFileWatch`.
fn modify_reaches_file_watch(m: &mut User) {
    let path = m.str(SELF);
    let fd = syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_TRUNC, 0o644],
    );
    assert!(fd >= 0);
    let fd = fd as usize;

    let ifd = syscall(INOTIFY_INIT1, &[IN_NONBLOCK | IN_CLOEXEC]);
    assert!(ifd >= 0);
    let ifd = ifd as usize;

    let wd = syscall(INOTIFY_ADD_WATCH, &[ifd, path, IN_MODIFY as usize]);
    assert!(wd >= 0);

    let x = m.bytes(b"x");
    assert_eq!(syscall(WRITE, &[fd, x.0, 1]), 1);

    let mut evs = [Ev::EMPTY; EVENT_CAP];
    let count = drain_events(m, ifd, &mut evs);

    let mut got = false;
    for e in &evs[..count] {
        if e.mask & IN_MODIFY != 0 {
            got = true;
        }
    }
    assert!(got, "self watch missed IN_MODIFY");

    syscall(INOTIFY_RM_WATCH, &[ifd, wd as usize]);
    syscall(CLOSE, &[ifd]);
    syscall(CLOSE, &[fd]);
    syscall(UNLINK, &[path]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    child_content_events_reach_dir_watch(&mut m);
    modify_reaches_file_watch(&mut m);
    exit_group(0)
}
