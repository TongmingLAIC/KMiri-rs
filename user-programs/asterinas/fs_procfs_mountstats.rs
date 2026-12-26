//! Asterinas, `fs/procfs/mountstats.c`: `/proc/self/mountstats` has a line
//! that names the mount of `/proc` and its file system type, `proc`. The file
//! is read once, into a zeroed buffer of 4096 bytes of which `read` gets one
//! byte less, so that the string ends in a 0, and `strstr` looks for the line
//! in it.
//! From `fs/procfs/mountstats.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// The system calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const OPENAT: usize = 257;

// The flags of `open`.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;

/// `char buf[4096]` of the test; `read` gets one byte less, so that what it
/// reads is a string that ends in a 0.
const BUF_LEN: usize = 4096;
const READ_LEN: usize = BUF_LEN - 1;

/// The line of the mount of `/proc`, as `strstr` looks for it.
const PROC_MOUNT: &[u8] = b"mounted on /proc with fstype proc";

/// `strstr(p, needle)`: whether `needle` lies in the string at `p`, which ends
/// at its first 0.
fn contains(p: UPtr<u8>, needle: &[u8]) -> bool {
    let mut at = 0;
    while at < BUF_LEN && p.at(at).load() != 0 {
        if at + needle.len() <= BUF_LEN && p.at(at).holds(needle) {
            return true;
        }
        at += 1;
    }
    false
}

/// `test_mountstats_contains_proc_mount`.
fn mountstats_contains_proc_mount(m: &mut User) {
    let path = m.str("/proc/self/mountstats");
    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY]));

    // Zeroed, as `char buf[4096] = { 0 }` is.
    let buf = m.room::<u8>(BUF_LEN);
    let bytes_read = syscall(READ, &[fd, buf.0, READ_LEN]);
    assert!(
        bytes_read >= 0,
        "read /proc/self/mountstats failed: errno={}",
        -bytes_read
    );

    assert!(
        contains(buf, PROC_MOUNT),
        "the mount of /proc is not in the mountstats"
    );
    assert!(bytes_read > 0);

    let closed = syscall(CLOSE, &[fd]);
    assert_eq!(
        closed, 0,
        "close /proc/self/mountstats failed: errno={}",
        -closed
    );
}

pub fn main() {
    let mut m = User::new(0x8000);
    mountstats_contains_proc_mount(&mut m);
    exit_group(0)
}
