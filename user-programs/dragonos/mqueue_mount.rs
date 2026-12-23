//! DragonOS, `mqueue_mount.cc`: mounting `mqueue` on a directory of `/tmp`
//! creates the POSIX message queue filesystem there. The mount point is a
//! directory whose mode is `01777`, and `umount` takes it down again.
//! From `mqueue_mount.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const GETPID: usize = 39;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const NEWFSTATAT: usize = 262;

const AT_FDCWD: isize = -100;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at offset 24.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;

const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;
/// The `07777` that the test masks `st_mode` with, and the `01777` it expects.
const MODE_MASK: u32 = 0o7777;
const MQUEUE_MODE: u32 = 0o1777;

/// `char root[128]`.
const ROOT_CAP: usize = 128;

/// `ensure_dir`: whether `path` is a directory, made one if it is missing.
fn ensure_dir(m: &mut User, path: usize) -> isize {
    let st = m.room::<u8>(STAT_SIZE);
    if syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, st.0, 0]) == 0 {
        let mode = st.field::<u32>(ST_MODE).load();
        return if mode & S_IFMT == S_IFDIR { 0 } else { -1 };
    }
    syscall(MKDIR, &[path, 0o755])
}

/// `snprintf(root, sizeof(root), "/tmp/mqueue_mount_%d", getpid())`.
fn put_mount_path(root: UPtr<u8>, pid: usize) {
    const PREFIX: &[u8] = b"/tmp/mqueue_mount_";
    for i in 0..PREFIX.len() {
        root.at(i).store(PREFIX[i]);
    }
    let mut digits = [0u8; 20];
    let mut count = 0;
    let mut value = pid;
    loop {
        digits[count] = b'0' + (value % 10) as u8;
        count += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    let mut at = PREFIX.len();
    while count > 0 {
        count -= 1;
        root.at(at).store(digits[count]);
        at += 1;
    }
    root.at(at).store(0);
}

/// `MqueueMount.MountCreatesMqueueFilesystem`.
fn mount_creates_mqueue_filesystem(m: &mut User) {
    let root = m.room::<u8>(ROOT_CAP);
    let pid = syscall(GETPID, &[]) as usize;
    put_mount_path(root, pid);

    let tmp = m.str("/tmp");
    assert_eq!(ensure_dir(m, tmp), 0);
    assert_eq!(syscall(MKDIR, &[root.0, 0o755]), 0);

    // The two equal literals of the C are one string in its binary, so the
    // source and the filesystem type are both `mqueue`.
    let mqueue = m.str("mqueue");
    let mounted = syscall(MOUNT, &[mqueue, root.0, mqueue, 0, 0]);
    if mounted != 0 {
        // The test removes the directory before it reports the failure.
        syscall(RMDIR, &[root.0]);
        assert_eq!(mounted, 0, "mount mqueue failed: errno={}", -mounted);
    }

    let st = m.room::<u8>(STAT_SIZE);
    assert_eq!(
        syscall(NEWFSTATAT, &[AT_FDCWD as usize, root.0, st.0, 0]),
        0
    );
    let mode = st.field::<u32>(ST_MODE).load();
    assert_eq!(mode & S_IFMT, S_IFDIR);
    assert_eq!(mode & MODE_MASK, MQUEUE_MODE);

    assert_eq!(syscall(UMOUNT2, &[root.0, 0]), 0);
    assert_eq!(syscall(RMDIR, &[root.0]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    mount_creates_mqueue_filesystem(&mut m);
    exit_group(0)
}
