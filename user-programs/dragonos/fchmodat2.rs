//! DragonOS, `fchmodat2.cc`: `fchmodat2` changes the mode of the file that a
//! path names, and of the file that a descriptor is open on when the path is
//! empty and `AT_EMPTY_PATH` is set, which an `O_PATH` descriptor may be. The
//! mode is cut to the permission bits, `AT_SYMLINK_NOFOLLOW` on a symlink is
//! `EOPNOTSUPP` and leaves the target alone, an unlinked fifo stays reachable
//! through its descriptor, a read-only mount is `EROFS` for both forms, and
//! `chmod`, `fchmod` and `fchmodat` still work.
//! From `fchmodat2.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const SYMLINK: usize = 88;
const CHMOD: usize = 90;
const FCHMOD: usize = 91;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const OPENAT: usize = 257;
const MKNODAT: usize = 259;
const NEWFSTATAT: usize = 262;
const FCHMODAT: usize = 268;
const UNSHARE: usize = 272;
const FCHMODAT2: usize = 452;

// Errors.
const ENOENT: isize = 2;
const EBADF: isize = 9;
const EFAULT: isize = 14;
const EINVAL: isize = 22;
const EROFS: isize = 30;
const EOPNOTSUPP: isize = 95;

// The flags of the calls (`fcntl.h`, `sys/mount.h`, `sched.h`).
const AT_FDCWD: isize = -100;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;
const AT_EMPTY_PATH: usize = 0x1000;
const O_RDONLY: usize = 0;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_NONBLOCK: usize = 0x800;
const O_DIRECTORY: usize = 0x10000;
const O_NOFOLLOW: usize = 0x2_0000;
const O_PATH: usize = 0x200000;
const MS_RDONLY: usize = 0x1;
const MS_REMOUNT: usize = 0x20;
const MS_REC: usize = 0x4000;
const MS_PRIVATE: usize = 0x40000;
const CLONE_NEWNS: usize = 0x20000;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at offset 24.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;

/// The type bits of `st_mode`, and the two types that the test looks for.
const S_IFMT: u32 = 0o170_000;
const S_IFIFO: u32 = 0o10_000;
const S_IFREG: u32 = 0o100_000;

/// The directory of the fixture: `mkdtemp("/tmp/fchmodat2-XXXXXX")`, whose
/// `XXXXXX` is `AAAAAA`.
const DIR: &[u8] = b"/tmp/fchmodat2-AAAAAA";

/// Room for `DIR` and the longest name under it, `/mnt/file`.
const PATH_CAP: usize = 64;

/// `Fchmodat2(dirfd, path, mode, flags)`, the system call of the test.
fn fchmodat2(dirfd: isize, path: usize, mode: usize, flags: usize) -> isize {
    syscall(FCHMODAT2, &[dirfd as usize, path, mode, flags])
}

/// `Mode(path, follow)`: the `st_mode` of `path`, with `stat` or with `lstat`.
fn mode(m: &mut User, path: usize, follow: bool) -> u32 {
    let st = m.room::<u8>(STAT_SIZE);
    let flags = if follow { 0 } else { AT_SYMLINK_NOFOLLOW };
    assert_eq!(
        syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, st.0, flags]),
        0
    );
    st.field::<u32>(ST_MODE).load()
}

/// `dir_ + tail`, as a C string at `dst`.
fn put_path(dst: UPtr<u8>, tail: &[u8]) {
    let mut at = 0;
    for &byte in DIR {
        dst.at(at).store(byte);
        at += 1;
    }
    for &byte in tail {
        dst.at(at).store(byte);
        at += 1;
    }
    dst.at(at).store(0);
}

/// The fixture of the C: `SetUp` makes a directory in `/tmp` with a file and a
/// symlink to it, and opens the directory; `TearDown` removes all of it.
struct Fixture {
    dir: UPtr<u8>,
    file: UPtr<u8>,
    link: UPtr<u8>,
    fifo: UPtr<u8>,
    /// The `"file"` that the paths relative to `dirfd_` name, and the target
    /// of the link.
    file_name: usize,
    /// The `"link"` relative to `dirfd_`.
    link_name: usize,
    dirfd: usize,
}

/// `SetUp`.
fn set_up(m: &mut User) -> Fixture {
    let dir = m.room::<u8>(PATH_CAP);
    put_path(dir, b"");
    let made = syscall(MKDIR, &[dir.0, 0o700]);
    assert_eq!(made, 0, "mkdtemp failed: errno={}", -made);

    let file = m.room::<u8>(PATH_CAP);
    put_path(file, b"/file");
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, file.0, O_RDWR | O_CREAT | O_EXCL, 0o644],
    ));
    assert_eq!(syscall(CLOSE, &[fd]), 0);

    let link = m.room::<u8>(PATH_CAP);
    put_path(link, b"/link");
    let file_name = m.str("file");
    let link_name = m.str("link");
    let made = syscall(SYMLINK, &[file_name, link.0]);
    assert_eq!(made, 0, "symlink failed: errno={}", -made);

    let fifo = m.room::<u8>(PATH_CAP);
    put_path(fifo, b"/fifo");

    let dirfd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, dir.0, O_PATH | O_DIRECTORY, 0],
    ));

    Fixture {
        dir,
        file,
        link,
        fifo,
        file_name,
        link_name,
        dirfd,
    }
}

/// `TearDown`: the descriptor, the fifo, the link, the file and the directory.
fn tear_down(f: &Fixture) {
    syscall(CLOSE, &[f.dirfd]);
    syscall(UNLINK, &[f.fifo.0]);
    syscall(UNLINK, &[f.link.0]);
    syscall(UNLINK, &[f.file.0]);
    syscall(RMDIR, &[f.dir.0]);
}

/// `Fchmodat2Test.PathAndDirfdPreserveTypeAndTruncateMode`.
fn path_and_dirfd_preserve_type_and_truncate_mode(m: &mut User) {
    let f = set_up(m);
    let changed = fchmodat2(f.dirfd as isize, f.file_name, 0o600, 0);
    assert_eq!(changed, 0, "fchmodat2 failed: errno={}", -changed);
    assert_eq!(mode(m, f.file.0, true) & 0o777, 0o600);
    assert_eq!(mode(m, f.file.0, true) & S_IFMT, S_IFREG);

    // The kernel argument is umode_t: bits above 16 are truncated, and the
    // file type bits within 16 do not become permission bits.
    let changed = fchmodat2(-1, f.file.0, 0o100_000 | 0o640 | (1 << 20), 0);
    assert_eq!(changed, 0, "fchmodat2 failed: errno={}", -changed);
    assert_eq!(mode(m, f.file.0, true) & 0o777, 0o640);
    assert_eq!(mode(m, f.file.0, true) & S_IFMT, S_IFREG);

    assert_eq!(
        fchmodat2(f.dirfd as isize, f.file_name, 0o600, AT_SYMLINK_NOFOLLOW),
        0
    );
    assert_eq!(mode(m, f.file.0, true) & 0o777, 0o600);
    tear_down(&f);
}

/// `Fchmodat2Test.EmptyPathTargetsFdNotCwdAndAllowsOPath`.
fn empty_path_targets_fd_not_cwd_and_allows_opath(m: &mut User) {
    let f = set_up(m);
    let empty = m.str("");
    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, f.file.0, O_PATH, 0]));
    let changed = fchmodat2(fd as isize, empty, 0o620, AT_EMPTY_PATH);
    assert_eq!(changed, 0, "fchmodat2 failed: errno={}", -changed);
    assert_eq!(mode(m, f.file.0, true) & 0o777, 0o620);

    assert_eq!(syscall(FCHMOD, &[fd, 0o600]), -EBADF);
    assert_eq!(syscall(CLOSE, &[fd]), 0);

    let dot = m.str(".");
    let cwd_mode = mode(m, dot, true) & 0o7777;
    let changed = fchmodat2(AT_FDCWD, empty, cwd_mode as usize, AT_EMPTY_PATH);
    assert_eq!(changed, 0, "fchmodat2 failed: errno={}", -changed);
    assert_eq!(mode(m, dot, true) & 0o7777, cwd_mode);
    assert_eq!(mode(m, f.file.0, true) & 0o777, 0o620);
    tear_down(&f);
}

/// `Fchmodat2Test.NoFollowRejectsSymlinkWithoutChangingTarget`.
fn no_follow_rejects_symlink_without_changing_target(m: &mut User) {
    let f = set_up(m);
    let changed = fchmodat2(f.dirfd as isize, f.link_name, 0o640, 0);
    assert_eq!(changed, 0, "fchmodat2 failed: errno={}", -changed);
    assert_eq!(mode(m, f.file.0, true) & 0o777, 0o640);

    assert_eq!(
        fchmodat2(f.dirfd as isize, f.link_name, 0o600, AT_SYMLINK_NOFOLLOW),
        -EOPNOTSUPP
    );
    assert_eq!(mode(m, f.file.0, true) & 0o777, 0o640);
    assert_eq!(mode(m, f.link.0, false) & 0o777, 0o777);

    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, f.link.0, O_PATH | O_NOFOLLOW, 0],
    ));
    let empty = m.str("");
    assert_eq!(
        fchmodat2(fd as isize, empty, 0o600, AT_EMPTY_PATH),
        -EOPNOTSUPP
    );
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(mode(m, f.file.0, true) & 0o777, 0o640);
    tear_down(&f);
}

/// `Fchmodat2Test.EmptyPathOnOpenFifoModifiesNamedInode`.
fn empty_path_on_open_fifo_modifies_named_inode(m: &mut User) {
    let f = set_up(m);
    let made = syscall(
        MKNODAT,
        &[AT_FDCWD as usize, f.fifo.0, (S_IFIFO | 0o600) as usize, 0],
    );
    assert_eq!(made, 0, "mkfifo failed: errno={}", -made);
    let empty = m.str("");
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, f.fifo.0, O_RDWR | O_NONBLOCK, 0],
    ));
    let changed = fchmodat2(fd as isize, empty, 0o640, AT_EMPTY_PATH);
    assert_eq!(changed, 0, "fchmodat2 failed: errno={}", -changed);
    assert_eq!(mode(m, f.fifo.0, true) & 0o777, 0o640);
    assert_eq!(mode(m, f.fifo.0, true) & S_IFMT, S_IFIFO);
    assert_eq!(syscall(CLOSE, &[fd]), 0);

    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, f.fifo.0, O_PATH, 0]));
    let changed = fchmodat2(fd as isize, empty, 0o620, AT_EMPTY_PATH);
    assert_eq!(changed, 0, "fchmodat2 failed: errno={}", -changed);
    assert_eq!(mode(m, f.fifo.0, true) & 0o777, 0o620);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    tear_down(&f);
}

/// `Fchmodat2Test.EmptyPathKeepsUnlinkedFifoPathInodeAlive`.
fn empty_path_keeps_unlinked_fifo_path_inode_alive(m: &mut User) {
    let f = set_up(m);
    let made = syscall(
        MKNODAT,
        &[AT_FDCWD as usize, f.fifo.0, (S_IFIFO | 0o600) as usize, 0],
    );
    assert_eq!(made, 0, "mkfifo failed: errno={}", -made);
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, f.fifo.0, O_RDWR | O_NONBLOCK, 0],
    ));
    assert_eq!(syscall(UNLINK, &[f.fifo.0]), 0);

    let empty = m.str("");
    let changed = fchmodat2(fd as isize, empty, 0o640, AT_EMPTY_PATH);
    assert_eq!(changed, 0, "fchmodat2 failed: errno={}", -changed);
    let st = m.room::<u8>(STAT_SIZE);
    let got = syscall(FSTAT, &[fd, st.0]);
    assert_eq!(got, 0, "fstat failed: errno={}", -got);
    let st_mode = st.field::<u32>(ST_MODE).load();
    assert_eq!(st_mode & S_IFMT, S_IFIFO);
    assert_eq!(st_mode & 0o777, 0o640);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    tear_down(&f);
}

/// `Fchmodat2Test.ErrorsAndLegacyEntryPoints`.
fn errors_and_legacy_entry_points(m: &mut User) {
    let f = set_up(m);
    let empty = m.str("");
    assert_eq!(fchmodat2(-1, empty, 0o600, 0), -ENOENT);
    assert_eq!(fchmodat2(-1, empty, 0o600, AT_EMPTY_PATH), -EBADF);
    assert_eq!(
        fchmodat2(f.dirfd as isize, f.file_name, 0o600, 0x8000_0000),
        -EINVAL
    );
    assert_eq!(fchmodat2(f.dirfd as isize, 1, 0o600, 0x8000_0000), -EINVAL);
    assert_eq!(fchmodat2(f.dirfd as isize, 1, 0o600, 0), -EFAULT);
    assert_eq!(
        fchmodat2(
            f.dirfd as isize,
            f.file_name,
            0o600,
            AT_EMPTY_PATH | AT_SYMLINK_NOFOLLOW | 0x4000
        ),
        -EINVAL
    );

    let changed = syscall(CHMOD, &[f.file.0, 0o600]);
    assert_eq!(changed, 0, "chmod failed: errno={}", -changed);
    let changed = syscall(FCHMODAT, &[f.dirfd, f.file_name, 0o640, 0]);
    assert_eq!(changed, 0, "fchmodat failed: errno={}", -changed);
    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, f.file.0, O_RDONLY, 0]));
    let changed = syscall(FCHMOD, &[fd, 0o600]);
    assert_eq!(changed, 0, "fchmod failed: errno={}", -changed);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(mode(m, f.file.0, true) & 0o777, 0o600);
    tear_down(&f);
}

/// `Fchmodat2Test.ReadonlyMountRejectsPathAndEmptyPath`.
fn readonly_mount_rejects_path_and_empty_path(m: &mut User) {
    let f = set_up(m);
    if syscall(UNSHARE, &[CLONE_NEWNS]) != 0 {
        // `GTEST_SKIP`; `TearDown` still runs.
        tear_down(&f);
        skip("there is no new mount namespace");
        return;
    }
    let root = m.str("/");
    let made = syscall(MOUNT, &[0, root, 0, MS_REC | MS_PRIVATE, 0]);
    assert_eq!(made, 0, "mount failed: errno={}", -made);

    let mountpoint = m.room::<u8>(PATH_CAP);
    put_path(mountpoint, b"/mnt");
    assert_eq!(syscall(MKDIR, &[mountpoint.0, 0o700]), 0);
    let tmpfs = m.str("tmpfs");
    let made = syscall(MOUNT, &[tmpfs, mountpoint.0, tmpfs, 0, 0]);
    assert_eq!(made, 0, "mount tmpfs failed: errno={}", -made);

    let mounted_file = m.room::<u8>(PATH_CAP);
    put_path(mounted_file, b"/mnt/file");
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, mounted_file.0, O_RDWR | O_CREAT, 0o600],
    ));
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, mounted_file.0, O_PATH, 0],
    ));

    let made = syscall(
        MOUNT,
        &[tmpfs, mountpoint.0, tmpfs, MS_REMOUNT | MS_RDONLY, 0],
    );
    assert_eq!(made, 0, "remount failed: errno={}", -made);
    assert_eq!(fchmodat2(-1, mounted_file.0, 0o644, 0), -EROFS);
    let empty = m.str("");
    assert_eq!(fchmodat2(fd as isize, empty, 0o644, AT_EMPTY_PATH), -EROFS);
    assert_eq!(mode(m, mounted_file.0, true) & 0o777, 0o600);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    let unmounted = syscall(UMOUNT2, &[mountpoint.0, 0]);
    assert_eq!(unmounted, 0, "umount failed: errno={}", -unmounted);
    assert_eq!(syscall(RMDIR, &[mountpoint.0]), 0);
    tear_down(&f);
}

pub fn main() {
    let mut m = User::new(0x8000);
    path_and_dirfd_preserve_type_and_truncate_mode(&mut m);
    empty_path_targets_fd_not_cwd_and_allows_opath(&mut m);
    no_follow_rejects_symlink_without_changing_target(&mut m);
    empty_path_on_open_fifo_modifies_named_inode(&mut m);
    empty_path_keeps_unlinked_fifo_path_inode_alive(&mut m);
    errors_and_legacy_entry_points(&mut m);
    readonly_mount_rejects_path_and_empty_path(&mut m);
    exit_group(0)
}
