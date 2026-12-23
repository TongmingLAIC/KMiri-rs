//! DragonOS, `devfs_ptmx_unlink.cc`: `/dev/ptmx` is an entry of devtmpfs,
//! separate from `/dev/pts/ptmx`, which devpts owns. `unlink` removes only the
//! devtmpfs entry, and the devpts node keeps working; `mknod` makes the entry
//! again as character device 5:2; a symlink in `/dev` to `/dev/pts/ptmx` goes
//! away with `unlink` like any other entry; and `unlink` of the directory
//! `/dev/pts` fails with `EISDIR`.
//! From `devfs_ptmx_unlink.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const UNLINK: usize = 87;
const SYMLINK: usize = 88;
const OPENAT: usize = 257;
const MKNODAT: usize = 259;
const NEWFSTATAT: usize = 262;

// Errors.
const ENOENT: isize = 2;
const EEXIST: isize = 17;
const EISDIR: isize = 21;

const AT_FDCWD: isize = -100;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;
const O_RDWR: usize = 0x2;
const O_NOCTTY: usize = 0x100;

// The type of a node, and the bits of its mode that `mknod` takes.
const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;
const S_IFCHR: u32 = 0o020_000;
const PERM_MASK: u32 = 0o7777;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at 24 and
/// `st_rdev` at 40.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;
const ST_RDEV: usize = 40;

/// The three paths of the test.
const DEV_PTMX: &str = "/dev/ptmx";
const DEV_PTS_PTMX: &str = "/dev/pts/ptmx";
const SCRATCH_LINK: &str = "/dev/dunitest_devfs_unlink_link";
const DEV_PTS: &str = "/dev/pts";

/// `makedev`, `major` and `minor` of `sys/sysmacros.h`.
const fn makedev(major: u64, minor: u64) -> u64 {
    (minor & 0xff) | ((major & 0xfff) << 8) | ((minor & !0xff) << 12) | ((major & !0xfff) << 32)
}

fn major(dev: u64) -> u64 {
    ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff)
}

fn minor(dev: u64) -> u64 {
    (dev & 0xff) | ((dev >> 12) & !0xff)
}

/// `is_ptmx_char_device`: a character device, major 5, minor 2.
fn is_ptmx_char_device(st: UPtr<u8>) -> bool {
    let mode = st.field::<u32>(ST_MODE).load();
    let rdev = st.field::<u64>(ST_RDEV).load();
    mode & S_IFMT == S_IFCHR && major(rdev) == 5 && minor(rdev) == 2
}

/// `expect_open_ptmx`: the node opens for reading and writing, and closes.
fn expect_open_ptmx(m: &mut User, path: &str) {
    let fd = syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str(path), O_RDWR | O_NOCTTY, 0],
    );
    assert!(fd >= 0, "open({path}) failed: errno={}", -fd);
    let closed = syscall(CLOSE, &[fd as usize]);
    assert_eq!(closed, 0, "close({path}) failed: errno={}", -closed);
}

/// `DevPtmxRestorer`: what `/dev/ptmx` is when a test begins, and the calls
/// that make it so again when the test is done.
struct DevPtmxRestorer {
    existed: bool,
    mode: u32,
    rdev: u64,
}

impl DevPtmxRestorer {
    /// The constructor: `lstat` of `/dev/ptmx`, and what it says if the node is
    /// there.
    fn new(m: &mut User) -> Self {
        let st = m.room::<u8>(STAT_SIZE);
        let existed = syscall(
            NEWFSTATAT,
            &[
                AT_FDCWD as usize,
                m.str(DEV_PTMX),
                st.0,
                AT_SYMLINK_NOFOLLOW,
            ],
        ) == 0;
        if existed {
            Self {
                existed,
                mode: st.field::<u32>(ST_MODE).load(),
                rdev: st.field::<u64>(ST_RDEV).load(),
            }
        } else {
            Self {
                existed,
                mode: 0,
                rdev: 0,
            }
        }
    }

    /// `require_original_ptmx`.
    fn require_original_ptmx(&self) {
        assert!(self.existed, "/dev/ptmx must exist before this test");
        assert!(
            self.mode & S_IFMT == S_IFCHR,
            "/dev/ptmx must be a character device before this test"
        );
        assert_eq!(major(self.rdev), 5, "/dev/ptmx major mismatch");
        assert_eq!(minor(self.rdev), 2, "/dev/ptmx minor mismatch");
    }

    /// `can_restore`.
    fn can_restore(&self) -> bool {
        !self.existed || self.mode & S_IFMT == S_IFCHR
    }

    /// `restore`: the entry is removed, and made again as it was.
    fn restore(&self, m: &mut User) {
        if !self.can_restore() {
            return;
        }

        syscall(UNLINK, &[m.str(DEV_PTMX)]);
        if self.existed {
            let mode = ((self.mode & PERM_MASK) | S_IFCHR) as usize;
            syscall(
                MKNODAT,
                &[AT_FDCWD as usize, m.str(DEV_PTMX), mode, self.rdev as usize],
            );
        }
    }
}

/// `remove_scratch_link`: what `ScratchLinkRestorer` does when it is made and
/// when it is destroyed.
fn remove_scratch_link(m: &mut User) {
    syscall(UNLINK, &[m.str(SCRATCH_LINK)]);
}

/// `DevfsPtmxUnlink.UnlinkDevPtmxRemovesOnlyDevfsEntry`.
fn unlink_dev_ptmx_removes_only_devfs_entry(m: &mut User) {
    let restorer = DevPtmxRestorer::new(m);
    restorer.require_original_ptmx();

    expect_open_ptmx(m, DEV_PTMX);
    expect_open_ptmx(m, DEV_PTS_PTMX);

    let unlinked = syscall(UNLINK, &[m.str(DEV_PTMX)]);
    assert_eq!(unlinked, 0, "unlink(/dev/ptmx) failed: errno={}", -unlinked);

    let st = m.room::<u8>(STAT_SIZE);
    let still_there = syscall(
        NEWFSTATAT,
        &[
            AT_FDCWD as usize,
            m.str(DEV_PTMX),
            st.0,
            AT_SYMLINK_NOFOLLOW,
        ],
    );
    assert_eq!(still_there, -ENOENT, "/dev/ptmx still exists after unlink");

    let pts_statted = syscall(
        NEWFSTATAT,
        &[AT_FDCWD as usize, m.str(DEV_PTS_PTMX), st.0, 0],
    );
    assert_eq!(
        pts_statted, 0,
        "stat(/dev/pts/ptmx) failed after unlink: errno={}",
        -pts_statted
    );

    expect_open_ptmx(m, DEV_PTS_PTMX);

    restorer.restore(m);

    let restored = syscall(
        NEWFSTATAT,
        &[
            AT_FDCWD as usize,
            m.str(DEV_PTMX),
            st.0,
            AT_SYMLINK_NOFOLLOW,
        ],
    );
    assert_eq!(
        restored, 0,
        "lstat(/dev/ptmx) failed after restore: errno={}",
        -restored
    );
    assert!(
        is_ptmx_char_device(st),
        "/dev/ptmx should be restored as c 5:2"
    );
    expect_open_ptmx(m, DEV_PTMX);

    // `~DevPtmxRestorer`.
    restorer.restore(m);
}

/// `DevfsPtmxUnlink.RecreateDevPtmxSpecialNodeAfterUnlink`.
fn recreate_dev_ptmx_special_node_after_unlink(m: &mut User) {
    let restorer = DevPtmxRestorer::new(m);
    restorer.require_original_ptmx();

    let replaced = syscall(
        MKNODAT,
        &[
            AT_FDCWD as usize,
            m.str(DEV_PTMX),
            (S_IFCHR | 0o666) as usize,
            makedev(5, 2) as usize,
        ],
    );
    assert_eq!(
        replaced, -EEXIST,
        "mknod unexpectedly replaced existing /dev/ptmx"
    );

    let unlinked = syscall(UNLINK, &[m.str(DEV_PTMX)]);
    assert_eq!(unlinked, 0, "unlink(/dev/ptmx) failed: errno={}", -unlinked);

    let made = syscall(
        MKNODAT,
        &[
            AT_FDCWD as usize,
            m.str(DEV_PTMX),
            (S_IFCHR | 0o666) as usize,
            makedev(5, 2) as usize,
        ],
    );
    assert_eq!(made, 0, "mknod(/dev/ptmx) failed: errno={}", -made);

    let st = m.room::<u8>(STAT_SIZE);
    let statted = syscall(
        NEWFSTATAT,
        &[
            AT_FDCWD as usize,
            m.str(DEV_PTMX),
            st.0,
            AT_SYMLINK_NOFOLLOW,
        ],
    );
    assert_eq!(statted, 0, "lstat(/dev/ptmx) failed: errno={}", -statted);
    assert!(is_ptmx_char_device(st), "/dev/ptmx should be c 5:2");

    expect_open_ptmx(m, DEV_PTMX);

    restorer.restore(m);

    let restored = syscall(
        NEWFSTATAT,
        &[
            AT_FDCWD as usize,
            m.str(DEV_PTMX),
            st.0,
            AT_SYMLINK_NOFOLLOW,
        ],
    );
    assert_eq!(
        restored, 0,
        "lstat(/dev/ptmx) failed after restore: errno={}",
        -restored
    );
    assert!(
        is_ptmx_char_device(st),
        "/dev/ptmx should be restored as c 5:2"
    );
    expect_open_ptmx(m, DEV_PTMX);

    // `~DevPtmxRestorer`.
    restorer.restore(m);
}

/// `DevfsPtmxUnlink.UnlinkScratchDevfsSymlink`.
fn unlink_scratch_devfs_symlink(m: &mut User) {
    // `ScratchLinkRestorer`: the link is gone before the test and after it.
    remove_scratch_link(m);

    let linked = syscall(SYMLINK, &[m.str(DEV_PTS_PTMX), m.str(SCRATCH_LINK)]);
    assert_eq!(linked, 0, "symlink scratch link failed: errno={}", -linked);
    expect_open_ptmx(m, SCRATCH_LINK);

    let unlinked = syscall(UNLINK, &[m.str(SCRATCH_LINK)]);
    assert_eq!(
        unlinked, 0,
        "unlink scratch link failed: errno={}",
        -unlinked
    );

    let st = m.room::<u8>(STAT_SIZE);
    let still_there = syscall(
        NEWFSTATAT,
        &[
            AT_FDCWD as usize,
            m.str(SCRATCH_LINK),
            st.0,
            AT_SYMLINK_NOFOLLOW,
        ],
    );
    assert_eq!(
        still_there, -ENOENT,
        "scratch link still exists after unlink"
    );

    // `~ScratchLinkRestorer`.
    remove_scratch_link(m);
}

/// `DevfsPtmxUnlink.UnlinkDevDirectoryFails`.
fn unlink_dev_directory_fails(m: &mut User) {
    let unlinked = syscall(UNLINK, &[m.str(DEV_PTS)]);
    assert_eq!(unlinked, -EISDIR, "unlink(/dev/pts) unexpectedly succeeded");

    let st = m.room::<u8>(STAT_SIZE);
    let statted = syscall(NEWFSTATAT, &[AT_FDCWD as usize, m.str(DEV_PTS), st.0, 0]);
    assert_eq!(statted, 0, "stat(/dev/pts) failed: errno={}", -statted);
    assert_eq!(
        st.field::<u32>(ST_MODE).load() & S_IFMT,
        S_IFDIR,
        "/dev/pts should remain a directory"
    );
}

pub fn main() {
    let mut m = User::new(0x8000);
    unlink_dev_ptmx_removes_only_devfs_entry(&mut m);
    recreate_dev_ptmx_special_node_after_unlink(&mut m);
    unlink_scratch_devfs_symlink(&mut m);
    unlink_dev_directory_fails(&mut m);
    exit_group(0)
}
