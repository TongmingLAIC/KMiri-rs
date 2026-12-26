//! DragonOS, `magic_link_mount_anchor.cc`: a descriptor of a directory of
//! `/tmp` that is reached through `/proc/self/fd/<n>` keeps the directory that
//! it was opened on. `.` and repeated `.` stay on it, and `..` goes to the
//! parent of the directory; a `tmpfs` that is mounted over the directory
//! afterwards hides what is on the directory, but not what the link reaches.
//! The first child of the link follows the mounts that are stacked on that
//! child, a relative symlink keeps the cursor of the link, an absolute one
//! selects the root of the process, and the `RESOLVE_*` flags of `openat2` still
//! refuse the magic jump.
//! From `magic_link_mount_anchor.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const SYMLINK: usize = 88;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;
const OPENAT2: usize = 437;

const AT_FDCWD: isize = -100;

// The flags of `open` (`fcntl.h`).
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_CREAT: usize = 0x40;
const O_TRUNC: usize = 0x200;
const O_DIRECTORY: usize = 0x10000;
const O_PATH: usize = 0x20_0000;

// The `RESOLVE_*` of `openat2` (`linux/openat2.h`) and the `errno`s that they
// give.
const RESOLVE_NO_XDEV: u64 = 0x01;
const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
const RESOLVE_NO_SYMLINKS: u64 = 0x04;
const RESOLVE_CACHED: u64 = 0x20;
const EXDEV: isize = 18;
const ELOOP: isize = 40;
const EAGAIN: isize = 11;

/// `struct OpenHow`: three `unsigned long long`s, with `resolve` at 16.
const OPEN_HOW_SIZE: usize = 24;
const OPEN_HOW_FLAGS: usize = 0;
const OPEN_HOW_MODE: usize = 8;
const OPEN_HOW_RESOLVE: usize = 16;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_dev` at 0 and `st_ino`
/// at 8.
const STAT_SIZE: usize = 144;
const ST_DEV: usize = 0;
const ST_INO: usize = 8;

/// `ExpectContents`'s `char buffer[64]`.
const CONTENTS_BUFFER: usize = 64;

/// The prefix of `link_`.
const PROC_SELF_FD: &[u8] = b"/proc/self/fd/";

/// `/proc`.
const PROC: &[u8] = b"/proc";

/// Room for each of `mounts_`, `files_`, `directories_` and `extra_fds_`: at
/// most 3 are used.
const LIST_MAX: usize = 4;

/// `std::to_string(n)`: `n` in decimal, at the start of `out`; returns how many
/// digits it wrote.
fn decimal(out: &mut [u8], n: usize) -> usize {
    let mut digits = [0u8; 20];
    let mut len = 0;
    let mut value = n;
    loop {
        digits[len] = b'0' + (value % 10) as u8;
        value /= 10;
        len += 1;
        if value == 0 {
            break;
        }
    }
    for i in 0..len {
        out[i] = digits[len - 1 - i];
    }
    len
}

/// The path `parts`, one after the other, as a C string in user memory.
fn join(m: &mut User, parts: &[&[u8]]) -> UPtr<u8> {
    let len: usize = parts.iter().map(|part| part.len()).sum();
    let at = m.room::<u8>(len + 1);
    let mut offset = 0;
    for &part in parts {
        at.at(offset).put(part);
        offset += part.len();
    }
    at.at(offset).store(0);
    at
}

/// `base + suffix`: the C string at `base`, then `suffix`, then a zero, in user
/// memory.
fn appended(m: &mut User, base: UPtr<u8>, suffix: &[u8]) -> UPtr<u8> {
    let mut base_len = 0;
    while base.at(base_len).load() != 0 {
        base_len += 1;
    }
    let at = m.room::<u8>(base_len + suffix.len() + 1);
    for i in 0..base_len {
        at.at(i).store(base.at(i).load());
    }
    at.at(base_len).put(suffix);
    at.at(base_len + suffix.len()).store(0);
    at
}

/// `ExpectContents`: the file at `path` holds `text`, and nothing more.
fn expect_contents(m: &mut User, path: UPtr<u8>, text: &str) {
    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, path.0, O_RDONLY, 0]));
    let buffer = m.room::<u8>(CONTENTS_BUFFER);
    let count = syscall(READ, &[fd, buffer.0, CONTENTS_BUFFER]);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(count, text.len() as isize);
    assert!(buffer.holds(text.as_bytes()));
}

/// `ExpectSame`: `stat` of the two paths agrees on `st_dev` and `st_ino`.
fn expect_same(m: &mut User, actual: UPtr<u8>, expected: UPtr<u8>) {
    let reference = m.room::<u8>(STAT_SIZE);
    let observed = m.room::<u8>(STAT_SIZE);
    let result = syscall(NEWFSTATAT, &[AT_FDCWD as usize, expected.0, reference.0, 0]);
    assert_eq!(
        result, 0,
        "stat of the expected path failed: errno={}",
        -result
    );
    let result = syscall(NEWFSTATAT, &[AT_FDCWD as usize, actual.0, observed.0, 0]);
    assert_eq!(
        result, 0,
        "stat of the actual path failed: errno={}",
        -result
    );
    assert_eq!(
        reference.field::<u64>(ST_DEV).load(),
        observed.field::<u64>(ST_DEV).load()
    );
    assert_eq!(
        reference.field::<u64>(ST_INO).load(),
        observed.field::<u64>(ST_INO).load()
    );
}

/// The fixture of `MagicLinkMountAnchor`: the directory that `mkdtemp` makes,
/// its descriptor and the `/proc/self/fd/<n>` link to it. `TearDown` closes the
/// descriptors, takes down what the test mounted and removes what it made.
struct Fixture {
    /// `directory_`.
    directory: UPtr<u8>,
    /// `link_`.
    link: UPtr<u8>,
    /// `fd_`.
    fd: usize,
    /// `mounts_`, `files_` and `directories_`, in the order of the calls that
    /// made them, and `extra_fds_`.
    mounts: [UPtr<u8>; LIST_MAX],
    mounts_len: usize,
    files: [UPtr<u8>; LIST_MAX],
    files_len: usize,
    directories: [UPtr<u8>; LIST_MAX],
    directories_len: usize,
    extra_fds: [usize; LIST_MAX],
    extra_fds_len: usize,
}

impl Fixture {
    /// `SetUp`.
    fn new(m: &mut User, path: &str) -> Self {
        // `mkdtemp("/tmp/dunitest_magic_anchor_XXXXXX")`: one `mkdir` of the
        // fixed name `AAAAAA`.
        let directory = m.str(path);
        let made = syscall(MKDIR, &[directory, 0o700]);
        assert_eq!(made, 0, "mkdtemp failed: errno={}", -made);
        let fd = ok(syscall(
            OPENAT,
            &[AT_FDCWD as usize, directory, O_PATH | O_DIRECTORY, 0],
        ));
        // `link_ = "/proc/self/fd/" + std::to_string(fd_)`.
        let mut digits = [0u8; 20];
        let digits_len = decimal(&mut digits, fd);
        let link = join(m, &[PROC_SELF_FD, &digits[..digits_len]]);
        Fixture {
            directory: UPtr::new(directory),
            link,
            fd,
            mounts: [UPtr::new(0); LIST_MAX],
            mounts_len: 0,
            files: [UPtr::new(0); LIST_MAX],
            files_len: 0,
            directories: [UPtr::new(0); LIST_MAX],
            directories_len: 0,
            extra_fds: [0; LIST_MAX],
            extra_fds_len: 0,
        }
    }

    /// `directory_ + suffix`.
    fn directory_path(&self, m: &mut User, suffix: &str) -> UPtr<u8> {
        appended(m, self.directory, suffix.as_bytes())
    }

    /// `link_ + suffix`.
    fn link_path(&self, m: &mut User, suffix: &str) -> UPtr<u8> {
        appended(m, self.link, suffix.as_bytes())
    }

    /// `std::to_string(fd_) + suffix`.
    fn fd_path(&self, m: &mut User, suffix: &str) -> UPtr<u8> {
        let mut digits = [0u8; 20];
        let len = decimal(&mut digits, self.fd);
        join(m, &[&digits[..len], suffix.as_bytes()])
    }

    /// `MakeDirectory`.
    fn make_directory(&mut self, path: UPtr<u8>) -> bool {
        if syscall(MKDIR, &[path.0, 0o700]) != 0 {
            return false;
        }
        self.directories[self.directories_len] = path;
        self.directories_len += 1;
        true
    }

    /// `WriteFile`.
    fn write_file(&mut self, m: &mut User, path: UPtr<u8>, text: &str) -> bool {
        let fd = syscall(
            OPENAT,
            &[
                AT_FDCWD as usize,
                path.0,
                O_WRONLY | O_CREAT | O_TRUNC,
                0o600,
            ],
        );
        if fd < 0 {
            return false;
        }
        self.files[self.files_len] = path;
        self.files_len += 1;
        let bytes = m.bytes(text.as_bytes());
        let written = syscall(WRITE, &[fd as usize, bytes.0, text.len()]);
        let closed = syscall(CLOSE, &[fd as usize]);
        written == text.len() as isize && closed == 0
    }

    /// `MakeSymlink`.
    fn make_symlink(&mut self, m: &mut User, target: &str, path: UPtr<u8>) -> bool {
        let target = m.str(target);
        if syscall(SYMLINK, &[target, path.0]) != 0 {
            return false;
        }
        self.files[self.files_len] = path;
        self.files_len += 1;
        true
    }

    /// `MountTmpfs`.
    fn mount_tmpfs(&mut self, m: &mut User, path: UPtr<u8>) -> bool {
        let tmpfs = m.str("tmpfs");
        if syscall(MOUNT, &[tmpfs, path.0, tmpfs, 0, 0]) != 0 {
            return false;
        }
        self.mounts[self.mounts_len] = path;
        self.mounts_len += 1;
        true
    }

    /// `HoldDirectory`.
    fn hold_directory(&mut self, m: &mut User, path: UPtr<u8>) -> UPtr<u8> {
        let fd = ok(syscall(
            OPENAT,
            &[AT_FDCWD as usize, path.0, O_PATH | O_DIRECTORY, 0],
        ));
        self.extra_fds[self.extra_fds_len] = fd;
        self.extra_fds_len += 1;
        let mut digits = [0u8; 20];
        let len = decimal(&mut digits, fd);
        join(m, &[PROC_SELF_FD, &digits[..len]])
    }
}

impl Drop for Fixture {
    /// `TearDown`.
    fn drop(&mut self) {
        for i in 0..self.extra_fds_len {
            syscall(CLOSE, &[self.extra_fds[i]]);
        }
        // `if (fd_ >= 0) close(fd_)`: `SetUp` asserts that it is.
        syscall(CLOSE, &[self.fd]);
        for i in (0..self.mounts_len).rev() {
            let result = syscall(UMOUNT2, &[self.mounts[i].0, 0]);
            assert_eq!(result, 0, "umount failed: errno={}", -result);
        }
        for i in 0..self.files_len {
            syscall(UNLINK, &[self.files[i].0]);
        }
        for i in (0..self.directories_len).rev() {
            syscall(RMDIR, &[self.directories[i].0]);
        }
        syscall(RMDIR, &[self.directory.0]);
    }
}

/// `MagicLinkMountAnchor.DotPreservesDirectory`.
fn dot_preserves_directory(m: &mut User) {
    let f = Fixture::new(m, "/tmp/dunitest_magic_anchor_AAAAAA");
    let dot = f.link_path(m, "/.");
    expect_same(m, dot, f.directory);
}

/// `MagicLinkMountAnchor.DotDotUsesTargetParent`.
fn dot_dot_uses_target_parent(m: &mut User) {
    let f = Fixture::new(m, "/tmp/dunitest_magic_anchor_BBBBBB");
    let parent = f.directory_path(m, "/..");
    let dotdot = f.link_path(m, "/..");
    expect_same(m, dotdot, parent);
}

/// `MagicLinkMountAnchor.RepeatedDotsPreserveDirectory`.
fn repeated_dots_preserve_directory(m: &mut User) {
    let f = Fixture::new(m, "/tmp/dunitest_magic_anchor_CCCCCC");
    let dots = f.link_path(m, "/././.");
    expect_same(m, dots, f.directory);
}

/// `MagicLinkMountAnchor.FirstChildFollowsExistingMount`.
fn first_child_follows_existing_mount(m: &mut User) {
    // The fixture is here for its `SetUp` and `TearDown`: the test itself
    // opens `/` and looks at `/proc` through a descriptor of it.
    let _fixture = Fixture::new(m, "/tmp/dunitest_magic_anchor_DDDDDD");
    let slash = m.str("/");
    let root = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, slash, O_PATH | O_DIRECTORY, 0],
    ));
    // `"/proc/self/fd/" + std::to_string(root) + "/proc"`.
    let mut digits = [0u8; 20];
    let len = decimal(&mut digits, root);
    let child = join(m, &[PROC_SELF_FD, &digits[..len], PROC]);
    let proc = UPtr::<u8>::new(m.str("/proc"));
    expect_same(m, child, proc);
    assert_eq!(syscall(CLOSE, &[root]), 0);
}

/// `MagicLinkMountAnchor.CoveredTargetKeepsOriginalDirectory`.
fn covered_target_keeps_original_directory(m: &mut User) {
    let mut f = Fixture::new(m, "/tmp/dunitest_magic_anchor_EEEEEE");
    let marker = f.directory_path(m, "/marker");
    assert!(f.write_file(m, marker, "original"));
    let directory = f.directory;
    assert!(f.mount_tmpfs(m, directory), "mounting tmpfs failed");
    let marker = f.directory_path(m, "/marker");
    assert!(f.write_file(m, marker, "cover"));
    expect_contents(m, marker, "cover");
    let link_marker = f.link_path(m, "/marker");
    expect_contents(m, link_marker, "original");
    let dots_marker = f.link_path(m, "/././marker");
    expect_contents(m, dots_marker, "original");
    let dots = f.link_path(m, "/.///");
    expect_same(m, dots, f.link);
}

/// `MagicLinkMountAnchor.RelativeSymlinkRetainsOriginalCursor`.
fn relative_symlink_retains_original_cursor(m: &mut User) {
    let mut f = Fixture::new(m, "/tmp/dunitest_magic_anchor_FFFFFF");
    let marker = f.directory_path(m, "/marker");
    assert!(f.write_file(m, marker, "original"));
    let relative = f.directory_path(m, "/relative");
    assert!(f.make_symlink(m, ".", relative));
    let directory = f.directory;
    assert!(f.mount_tmpfs(m, directory), "mounting tmpfs failed");
    let marker = f.directory_path(m, "/marker");
    assert!(f.write_file(m, marker, "cover"));
    let link_marker = f.link_path(m, "/relative/marker");
    expect_contents(m, link_marker, "original");
    let link_relative = f.link_path(m, "/relative");
    expect_same(m, link_relative, f.link);
}

/// `MagicLinkMountAnchor.AbsoluteSymlinkSelectsProcessRoot`.
fn absolute_symlink_selects_process_root(m: &mut User) {
    let mut f = Fixture::new(m, "/tmp/dunitest_magic_anchor_GGGGGG");
    let absolute = f.directory_path(m, "/absolute");
    assert!(f.make_symlink(m, "/proc", absolute));
    let directory = f.directory;
    assert!(f.mount_tmpfs(m, directory), "mounting tmpfs failed");
    let link_absolute = f.link_path(m, "/absolute");
    let proc = UPtr::<u8>::new(m.str("/proc"));
    expect_same(m, link_absolute, proc);
    let link_self = f.link_path(m, "/absolute/self");
    let proc_self = UPtr::<u8>::new(m.str("/proc/self"));
    expect_same(m, link_self, proc_self);
}

/// `MagicLinkMountAnchor.FirstChildFollowsStackedMountsBelowCoveredTarget`.
fn first_child_follows_stacked_mounts_below_covered_target(m: &mut User) {
    let mut f = Fixture::new(m, "/tmp/dunitest_magic_anchor_HHHHHH");
    let child = f.directory_path(m, "/child");
    assert!(f.make_directory(child));
    assert!(f.mount_tmpfs(m, child), "mounting tmpfs failed");
    let child_marker = f.directory_path(m, "/child/marker");
    assert!(f.write_file(m, child_marker, "lower mount"));
    assert!(f.mount_tmpfs(m, child), "mounting tmpfs failed");
    let child_marker = f.directory_path(m, "/child/marker");
    assert!(f.write_file(m, child_marker, "top mount"));
    let retained_child = f.hold_directory(m, child);
    let directory = f.directory;
    assert!(f.mount_tmpfs(m, directory), "mounting tmpfs failed");
    let link_child = f.link_path(m, "/child");
    expect_same(m, link_child, retained_child);
    let link_child_dot = f.link_path(m, "/./child/.");
    expect_same(m, link_child_dot, retained_child);
    let link_child_marker = f.link_path(m, "/child/marker");
    expect_contents(m, link_child_marker, "top mount");
}

/// `MagicLinkMountAnchor.DotDotFollowsMountOnParentResult`.
fn dot_dot_follows_mount_on_parent_result(m: &mut User) {
    let mut f = Fixture::new(m, "/tmp/dunitest_magic_anchor_IIIIII");
    let child = f.directory_path(m, "/child");
    assert!(f.make_directory(child));
    let retained_child = f.hold_directory(m, child);
    let directory = f.directory;
    assert!(f.mount_tmpfs(m, directory), "mounting tmpfs failed");
    let marker = f.directory_path(m, "/marker");
    assert!(f.write_file(m, marker, "parent cover"));
    let dotdot = appended(m, retained_child, b"/..");
    expect_same(m, dotdot, f.directory);
    let marker = appended(m, retained_child, b"/../marker");
    expect_contents(m, marker, "parent cover");
}

/// `MagicLinkMountAnchor.DotDotLeavesMountRoot`.
fn dot_dot_leaves_mount_root(m: &mut User) {
    let mut f = Fixture::new(m, "/tmp/dunitest_magic_anchor_JJJJJJ");
    let child = f.directory_path(m, "/child");
    assert!(f.make_directory(child));
    assert!(f.mount_tmpfs(m, child), "mounting tmpfs failed");
    let retained_child = f.hold_directory(m, child);
    let dotdot = appended(m, retained_child, b"/..");
    expect_same(m, dotdot, f.directory);
}

/// `MagicLinkMountAnchor.OpenAt2RestrictionsRemainEffective`.
fn open_at2_restrictions_remain_effective(m: &mut User) {
    let f = Fixture::new(m, "/tmp/dunitest_magic_anchor_KKKKKK");
    let dot = f.link_path(m, "/.");
    let cases: [(u64, isize); 4] = [
        (RESOLVE_NO_XDEV, EXDEV),
        (RESOLVE_NO_MAGICLINKS, ELOOP),
        (RESOLVE_NO_SYMLINKS, ELOOP),
        (RESOLVE_CACHED, EAGAIN),
    ];
    for &(resolve, error) in &cases {
        let how = m.room::<u8>(OPEN_HOW_SIZE);
        how.field::<u64>(OPEN_HOW_FLAGS)
            .store((O_PATH | O_DIRECTORY) as u64);
        how.field::<u64>(OPEN_HOW_MODE).store(0);
        how.field::<u64>(OPEN_HOW_RESOLVE).store(resolve);
        let fd = syscall(OPENAT2, &[AT_FDCWD as usize, dot.0, how.0, OPEN_HOW_SIZE]);
        if fd >= 0 {
            syscall(CLOSE, &[fd as usize]);
        }
        assert_eq!(fd, -error, "resolve={resolve:#x}");
    }
    let procfd = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/proc/self/fd"),
            O_PATH | O_DIRECTORY,
            0,
        ],
    ));
    let how = m.room::<u8>(OPEN_HOW_SIZE);
    how.field::<u64>(OPEN_HOW_FLAGS)
        .store((O_PATH | O_DIRECTORY) as u64);
    how.field::<u64>(OPEN_HOW_MODE).store(0);
    how.field::<u64>(OPEN_HOW_RESOLVE).store(RESOLVE_NO_XDEV);
    // `std::to_string(fd_) + "/."`.
    let relative = f.fd_path(m, "/.");
    let result = syscall(OPENAT2, &[procfd, relative.0, how.0, OPEN_HOW_SIZE]);
    if result >= 0 {
        syscall(CLOSE, &[result as usize]);
    }
    assert_eq!(syscall(CLOSE, &[procfd]), 0);
    assert_eq!(result, -EXDEV);
}

pub fn main() {
    let mut m = User::new(0x8000);
    dot_preserves_directory(&mut m);
    dot_dot_uses_target_parent(&mut m);
    repeated_dots_preserve_directory(&mut m);
    first_child_follows_existing_mount(&mut m);
    covered_target_keeps_original_directory(&mut m);
    relative_symlink_retains_original_cursor(&mut m);
    absolute_symlink_selects_process_root(&mut m);
    first_child_follows_stacked_mounts_below_covered_target(&mut m);
    dot_dot_follows_mount_on_parent_result(&mut m);
    dot_dot_leaves_mount_root(&mut m);
    open_at2_restrictions_remain_effective(&mut m);
    exit_group(0)
}
