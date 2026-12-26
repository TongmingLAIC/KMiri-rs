//! Asterinas, `fs/mount/mount_api.c`: the mount API of `fsopen`, `fsconfig`,
//! `fsmount` and `move_mount`. Bad filesystem names are refused; a `tmpfs` is
//! configured, created, mounted detached and reconfigured; the `mnt_id` and
//! `ino` of its `fdinfo` are those of `statx`; a context whose creation failed
//! takes no more commands; and `move_mount` moves mounts from a path or, with
//! `MOVE_MOUNT_F_EMPTY_PATH`, from a detached mount.
//! From `fs/mount/mount_api.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const FCNTL: usize = 72;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const OPENAT: usize = 257;
const UNSHARE: usize = 272;
const STATX: usize = 332;
const MOVE_MOUNT: usize = 429;
const FSOPEN: usize = 430;
const FSCONFIG: usize = 431;
const FSMOUNT: usize = 432;

// The flags of the calls (`linux/mount.h`, `fcntl.h`, `sched.h`,
// `linux/stat.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_PATH: isize = 0o10000000;
const F_GETFL: usize = 3;
const AT_EMPTY_PATH: usize = 0x1000;
const CLONE_NEWNS: usize = 0x2_0000;
const FSOPEN_CLOEXEC: usize = 1;
const FSMOUNT_CLOEXEC: usize = 1;
const FSCONFIG_SET_FLAG: usize = 0;
const FSCONFIG_SET_STRING: usize = 1;
const FSCONFIG_CMD_CREATE: usize = 6;
const FSCONFIG_CMD_RECONFIGURE: usize = 7;
const MOVE_MOUNT_F_EMPTY_PATH: usize = 4;
const STATX_INO: u32 = 0x100;
const STATX_MNT_ID: u32 = 0x1000;

// Errors.
const ENOENT: isize = 2;
const EFAULT: isize = 14;
const EBUSY: isize = 16;
const EEXIST: isize = 17;
const ENODEV: isize = 19;
const EINVAL: isize = 22;

/// `struct statx`: 256 bytes, with `stx_mask` at 0, `stx_ino` at 32 and
/// `stx_mnt_id` at 144.
const STATX_SIZE: usize = 256;
const STX_MASK: usize = 0;
const STX_INO: usize = 32;
const STX_MNT_ID: usize = 144;

/// `struct stat` of the x86-64 ABI, and the buffer that the C library reads a
/// stream of `/proc` into.
const STAT_SIZE: usize = 144;
const STREAM_BUFFER: usize = 1024;

/// `ensure_dir`: `mkdir(path, 0755)`, which may find the directory there.
fn ensure_dir(path: usize) {
    let r = syscall(MKDIR, &[path, 0o755]);
    assert!(r == 0 || r == -EEXIST);
}

/// `fsopen(name, flags)`.
fn fsopen(m: &mut User, name: &str, flags: usize) -> isize {
    syscall(FSOPEN, &[m.str(name), flags])
}

/// `fsconfig(fd, FSCONFIG_SET_STRING, key, value, 0)`.
fn set_string(m: &mut User, fd: usize, key: &str, value: &str) -> isize {
    let key = m.str(key);
    let value = m.str(value);
    syscall(FSCONFIG, &[fd, FSCONFIG_SET_STRING, key, value, 0])
}

/// `fsconfig(fd, FSCONFIG_SET_FLAG, key, NULL, 0)`.
fn set_flag(m: &mut User, fd: usize, key: &str) -> isize {
    syscall(FSCONFIG, &[fd, FSCONFIG_SET_FLAG, m.str(key), 0, 0])
}

/// `fsconfig(fd, cmd, NULL, NULL, 0)`: a command of the context.
fn command(fd: usize, cmd: usize) -> isize {
    syscall(FSCONFIG, &[fd, cmd, 0, 0, 0])
}

/// `close(fd)`, which must succeed.
fn close(fd: usize) {
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `create_detached_tmpfs`: a `tmpfs` that is not mounted anywhere.
fn create_detached_tmpfs(m: &mut User) -> usize {
    let fs_fd = ok(fsopen(m, "tmpfs", 0));
    assert!(command(fs_fd, FSCONFIG_CMD_CREATE) >= 0);
    let mount_fd = ok(syscall(FSMOUNT, &[fs_fd, 0, 0]));
    assert!(syscall(CLOSE, &[fs_fd]) >= 0);
    mount_fd
}

/// `fsopen_invalid_fsname`.
fn fsopen_invalid_fsname(m: &mut User) {
    assert_eq!(fsopen(m, "invalid_fs_name", 0), -ENODEV);
    assert_eq!(fsopen(m, "", 0), -ENODEV);
}

/// `fsopen_null_fsname`.
fn fsopen_null_fsname() {
    assert_eq!(syscall(FSOPEN, &[0, 0]), -EFAULT);
}

/// `fsopen_tmpfs` and `fsopen_cloexec`, which differ in the flags alone.
fn fsopen_tmpfs(m: &mut User, flags: usize) {
    let fd = ok(fsopen(m, "tmpfs", flags));
    close(fd);
}

/// `fsconfig_and_fsmount`.
fn fsconfig_and_fsmount(m: &mut User) {
    let fs_fd = ok(fsopen(m, "tmpfs", 0));
    assert_eq!(set_string(m, fs_fd, "source", "test_source"), 0);
    assert_eq!(command(fs_fd, FSCONFIG_CMD_CREATE), 0);
    let mount_fd = ok(syscall(FSMOUNT, &[fs_fd, FSMOUNT_CLOEXEC, 0]));
    assert_eq!(syscall(FCNTL, &[mount_fd, F_GETFL]), O_PATH);
    close(mount_fd);
    close(fs_fd);
}

/// The text of a stream, read by the conversions of `fscanf`.
struct Scanner {
    text: UPtr<u8>,
    len: usize,
    at: usize,
}

impl Scanner {
    fn peek(&self) -> Option<u8> {
        (self.at < self.len).then(|| self.text.at(self.at).load())
    }

    /// White space in the format matches any amount of it.
    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n')) {
            self.at += 1;
        }
    }

    /// The literal characters of the format, then white space.
    fn literal(&mut self, literal: &str) -> bool {
        for &byte in literal.as_bytes() {
            if self.peek() != Some(byte) {
                return false;
            }
            self.at += 1;
        }
        self.skip_space();
        true
    }

    /// `%u` and `%llu` (`last` is `9`), or `%o` (`last` is `7`) whose value is
    /// dropped, then white space.
    fn number(&mut self, last: u8) -> Option<u64> {
        let mut value = None;
        while let Some(byte) = self.peek().filter(|byte| (b'0'..=last).contains(byte)) {
            value = Some(value.unwrap_or(0) * 10 + u64::from(byte - b'0'));
            self.at += 1;
        }
        self.skip_space();
        value
    }
}

/// `fscanf(info, "pos:\t%*u\nflags:\t%*o\nmnt_id:\t%llu\nino:\t%llu", ..)`:
/// the number of values that it assigns, and the values.
fn scan_fdinfo(mut s: Scanner) -> (usize, u64, u64) {
    let header = s.literal("pos:")
        && s.number(b'9').is_some()
        && s.literal("flags:")
        && s.number(b'7').is_some()
        && s.literal("mnt_id:");
    let Some(mnt_id) = header.then(|| s.number(b'9')).flatten() else {
        return (0, 0, 0);
    };
    let Some(ino) = s.literal("ino:").then(|| s.number(b'9')).flatten() else {
        return (1, mnt_id, 0);
    };
    (2, mnt_id, ino)
}

/// `fsmount_fdinfo_matches_statx`.
fn fsmount_fdinfo_matches_statx(m: &mut User) {
    let fs_fd = ok(fsopen(m, "tmpfs", 0));
    assert_eq!(command(fs_fd, FSCONFIG_CMD_CREATE), 0);
    let mount_fd = ok(syscall(FSMOUNT, &[fs_fd, 0, 0]));
    close(fs_fd);

    let stx = m.room::<u8>(STATX_SIZE);
    let empty = m.str("");
    assert_eq!(
        syscall(
            STATX,
            &[
                mount_fd,
                empty,
                AT_EMPTY_PATH,
                (STATX_INO | STATX_MNT_ID) as usize,
                stx.0
            ]
        ),
        0
    );
    assert_eq!(
        stx.field::<u32>(STX_MASK).load() & (STATX_INO | STATX_MNT_ID),
        STATX_INO | STATX_MNT_ID
    );

    let path = m.room::<u8>(64);
    let len = put_text(path, format_args!("/proc/self/fdinfo/{mount_fd}"));
    path.at(len).store(0);
    assert!(len > 0 && len < 64);

    // `fopen`, and the `fstat` and `read` with which `fscanf` fills the
    // buffer of the stream.
    let info = ok(syscall(OPENAT, &[AT_FDCWD as usize, path.0, O_RDONLY, 0]));
    let st = m.room::<u8>(STAT_SIZE);
    syscall(FSTAT, &[info, st.0]);
    let text = m.room::<u8>(STREAM_BUFFER);
    let read = syscall(READ, &[info, text.0, STREAM_BUFFER]);
    let (assigned, mnt_id, ino) = scan_fdinfo(Scanner {
        text,
        len: read.max(0) as usize,
        at: 0,
    });
    assert_eq!(assigned, 2);
    assert_eq!(mnt_id, stx.field::<u64>(STX_MNT_ID).load());
    assert_eq!(ino, stx.field::<u64>(STX_INO).load());
    close(info);

    close(mount_fd);
}

/// `fsconfig_reconfigures_after_fsmount`.
fn fsconfig_reconfigures_after_fsmount(m: &mut User) {
    let fs_fd = ok(fsopen(m, "tmpfs", FSOPEN_CLOEXEC));

    assert_eq!(command(fs_fd, FSCONFIG_CMD_RECONFIGURE), -EBUSY);
    assert_eq!(set_string(m, fs_fd, "nr_inodes", "1024"), 0);
    assert_eq!(command(fs_fd, FSCONFIG_CMD_CREATE), 0);
    assert_eq!(set_string(m, fs_fd, "size", "1048576"), -EBUSY);

    let mount_fd = ok(syscall(FSMOUNT, &[fs_fd, FSMOUNT_CLOEXEC, 0]));
    assert_eq!(syscall(FSMOUNT, &[fs_fd, FSMOUNT_CLOEXEC, 0]), -EBUSY);

    assert_eq!(set_string(m, fs_fd, "size", "1048576"), 0);
    assert_eq!(command(fs_fd, FSCONFIG_CMD_RECONFIGURE), 0);
    assert_eq!(set_flag(m, fs_fd, "ro"), 0);
    assert_eq!(command(fs_fd, FSCONFIG_CMD_RECONFIGURE), 0);

    close(mount_fd);
    close(fs_fd);
}

/// `fsconfig_rejects_operations_after_creation_failure`.
fn fsconfig_rejects_operations_after_creation_failure(m: &mut User) {
    let fs_fd = ok(fsopen(m, "ext2", FSOPEN_CLOEXEC));

    assert_eq!(command(fs_fd, FSCONFIG_CMD_CREATE), -EINVAL);
    assert_eq!(set_flag(m, fs_fd, "ro"), -EBUSY);

    close(fs_fd);
}

/// `mount("tmpfs", path, "tmpfs", 0, NULL)`; the two equal literals are one
/// string.
fn mount_tmpfs(m: &mut User, path: usize) {
    let tmpfs = m.str("tmpfs");
    assert_eq!(syscall(MOUNT, &[tmpfs, path, tmpfs, 0, 0]), 0);
}

/// `move_mount_flags_zero_nonempty_from_path` and, with
/// `MOVE_MOUNT_F_EMPTY_PATH`, `move_mount_empty_path_nonempty_from_path`: a
/// mount is moved from a path to another.
fn move_mount_nonempty_from_path(m: &mut User, src: &str, dst: &str, flags: usize) {
    let src = m.str(src);
    let dst = m.str(dst);

    assert_eq!(syscall(UNSHARE, &[CLONE_NEWNS]), 0);
    ensure_dir(src);
    ensure_dir(dst);
    mount_tmpfs(m, src);

    assert_eq!(
        syscall(
            MOVE_MOUNT,
            &[AT_FDCWD as usize, src, AT_FDCWD as usize, dst, flags]
        ),
        0
    );

    assert_eq!(syscall(UMOUNT2, &[dst, 0]), 0);
    assert_eq!(syscall(RMDIR, &[src]), 0);
    assert_eq!(syscall(RMDIR, &[dst]), 0);
}

/// `move_mount(mount_fd, "", AT_FDCWD, dst, flags)`.
fn move_detached(m: &mut User, mount_fd: usize, dst: usize, flags: usize) -> isize {
    let empty = m.str("");
    syscall(
        MOVE_MOUNT,
        &[mount_fd, empty, AT_FDCWD as usize, dst, flags],
    )
}

/// `move_mount_flags_zero_empty_from_path`: the empty path needs the flag.
fn move_mount_flags_zero_empty_from_path(m: &mut User) {
    let dst = m.str("/tmp/move_mount_empty_without_flag_dst");

    assert_eq!(syscall(UNSHARE, &[CLONE_NEWNS]), 0);
    ensure_dir(dst);
    let mount_fd = create_detached_tmpfs(m);

    assert_eq!(move_detached(m, mount_fd, dst, 0), -ENOENT);

    close(mount_fd);
    assert_eq!(syscall(RMDIR, &[dst]), 0);
}

/// `move_mount_empty_path_detached_mount`.
fn move_mount_empty_path_detached_mount(m: &mut User) {
    let dst = m.str("/tmp/move_mount_empty_detached_dst");

    assert_eq!(syscall(UNSHARE, &[CLONE_NEWNS]), 0);
    ensure_dir(dst);
    let mount_fd = create_detached_tmpfs(m);

    assert_eq!(move_detached(m, mount_fd, dst, MOVE_MOUNT_F_EMPTY_PATH), 0);

    close(mount_fd);
    assert_eq!(syscall(UMOUNT2, &[dst, 0]), 0);
    assert_eq!(syscall(RMDIR, &[dst]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);

    fsopen_invalid_fsname(&mut m);
    fsopen_null_fsname();
    fsopen_tmpfs(&mut m, 0);
    fsopen_tmpfs(&mut m, FSOPEN_CLOEXEC);
    fsconfig_and_fsmount(&mut m);
    fsmount_fdinfo_matches_statx(&mut m);
    fsconfig_reconfigures_after_fsmount(&mut m);
    fsconfig_rejects_operations_after_creation_failure(&mut m);
    move_mount_nonempty_from_path(
        &mut m,
        "/tmp/move_mount_flags_zero_src",
        "/tmp/move_mount_flags_zero_dst",
        0,
    );
    move_mount_flags_zero_empty_from_path(&mut m);
    move_mount_empty_path_detached_mount(&mut m);
    move_mount_nonempty_from_path(
        &mut m,
        "/tmp/move_mount_empty_flag_src",
        "/tmp/move_mount_empty_flag_dst",
        MOVE_MOUNT_F_EMPTY_PATH,
    );

    exit_group(0)
}
