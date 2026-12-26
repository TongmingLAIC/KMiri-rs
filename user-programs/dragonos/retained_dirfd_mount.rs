//! DragonOS, `retained_dirfd_mount.cc`: a directory that a descriptor or the
//! working directory holds stays what it was when a mount covers it. Lookups
//! from it see the files below the cover; `..`, scoped lookups of `openat2`
//! (`RESOLVE_IN_ROOT`, `RESOLVE_BENEATH`, `RESOLVE_NO_XDEV`, `RESOLVE_CACHED`)
//! and `umount2` follow the mounts on top as Linux does.
//! From `retained_dirfd_mount.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const WAIT4: usize = 61;
const CHDIR: usize = 80;
const FCHDIR: usize = 81;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const SYMLINK: usize = 88;
const CHROOT: usize = 161;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const OPENAT: usize = 257;
const OPENAT2: usize = 437;

// The flags of the calls.
const AT_FDCWD: usize = -100isize as usize;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_TRUNC: usize = 0x200;
const O_DIRECTORY: usize = 0x10000;
const O_PATH: usize = 0x20_0000;

const MS_BIND: usize = 0x1000;
const MNT_DETACH: usize = 2;
const UMOUNT_NOFOLLOW: usize = 8;

const RESOLVE_NO_XDEV: usize = 0x01;
const RESOLVE_BENEATH: usize = 0x08;
const RESOLVE_IN_ROOT: usize = 0x10;
const RESOLVE_CACHED: usize = 0x20;

/// The size of `struct open_how`: flags, mode, resolve.
const OPEN_HOW_SIZE: usize = 24;

// The errors that the test expects.
const ENOENT: isize = 2;
const EAGAIN: isize = 11;
const EXDEV: isize = 18;
const EINVAL: isize = 22;

/// `struct stat` of the x86-64 ABI: 144 bytes, `st_dev` at 0 and `st_ino` at 8.
const STAT_SIZE: usize = 144;
const ST_DEV: usize = 0;
const ST_INO: usize = 8;

/// The directory of a test (`mkdtemp`, with a fixed name) and what is in it.
const ROOT: &str = "/tmp/dunitest_retained_dirfd_AAAAAA";
const ANCHOR: &str = "/tmp/dunitest_retained_dirfd_AAAAAA/anchor";
const MARKER: &str = "/tmp/dunitest_retained_dirfd_AAAAAA/anchor/marker";
const CHILD: &str = "/tmp/dunitest_retained_dirfd_AAAAAA/anchor/child";
const CHILD_MARKER: &str = "/tmp/dunitest_retained_dirfd_AAAAAA/anchor/child/marker";

/// The most descriptors and mounts that one test keeps.
const HELD_CAP: usize = 8;

/// The fixture `RetainedDirfdMount`.
#[derive(Clone, Copy)]
struct Fixture {
    m: User,
    /// `mounts_`: the targets, in the order of the mounts.
    mounts: [&'static str; HELD_CAP],
    mount_len: usize,
    /// `fds_`.
    fds: [usize; HELD_CAP],
    fd_len: usize,
    /// `fd_`: the anchor.
    fd: usize,
    /// `cwd_`.
    cwd: usize,
}

impl Fixture {
    fn set_up(m: User) -> Self {
        let mut t = Fixture {
            m,
            mounts: [""; HELD_CAP],
            mount_len: 0,
            fds: [0; HELD_CAP],
            fd_len: 0,
            fd: 0,
            cwd: 0,
        };
        t.mkdir(ROOT);
        t.mount(ROOT);
        t.mkdir(ANCHOR);
        t.fd = t.hold(ANCHOR);
        t.cwd = t.hold(".");
        t
    }

    fn tear_down(mut self) {
        assert_eq!(syscall(FCHDIR, &[self.cwd]), 0);
        for &fd in &self.fds[..self.fd_len] {
            assert_eq!(syscall(CLOSE, &[fd]), 0);
        }
        // Covering mounts are always added after mounts below them. Removing
        // them in reverse order exposes each original mountpoint for cleanup.
        while self.mount_len > 0 {
            self.mount_len -= 1;
            let target = self.m.str(self.mounts[self.mount_len]);
            assert_eq!(syscall(UMOUNT2, &[target, 0]), 0);
        }
        let root = self.m.str(ROOT);
        assert_eq!(syscall(RMDIR, &[root]), 0);
    }

    fn mkdir(&mut self, path: &str) {
        let path = self.m.str(path);
        assert_eq!(syscall(MKDIR, &[path, 0o700]), 0);
    }

    fn symlink(&mut self, target: &str, path: &str) {
        let target = self.m.str(target);
        let path = self.m.str(path);
        assert_eq!(syscall(SYMLINK, &[target, path]), 0);
    }

    /// `Mount`, which must succeed.
    fn mount(&mut self, path: &'static str) {
        let tmpfs = self.m.str("tmpfs");
        let target = self.m.str(path);
        assert_eq!(syscall(MOUNT, &[tmpfs, target, tmpfs, 0, 0]), 0);
        self.push_mount(path);
    }

    fn push_mount(&mut self, path: &'static str) {
        self.mounts[self.mount_len] = path;
        self.mount_len += 1;
    }

    /// `Hold`, which must succeed.
    fn hold(&mut self, path: &str) -> usize {
        let fd = self.open(path, O_PATH | O_DIRECTORY);
        assert!(fd >= 0, "open: {}", -fd);
        self.fds[self.fd_len] = fd as usize;
        self.fd_len += 1;
        fd as usize
    }

    fn open(&mut self, path: &str, flags: usize) -> isize {
        self.openat(AT_FDCWD, path, flags)
    }

    fn openat(&mut self, dirfd: usize, path: &str, flags: usize) -> isize {
        let path = self.m.str(path);
        syscall(OPENAT, &[dirfd, path, flags])
    }

    fn openat2(&mut self, dirfd: usize, path: &str, resolve: usize) -> isize {
        let path = self.m.str(path);
        let how = self.m.value([O_RDONLY, 0, resolve]);
        syscall(OPENAT2, &[dirfd, path, how.0, OPEN_HOW_SIZE])
    }

    /// `Write`, which must succeed.
    fn write(&mut self, path: &str, contents: &str) {
        let path = self.m.str(path);
        let fd = syscall(
            OPENAT,
            &[AT_FDCWD, path, O_CREAT | O_WRONLY | O_TRUNC, 0o600],
        );
        assert!(fd >= 0, "open: {}", -fd);
        let data = self.m.bytes(contents.as_bytes());
        let count = syscall(WRITE, &[fd as usize, data.0, contents.len()]);
        let closed = syscall(CLOSE, &[fd as usize]);
        assert_eq!(count, contents.len() as isize);
        assert_eq!(closed, 0);
    }

    fn expect_contents(&mut self, fd: isize, contents: &str) {
        assert!(fd >= 0, "open: {}", -fd);
        let buffer = self.m.room::<u8>(64);
        let count = syscall(READ, &[fd as usize, buffer.0, 64]);
        assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
        assert_eq!(count, contents.len() as isize);
        assert!(buffer.holds(contents.as_bytes()));
    }

    /// The `st_dev` and `st_ino` of `fd`, and the result of `fstat`.
    fn identity(&mut self, fd: usize) -> (isize, u64, u64) {
        let stat = self.m.room::<u8>(STAT_SIZE);
        let result = syscall(FSTAT, &[fd, stat.0]);
        let dev = stat.field::<u64>(ST_DEV).load();
        let ino = stat.field::<u64>(ST_INO).load();
        (result, dev, ino)
    }

    fn expect_same(&mut self, fd: isize, expected: usize) {
        assert!(fd >= 0, "open: {}", -fd);
        let (status, dev, ino) = self.identity(fd as usize);
        assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
        assert_eq!(status, 0);
        let (status, reference_dev, reference_ino) = self.identity(expected);
        assert_eq!(status, 0);
        assert_eq!(dev, reference_dev);
        assert_eq!(ino, reference_ino);
    }

    fn expect_error(&mut self, fd: isize, error: isize) {
        if fd >= 0 {
            assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
        }
        assert_eq!(fd, -error);
    }

    fn cover(&mut self) {
        self.write(MARKER, "original");
        self.mount(ANCHOR);
        self.write(MARKER, "cover");
    }

    fn umount2(&mut self, path: &str, flags: usize) -> isize {
        let path = self.m.str(path);
        syscall(UMOUNT2, &[path, flags])
    }
}

/// Makes `root` the working directory and the root of the process.
fn enter_root(m: &mut User, root: usize) {
    assert_eq!(syscall(FCHDIR, &[root]), 0);
    let dot = m.str(".");
    assert_eq!(syscall(CHROOT, &[dot]), 0);
    let slash = m.str("/");
    assert_eq!(syscall(CHDIR, &[slash]), 0);
}

/// `waitpid` for a child that must exit with 0. No signal has a handler, so the
/// wait cannot be interrupted.
fn wait_for(m: &mut User, child: isize) {
    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
    let status = status.load();
    assert_eq!(status & 0x7f, 0);
    assert_eq!(status >> 8 & 0xff, 0);
}

/// `OpenAtReadsOriginalDirectoryAfterCover`.
fn open_at_reads_original_directory_after_cover(t: &mut Fixture) {
    t.cover();
    let fd = t.open(MARKER, O_RDONLY);
    t.expect_contents(fd, "cover");
    let fd = t.openat(t.fd, "marker", O_RDONLY);
    t.expect_contents(fd, "original");
}

/// `DotAndRepeatedDotsKeepOriginalIdentity`.
fn dot_and_repeated_dots_keep_original_identity(t: &mut Fixture) {
    t.cover();
    let fd = t.openat(t.fd, ".", O_PATH | O_DIRECTORY);
    t.expect_same(fd, t.fd);
    let fd = t.openat(t.fd, "././//", O_PATH | O_DIRECTORY);
    t.expect_same(fd, t.fd);
    let fd = t.openat(t.fd, "././marker", O_RDONLY);
    t.expect_contents(fd, "original");
}

/// `CurrentDirectoryKeepsRetainedPath`.
fn current_directory_keeps_retained_path(t: &mut Fixture) {
    assert_eq!(syscall(FCHDIR, &[t.fd]), 0);
    t.cover();
    let fd = t.open("marker", O_RDONLY);
    t.expect_contents(fd, "original");
    let fd = t.openat(AT_FDCWD, "./marker", O_RDONLY);
    t.expect_contents(fd, "original");
    let fd = t.open(".", O_PATH | O_DIRECTORY);
    t.expect_same(fd, t.fd);
}

/// `CreateUsesOriginalParent`.
fn create_uses_original_parent(t: &mut Fixture) {
    t.cover();
    let name = t.m.str("created");
    let flags = O_CREAT | O_EXCL | O_WRONLY;
    let created = syscall(OPENAT, &[t.fd, name, flags, 0o600]);
    assert!(created >= 0, "open: {}", -created);
    let data = t.m.bytes(b"new");
    assert_eq!(syscall(WRITE, &[created as usize, data.0, 3]), 3);
    assert_eq!(syscall(CLOSE, &[created as usize]), 0);
    let fd = t.openat(t.fd, "created", O_RDONLY);
    t.expect_contents(fd, "new");
    let path =
        t.m.str("/tmp/dunitest_retained_dirfd_AAAAAA/anchor/created");
    let fd = syscall(OPENAT, &[AT_FDCWD, path, O_RDONLY]);
    t.expect_error(fd, ENOENT);
}

/// `RelativeSymlinkKeepsOriginalParent`.
fn relative_symlink_keeps_original_parent(t: &mut Fixture) {
    t.symlink(".", "/tmp/dunitest_retained_dirfd_AAAAAA/anchor/relative");
    t.cover();
    let fd = t.openat(t.fd, "relative/marker", O_RDONLY);
    t.expect_contents(fd, "original");
    let fd = t.openat(t.fd, "relative", O_PATH | O_DIRECTORY);
    t.expect_same(fd, t.fd);
}

/// `AbsoluteSymlinkSelectsProcessRoot`.
fn absolute_symlink_selects_process_root(t: &mut Fixture) {
    let visible = "/tmp/dunitest_retained_dirfd_AAAAAA/visible";
    t.write(visible, "absolute");
    t.symlink(
        visible,
        "/tmp/dunitest_retained_dirfd_AAAAAA/anchor/absolute",
    );
    t.cover();
    let fd = t.openat(t.fd, "absolute", O_RDONLY);
    t.expect_contents(fd, "absolute");
    let fd = t.openat2(t.fd, "absolute", RESOLVE_BENEATH);
    t.expect_error(fd, EXDEV);
}

/// `ExistingChildMountsStillFollowTop`.
fn existing_child_mounts_still_follow_top(t: &mut Fixture) {
    t.mkdir(CHILD);
    t.mount(CHILD);
    t.write(CHILD_MARKER, "lower");
    t.mount(CHILD);
    t.write(CHILD_MARKER, "top");
    t.cover();
    let fd = t.openat(t.fd, "child/marker", O_RDONLY);
    t.expect_contents(fd, "top");
    let fd = t.openat2(t.fd, "child/marker", RESOLVE_NO_XDEV);
    t.expect_error(fd, EXDEV);
}

/// `DotDotFollowsOvermountOnParentResult`.
fn dot_dot_follows_overmount_on_parent_result(t: &mut Fixture) {
    t.mkdir(CHILD);
    let child = t.hold(CHILD);
    t.cover();
    let fd = t.openat(child, "../marker", O_RDONLY);
    t.expect_contents(fd, "cover");
    let fd = t.openat2(child, "../marker", RESOLVE_NO_XDEV);
    t.expect_error(fd, EXDEV);
}

/// `NoXdevAllowsSameMountBehindCover`.
fn no_xdev_allows_same_mount_behind_cover(t: &mut Fixture) {
    t.cover();
    let fd = t.openat2(t.fd, "marker", RESOLVE_NO_XDEV);
    t.expect_contents(fd, "original");
    let fd = t.openat2(t.fd, ".", RESOLVE_NO_XDEV);
    t.expect_same(fd, t.fd);
}

/// `ScopedRootsKeepCoveredOriginalDirectory`.
fn scoped_roots_keep_covered_original_directory(t: &mut Fixture) {
    t.cover();
    let fd = t.openat2(t.fd, "marker", RESOLVE_BENEATH);
    t.expect_contents(fd, "original");
    let fd = t.openat2(t.fd, "/marker", RESOLVE_IN_ROOT);
    t.expect_contents(fd, "original");
    let fd = t.openat2(t.fd, "/", RESOLVE_IN_ROOT);
    t.expect_same(fd, t.fd);
    let fd = t.openat2(t.fd, "..", RESOLVE_BENEATH);
    t.expect_error(fd, EXDEV);
    let fd = t.openat2(t.fd, "/marker", RESOLVE_BENEATH);
    t.expect_error(fd, EXDEV);
}

/// `ScopedDotDotFollowsMountOnClampedRootResult`.
fn scoped_dot_dot_follows_mount_on_clamped_root_result(t: &mut Fixture) {
    t.cover();
    // Linux clamps the parent to the scope root, then still follows mounts on
    // that result. This differs from a root jump or an ordinary dot.
    let fd = t.openat2(t.fd, "../../marker", RESOLVE_IN_ROOT);
    t.expect_contents(fd, "cover");
    let cover = t.hold(ANCHOR);
    let fd = t.openat2(t.fd, "..", RESOLVE_IN_ROOT);
    t.expect_same(fd, cover);
    let fd = t.openat2(t.fd, "../marker", RESOLVE_IN_ROOT | RESOLVE_NO_XDEV);
    t.expect_error(fd, EXDEV);
}

/// `BeneathChecksRootReachedDuringMountAscent`.
fn beneath_checks_root_reached_during_mount_ascent(t: &mut Fixture) {
    t.mkdir(CHILD);
    t.cover();
    // The first parent step selects the covered scope root. The next parent
    // step must check the scope again while ascending that mount, before
    // selecting the parent of the underlying mountpoint.
    let fd = t.openat2(t.fd, "child/../marker", RESOLVE_BENEATH);
    t.expect_contents(fd, "cover");
    let fd = t.openat2(t.fd, "child/../../marker", RESOLVE_BENEATH);
    t.expect_error(fd, EXDEV);
    let fd = t.openat2(t.fd, "child/../../marker", RESOLVE_IN_ROOT);
    t.expect_contents(fd, "cover");
}

/// `InRootClampsDuringStackedMountAscent`.
fn in_root_clamps_during_stacked_mount_ascent(t: &mut Fixture) {
    t.mkdir(CHILD);
    t.cover();
    t.mount(ANCHOR);
    t.write(MARKER, "stacked");
    let top = t.hold(ANCHOR);
    let fd = t.openat2(t.fd, "../../../marker", RESOLVE_IN_ROOT);
    t.expect_contents(fd, "stacked");
    let fd = t.openat2(t.fd, "child/../../../marker", RESOLVE_IN_ROOT);
    t.expect_contents(fd, "stacked");
    let fd = t.openat2(t.fd, "../../..", RESOLVE_IN_ROOT);
    t.expect_same(fd, top);
    let fd = t.openat2(t.fd, "/", RESOLVE_IN_ROOT);
    t.expect_same(fd, t.fd);
    let fd = t.openat2(t.fd, "child/../../marker", RESOLVE_BENEATH);
    t.expect_error(fd, EXDEV);
}

/// `InRootNoXdevClampsAtMountRootBeforeCrossingMount`.
fn in_root_no_xdev_clamps_at_mount_root_before_crossing_mount(t: &mut Fixture) {
    let root = t.hold(ROOT);
    // A retained mount root is already the scope root. Clamping `..` is not a
    // mount crossing, even though the mount has a parent mountpoint.
    let fd = t.openat2(root, "..", RESOLVE_IN_ROOT | RESOLVE_NO_XDEV);
    t.expect_same(fd, root);
    t.mount(ROOT);
    // Once the clamped result has an overmount, following it would cross a
    // mount, which `RESOLVE_NO_XDEV` must reject.
    let fd = t.openat2(root, "..", RESOLVE_IN_ROOT | RESOLVE_NO_XDEV);
    t.expect_error(fd, EXDEV);
}

/// `ProcessRootClampsCoveredMountWithoutNoXdevCrossing`.
fn process_root_clamps_covered_mount_without_no_xdev_crossing(t: &mut Fixture) {
    let root = t.hold(ROOT);
    t.mount(ROOT);
    let cover = t.hold(ROOT);
    // Isolate `chroot` from the fixture. The descriptor `cover` is on the
    // cover, while the process root remains the lower mountpoint. The upward
    // root check of Linux stops before a mount crossing and keeps the cover.
    let mut own = *t;
    let tid = t.m.room(1);
    let child = fork_tid(tid, move || {
        enter_root(&mut own.m, root);
        let opened = own.openat2(cover, "..", RESOLVE_NO_XDEV);
        assert!(opened >= 0, "openat2: {}", -opened);
        let (status, dev, ino) = own.identity(opened as usize);
        assert_eq!(status, 0);
        let (status, expected_dev, expected_ino) = own.identity(cover);
        assert_eq!(status, 0);
        assert_eq!((dev, ino), (expected_dev, expected_ino));
        assert_eq!(syscall(CLOSE, &[opened as usize]), 0);
        0
    });
    assert!(child >= 0);
    wait_for(&mut t.m, child);
}

/// `ScopedAbsoluteSymlinkUsesOriginalScopeRoot`.
fn scoped_absolute_symlink_uses_original_scope_root(t: &mut Fixture) {
    t.symlink(
        "/marker",
        "/tmp/dunitest_retained_dirfd_AAAAAA/anchor/absolute",
    );
    t.cover();
    let fd = t.openat2(t.fd, "absolute", RESOLVE_IN_ROOT);
    t.expect_contents(fd, "original");
}

/// `CachedInRootDotDotClampsWithoutTopology`.
fn cached_in_root_dot_dot_clamps_without_topology(t: &mut Fixture) {
    for path in ["..", "../..", "../../.."] {
        let fd = t.openat2(t.fd, path, RESOLVE_IN_ROOT | RESOLVE_CACHED);
        t.expect_same(fd, t.fd);
        let resolve = RESOLVE_IN_ROOT | RESOLVE_CACHED | RESOLVE_NO_XDEV;
        let fd = t.openat2(t.fd, path, resolve);
        t.expect_same(fd, t.fd);
    }
}

/// `CachedBeneathDotDotRequiresRefWalk`.
fn cached_beneath_dot_dot_requires_ref_walk(t: &mut Fixture) {
    let fd = t.openat2(t.fd, "..", RESOLVE_BENEATH | RESOLVE_CACHED);
    t.expect_error(fd, EAGAIN);
    let fd = t.openat2(
        t.fd,
        "..",
        RESOLVE_BENEATH | RESOLVE_CACHED | RESOLVE_NO_XDEV,
    );
    t.expect_error(fd, EAGAIN);
    let fd = t.openat2(t.fd, "..", RESOLVE_BENEATH);
    t.expect_error(fd, EXDEV);
    let fd = t.openat2(t.fd, ".", RESOLVE_BENEATH | RESOLVE_CACHED);
    t.expect_same(fd, t.fd);
}

/// `CachedProcessRootDotDotClamps`.
fn cached_process_root_dot_dot_clamps(t: &mut Fixture) {
    let anchor = t.fd;
    let mut own = *t;
    let tid = t.m.room(1);
    let child = fork_tid(tid, move || {
        enter_root(&mut own.m, anchor);
        for resolve in [RESOLVE_CACHED, RESOLVE_CACHED | RESOLVE_NO_XDEV] {
            let opened = own.openat2(AT_FDCWD, "/../../..", resolve);
            assert!(opened >= 0, "openat2: {}", -opened);
            let (status, dev, ino) = own.identity(opened as usize);
            assert_eq!(status, 0);
            let (status, expected_dev, expected_ino) = own.identity(anchor);
            assert_eq!(status, 0);
            assert_eq!(syscall(CLOSE, &[opened as usize]), 0);
            assert_eq!((dev, ino), (expected_dev, expected_ino));
        }
        0
    });
    assert!(child >= 0);
    wait_for(&mut t.m, child);
}

/// `CachedClampedRootStillChecksCoverMount`.
fn cached_clamped_root_still_checks_cover_mount(t: &mut Fixture) {
    t.cover();
    let cover = t.hold(ANCHOR);
    // Linux may follow an already cached cover. A try-only implementation may
    // return EAGAIN; success must still select the cover, never the lower root.
    let cached_parent = t.openat2(t.fd, "..", RESOLVE_IN_ROOT | RESOLVE_CACHED);
    if cached_parent >= 0 {
        t.expect_same(cached_parent, cover);
    } else {
        assert_eq!(cached_parent, -EAGAIN);
    }
    let cached_file = t.openat2(t.fd, "../marker", RESOLVE_IN_ROOT | RESOLVE_CACHED);
    if cached_file >= 0 {
        t.expect_contents(cached_file, "cover");
    } else {
        assert_eq!(cached_file, -EAGAIN);
    }
    let fd = t.openat2(
        t.fd,
        "..",
        RESOLVE_IN_ROOT | RESOLVE_CACHED | RESOLVE_NO_XDEV,
    );
    t.expect_error(fd, EAGAIN);
    let fd = t.openat2(t.fd, "..", RESOLVE_IN_ROOT);
    t.expect_same(fd, cover);
    let fd = t.openat2(t.fd, "..", RESOLVE_IN_ROOT | RESOLVE_NO_XDEV);
    t.expect_error(fd, EXDEV);
    let fd = t.openat2(t.fd, ".", RESOLVE_IN_ROOT | RESOLVE_CACHED);
    t.expect_same(fd, t.fd);
}

/// `CachedWarmLookupDoesNotReenterCover`.
fn cached_warm_lookup_does_not_reenter_cover(t: &mut Fixture) {
    t.write(MARKER, "original");
    let fd = t.openat(t.fd, "marker", O_RDONLY);
    t.expect_contents(fd, "original");
    t.mount(ANCHOR);
    t.write(MARKER, "cover");
    // The original tmpfs dentry is positive and warm. EAGAIN must not hide a
    // blanket cache-only refusal or selection of the covered directory.
    let fd = t.openat2(t.fd, "marker", RESOLVE_CACHED);
    t.expect_contents(fd, "original");
    let fd = t.openat2(t.fd, ".", RESOLVE_CACHED);
    t.expect_same(fd, t.fd);
    let fd = t.openat2(t.fd, "marker", RESOLVE_CACHED | RESOLVE_NO_XDEV);
    t.expect_contents(fd, "original");
}

/// `UnmountDotSelectsTopCoverWithoutChangingCwd`.
fn unmount_dot_selects_top_cover_without_changing_cwd(t: &mut Fixture) {
    assert_eq!(syscall(FCHDIR, &[t.fd]), 0);
    t.mount(ANCHOR);
    let lower = t.hold(ANCHOR);
    t.mount(ANCHOR);
    let upper = t.hold(ANCHOR);
    let fd = t.open(".", O_PATH | O_DIRECTORY);
    t.expect_same(fd, t.fd);
    let fd = t.open(ANCHOR, O_PATH | O_DIRECTORY);
    t.expect_same(fd, upper);
    assert_eq!(t.umount2(".", MNT_DETACH), 0);
    t.mount_len -= 1;
    let fd = t.open(ANCHOR, O_PATH | O_DIRECTORY);
    t.expect_same(fd, lower);
    let fd = t.open(".", O_PATH | O_DIRECTORY);
    t.expect_same(fd, t.fd);
    assert_eq!(t.umount2("././//", MNT_DETACH), 0);
    t.mount_len -= 1;
    let fd = t.open(ANCHOR, O_PATH | O_DIRECTORY);
    t.expect_same(fd, t.fd);
    let fd = t.open(".", O_PATH | O_DIRECTORY);
    t.expect_same(fd, t.fd);
    assert_eq!(t.umount2(".", MNT_DETACH), -EINVAL);
}

/// `UnmountNoFollowRejectsFinalSymlinkToCover`.
fn unmount_no_follow_rejects_final_symlink_to_cover(t: &mut Fixture) {
    let link = "/tmp/dunitest_retained_dirfd_AAAAAA/cover-link";
    t.symlink(ANCHOR, link);
    t.cover();
    assert_eq!(t.umount2(link, MNT_DETACH | UMOUNT_NOFOLLOW), -EINVAL);
    let fd = t.open(MARKER, O_RDONLY);
    t.expect_contents(fd, "cover");
    assert_eq!(t.umount2(link, MNT_DETACH), 0);
    t.mount_len -= 1;
    let fd = t.open(MARKER, O_RDONLY);
    t.expect_contents(fd, "original");
    let link = t.m.str(link);
    assert_eq!(syscall(UNLINK, &[link]), 0);
}

/// `UnmountAcceptsFileBindTarget`.
fn unmount_accepts_file_bind_target(t: &mut Fixture) {
    let source = "/tmp/dunitest_retained_dirfd_AAAAAA/source";
    let target = "/tmp/dunitest_retained_dirfd_AAAAAA/target";
    t.write(source, "bound");
    t.write(target, "original");
    let from = t.m.str(source);
    let to = t.m.str(target);
    assert_eq!(syscall(MOUNT, &[from, to, 0, MS_BIND, 0]), 0);
    t.push_mount(target);
    let fd = t.open(target, O_RDONLY);
    t.expect_contents(fd, "bound");
    assert_eq!(t.umount2(target, MNT_DETACH), 0);
    t.mount_len -= 1;
    let fd = t.open(target, O_RDONLY);
    t.expect_contents(fd, "original");
}

/// One test between `SetUp` and `TearDown`, in a copy of the allocator, so that
/// the tests reuse its memory.
fn run(m: User, test: impl FnOnce(&mut Fixture)) {
    let mut fixture = Fixture::set_up(m);
    test(&mut fixture);
    fixture.tear_down();
}

pub fn main() {
    let m = User::new(0x10000);
    run(m, open_at_reads_original_directory_after_cover);
    run(m, dot_and_repeated_dots_keep_original_identity);
    run(m, current_directory_keeps_retained_path);
    run(m, create_uses_original_parent);
    run(m, relative_symlink_keeps_original_parent);
    run(m, absolute_symlink_selects_process_root);
    run(m, existing_child_mounts_still_follow_top);
    run(m, dot_dot_follows_overmount_on_parent_result);
    run(m, no_xdev_allows_same_mount_behind_cover);
    run(m, scoped_roots_keep_covered_original_directory);
    run(m, scoped_dot_dot_follows_mount_on_clamped_root_result);
    run(m, beneath_checks_root_reached_during_mount_ascent);
    run(m, in_root_clamps_during_stacked_mount_ascent);
    run(
        m,
        in_root_no_xdev_clamps_at_mount_root_before_crossing_mount,
    );
    run(
        m,
        process_root_clamps_covered_mount_without_no_xdev_crossing,
    );
    run(m, scoped_absolute_symlink_uses_original_scope_root);
    run(m, cached_in_root_dot_dot_clamps_without_topology);
    run(m, cached_beneath_dot_dot_requires_ref_walk);
    run(m, cached_process_root_dot_dot_clamps);
    run(m, cached_clamped_root_still_checks_cover_mount);
    run(m, cached_warm_lookup_does_not_reenter_cover);
    run(m, unmount_dot_selects_top_cover_without_changing_cwd);
    run(m, unmount_no_follow_rejects_final_symlink_to_cover);
    run(m, unmount_accepts_file_bind_target);
    exit_group(0)
}
