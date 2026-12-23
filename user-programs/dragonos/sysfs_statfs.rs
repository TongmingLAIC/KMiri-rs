//! DragonOS, `sysfs_statfs.cc`: `statfs` of a path and `fstatfs` of a
//! descriptor of it agree, and report `sysfs` for `/sys`, its descendants, a
//! fresh `sysfs` mount and a bind mount of it, `proc` and `cgroup2` for their
//! own mounts. A `tmpfs` mount made with `MS_RELATIME | MS_NOSYMFOLLOW`
//! reports `ST_VALID | ST_RELATIME | ST_NOSYMFOLLOW`, the `statfs` spellings
//! of its flags, in `f_flags`.
//! From `sysfs_statfs.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const STATFS: usize = 137;
const FSTATFS: usize = 138;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const OPENAT: usize = 257;

const AT_FDCWD: isize = -100;

// The flags of `open`, and those of `mount` (`sys/mount.h`).
const O_RDONLY: usize = 0;
const O_DIRECTORY: usize = 0x10000;
const O_CLOEXEC: usize = 0x80000;
const MS_BIND: usize = 0x1000;
const MS_RELATIME: usize = 1 << 21;
const MS_NOSYMFOLLOW: usize = 0x100;

// What `f_type` is, and what `f_flags` may hold (`linux/statfs.h`).
const SYSFS_MAGIC: i64 = 0x6265_6572;
const PROC_MAGIC: i64 = 0x9fa0;
const CGROUP2_MAGIC: i64 = 0x6367_7270;
const ST_VALID: u64 = 0x0020;
const ST_RELATIME: u64 = 0x1000;
const ST_NOSYMFOLLOW: u64 = 0x2000;

/// `struct statfs` of the x86-64 ABI: 120 bytes, with `f_fsid` at 56,
/// `f_namelen` at 64 and `f_flags` at 80.
const STATFS_SIZE: usize = 120;
const F_TYPE: usize = 0;
const F_BSIZE: usize = 8;
const F_FSID: usize = 56;
const F_NAMELEN: usize = 64;
const F_FLAGS: usize = 80;

/// `ExpectIdentity`: `statfs` of `path` and `fstatfs` of a descriptor of
/// `path` both report `magic`, and agree on the identity of the filesystem.
fn expect_identity(m: &mut User, path: usize, magic: i64) {
    let by_path = m.room::<u8>(STATFS_SIZE);
    let by_fd = m.room::<u8>(STATFS_SIZE);
    assert_eq!(syscall(STATFS, &[path, by_path.0]), 0);
    let fd = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            path,
            O_RDONLY | O_DIRECTORY | O_CLOEXEC,
            0,
        ],
    ));
    let result = syscall(FSTATFS, &[fd, by_fd.0]);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(result, 0);
    assert_eq!(by_path.field::<i64>(F_TYPE).load(), magic);
    assert_eq!(by_fd.field::<i64>(F_TYPE).load(), magic);
    assert_eq!(
        by_path.field::<i64>(F_BSIZE).load(),
        by_fd.field::<i64>(F_BSIZE).load()
    );
    assert_eq!(
        by_path.field::<i64>(F_NAMELEN).load(),
        by_fd.field::<i64>(F_NAMELEN).load()
    );
    assert_eq!(
        by_path.field::<[u32; 2]>(F_FSID).load(),
        by_fd.field::<[u32; 2]>(F_FSID).load()
    );
}

/// `MountPoint`: a directory of `/tmp` that a filesystem is mounted on; when
/// it goes out of scope, the mount is taken down and the directory removed.
struct MountPoint {
    /// Its path, as a C string.
    path: UPtr<u8>,
    mounted: bool,
}

impl MountPoint {
    /// `mkdtemp("/tmp/sysfs-statfs-XXXXXX")`, with the fixed name `AAAAAA`:
    /// `AAAAAA`, `BBBBBB`, `CCCCCC` and `DDDDDD` for the four mount points.
    fn new(m: &mut User, path: &str) -> Self {
        let path = m.str(path);
        let made = syscall(MKDIR, &[path, 0o700]);
        assert_eq!(made, 0, "mkdtemp failed: errno={}", -made);
        MountPoint {
            path: UPtr::new(path),
            mounted: false,
        }
    }

    /// `MountPoint::Mount`: `mount(source, path, type, flags, nullptr)`.
    fn mount(&mut self, source: Option<usize>, fstype: Option<usize>, flags: usize) -> isize {
        let result = syscall(
            MOUNT,
            &[
                source.unwrap_or(0),
                self.path.0,
                fstype.unwrap_or(0),
                flags,
                0,
            ],
        );
        if result == 0 {
            self.mounted = true;
        }
        result
    }
}

impl Drop for MountPoint {
    /// `~MountPoint`.
    fn drop(&mut self) {
        if self.mounted {
            syscall(UMOUNT2, &[self.path.0, 0]);
        }
        syscall(RMDIR, &[self.path.0]);
    }
}

/// `SysfsStatfs.ExistingRootAndDescendantsReportSysfsByPathAndFd`.
fn existing_root_and_descendants_report_sysfs_by_path_and_fd(m: &mut User) {
    for path in ["/sys", "/sys/devices", "/sys/class", "/sys/bus"] {
        let path = m.str(path);
        expect_identity(m, path, SYSFS_MAGIC);
    }
}

/// `SysfsStatfs.FreshAndBindMountsPreserveSysfsIdentity`.
fn fresh_and_bind_mounts_preserve_sysfs_identity(m: &mut User) {
    let mut fresh = MountPoint::new(m, "/tmp/sysfs-statfs-AAAAAA");
    let sysfs = m.str("sysfs");
    assert_eq!(fresh.mount(Some(sysfs), Some(sysfs), 0), 0);
    expect_identity(m, fresh.path.0, SYSFS_MAGIC);
    let fresh_devices = m.str("/tmp/sysfs-statfs-AAAAAA/devices");
    expect_identity(m, fresh_devices, SYSFS_MAGIC);

    let mut bind = MountPoint::new(m, "/tmp/sysfs-statfs-BBBBBB");
    assert_eq!(bind.mount(Some(fresh.path.0), None, MS_BIND), 0);
    expect_identity(m, bind.path.0, SYSFS_MAGIC);
    let bind_devices = m.str("/tmp/sysfs-statfs-BBBBBB/devices");
    expect_identity(m, bind_devices, SYSFS_MAGIC);
}

/// `SysfsStatfs.OtherFilesystemOwnersKeepTheirOwnIdentity`.
fn other_filesystem_owners_keep_their_own_identity(m: &mut User) {
    let proc = m.str("/proc");
    expect_identity(m, proc, PROC_MAGIC);
    let mut cgroup = MountPoint::new(m, "/tmp/sysfs-statfs-CCCCCC");
    let none = m.str("none");
    let cgroup2 = m.str("cgroup2");
    assert_eq!(cgroup.mount(Some(none), Some(cgroup2), 0), 0);
    expect_identity(m, cgroup.path.0, CGROUP2_MAGIC);
    let sys = m.str("/sys");
    expect_identity(m, sys, SYSFS_MAGIC);
}

/// `StatfsFlags.MountFlagsUseStatfsAbi`.
fn mount_flags_use_statfs_abi(m: &mut User) {
    let mut tmpfs = MountPoint::new(m, "/tmp/sysfs-statfs-DDDDDD");
    let none = m.str("none");
    let tmpfs_type = m.str("tmpfs");
    assert_eq!(
        tmpfs.mount(Some(none), Some(tmpfs_type), MS_RELATIME | MS_NOSYMFOLLOW),
        0
    );

    let by_path = m.room::<u8>(STATFS_SIZE);
    let by_fd = m.room::<u8>(STATFS_SIZE);
    assert_eq!(syscall(STATFS, &[tmpfs.path.0, by_path.0]), 0);
    let fd = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            tmpfs.path.0,
            O_RDONLY | O_DIRECTORY | O_CLOEXEC,
            0,
        ],
    ));
    let result = syscall(FSTATFS, &[fd, by_fd.0]);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(result, 0);

    let by_path_flags = by_path.field::<u64>(F_FLAGS).load();
    let by_fd_flags = by_fd.field::<u64>(F_FLAGS).load();
    assert_eq!(by_path_flags, by_fd_flags);
    // MS_RELATIME/MS_NOSYMFOLLOW differ numerically from their ST_*
    // counterparts; a raw flag passthrough would fail this assertion.
    assert_eq!(by_path_flags, ST_VALID | ST_RELATIME | ST_NOSYMFOLLOW);
}

pub fn main() {
    let mut m = User::new(0x8000);
    existing_root_and_descendants_report_sysfs_by_path_and_fd(&mut m);
    fresh_and_bind_mounts_preserve_sysfs_identity(&mut m);
    other_filesystem_owners_keep_their_own_identity(&mut m);
    mount_flags_use_statfs_abi(&mut m);
    exit_group(0)
}
