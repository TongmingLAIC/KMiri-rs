//! DragonOS, `overlayfs_mount_validation.cc`: what an `overlay` mount accepts
//! and rejects. Missing or empty `lowerdir`, `upperdir` and `workdir`, empty
//! `lowerdir` components, too many of them (501) and a `lowerdir` that is not a
//! directory fail with `EINVAL`, as do an `upperdir` that is the `workdir`, that
//! is inside it or that contains it; a lower layer that is the `upperdir`, the
//! `workdir` or another lower layer fails with `ELOOP`; a lower directory that
//! is aliased by a bind mount fails with `EINVAL` or `ELOOP`; and the valid
//! single and multiple `lowerdir` mounts succeed, with the merged directory
//! showing the files of the lower layers.
//! From `overlayfs_mount_validation.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const GETPID: usize = 39;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const GETDENTS64: usize = 217;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;

// The flags of the calls (`fcntl.h`, `sys/mount.h`, `sys/stat.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_CREAT: usize = 0x40;
const O_TRUNC: usize = 0x200;
const O_NONBLOCK: usize = 0x800;
const O_DIRECTORY: usize = 0x10000;
const O_CLOEXEC: usize = 0x80000;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;
const MS_BIND: usize = 4096;
const MNT_DETACH: usize = 2;
const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;

// The errors that the test expects.
const EINVAL: isize = 22;
const ELOOP: isize = 40;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at offset 24.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;

/// The buffer of `opendir`, and of the `fread` of `read_text`.
const DIRENT_BUFFER: usize = 32768;
const READ_BUFFER: usize = 4096;

/// A path of the test, and the options of a mount.
const PATH_CAP: usize = 128;
const OPTION_CAP: usize = 2048;

/// A name of a directory entry, and the entries of one `getdents64` batch.
const NAME_CAP: usize = 64;
const ENTRY_CAP: usize = 32;

/// The bind mounts that the test makes: one, in the sixth test.
const BIND_CAP: usize = 4;

/// A C string in user memory, with its length: the `std::string` of the C.
#[derive(Clone, Copy)]
struct Text {
    at: UPtr<u8>,
    len: usize,
    cap: usize,
}

impl Text {
    fn new(m: &mut User, cap: usize) -> Self {
        let at = m.room::<u8>(cap);
        at.store(0);
        Text { at, len: 0, cap }
    }

    /// Appends `bytes`; the string stays null-terminated.
    fn push(&mut self, bytes: &[u8]) {
        assert!(self.len + bytes.len() < self.cap, "string buffer too small");
        self.at.at(self.len).put(bytes);
        self.len += bytes.len();
        self.at.at(self.len).store(0);
    }

    /// Appends another string of user memory, a block at a time.
    fn push_text(&mut self, other: &Text) {
        let mut at = 0;
        while at < other.len {
            let n = (other.len - at).min(128);
            let mut block = [0u8; 128];
            other.at.at(at).get(&mut block[..n]);
            self.push(&block[..n]);
            at += n;
        }
    }

    /// `std::to_string(n)`.
    fn push_decimal(&mut self, mut value: usize) {
        let mut digits = [0u8; 20];
        let mut n = 0;
        loop {
            digits[n] = b'0' + (value % 10) as u8;
            n += 1;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        while n > 0 {
            n -= 1;
            self.push(&[digits[n]]);
        }
    }

    /// The address of the C string.
    fn ptr(&self) -> usize {
        self.at.0
    }
}

/// The buffers that the helpers share: one `struct stat`, the buffer of
/// `opendir`, and the buffer of `fread`.
#[derive(Clone, Copy)]
struct Bufs {
    stat: UPtr<u8>,
    dirents: UPtr<u8>,
    read: UPtr<u8>,
}

/// `join_path(dir, name)`: `dir + "/" + name`.
fn join(m: &mut User, dir: &Text, name: &[u8]) -> Text {
    let mut path = Text::new(m, PATH_CAP);
    path.push_text(dir);
    path.push(b"/");
    path.push(name);
    path
}

/// `ensure_dir`: whether `path` is a directory, made one if it is missing.
fn ensure_dir(b: Bufs, path: usize) -> isize {
    if syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, b.stat.0, 0]) == 0 {
        let mode = b.stat.field::<u32>(ST_MODE).load();
        return if mode & S_IFMT == S_IFDIR { 0 } else { -1 };
    }
    syscall(MKDIR, &[path, 0o755])
}

/// `write_text`: `fopen(path, "w")`, `fputs(text, file)`, `fclose(file)`.
fn write_text(m: &mut User, b: Bufs, path: usize, text: &[u8]) -> isize {
    let fd = syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_WRONLY | O_CREAT | O_TRUNC, 0o666],
    );
    if fd < 0 {
        return -1;
    }
    syscall(FSTAT, &[fd as usize, b.stat.0]);
    let bytes = m.bytes(text);
    // The C's text stays in the buffer of the stream until `fclose` writes it,
    // whose result is ignored.
    syscall(WRITE, &[fd as usize, bytes.0, text.len()]);
    syscall(CLOSE, &[fd as usize]);
    0
}

/// `read_text`: `fopen(path, "r")`, `fread(buf, 1, 127, file)`, `fclose(file)`.
fn read_text(b: Bufs, path: usize) -> usize {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    if fd < 0 {
        return 0;
    }
    syscall(FSTAT, &[fd as usize, b.stat.0]);
    let mut total = 0;
    while total < 127 {
        let n = syscall(READ, &[fd as usize, b.read.0 + total, READ_BUFFER - total]);
        if n <= 0 {
            break;
        }
        total = (total + n as usize).min(127);
    }
    syscall(CLOSE, &[fd as usize]);
    total
}

/// One record of a `getdents64` buffer: its length, and the length of its name.
fn entry(
    buf: UPtr<u8>,
    offset: usize,
    end: usize,
    name: &mut [u8; NAME_CAP],
) -> Option<(usize, usize)> {
    if offset + 20 > end {
        return None;
    }
    let reclen = buf.field::<u16>(offset + 16).load() as usize;
    if reclen < 20 || offset + reclen > end {
        return None;
    }
    let take = (reclen - 19).min(NAME_CAP);
    buf.at(offset + 19).get(&mut name[..take]);
    let mut len = 0;
    while len < take && name[len] != 0 {
        len += 1;
    }
    if len == take {
        return None;
    }
    Some((reclen, len))
}

/// The names of one `getdents64` batch, copied out of the buffer before the
/// recursion overwrites it.
struct Names {
    bytes: [[u8; NAME_CAP]; ENTRY_CAP],
    lens: [usize; ENTRY_CAP],
    len: usize,
}

impl Names {
    fn new() -> Self {
        Names {
            bytes: [[0; NAME_CAP]; ENTRY_CAP],
            lens: [0; ENTRY_CAP],
            len: 0,
        }
    }

    fn parse(&mut self, buf: UPtr<u8>, end: usize) {
        let mut offset = 0;
        while self.len < ENTRY_CAP {
            let i = self.len;
            let mut name = [0u8; NAME_CAP];
            let Some((reclen, name_len)) = entry(buf, offset, end, &mut name) else {
                break;
            };
            self.bytes[i] = name;
            self.lens[i] = name_len;
            self.len += 1;
            offset += reclen;
        }
    }

    fn get(&self, i: usize) -> &[u8] {
        &self.bytes[i][..self.lens[i]]
    }
}

/// `count_entries`: the entries of `path` other than `.` and `..`.
fn count_entries(b: Bufs, path: usize) -> isize {
    let fd = syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            path,
            O_RDONLY | O_NONBLOCK | O_CLOEXEC | O_DIRECTORY,
            0,
        ],
    );
    if fd < 0 {
        return -1;
    }
    syscall(FSTAT, &[fd as usize, b.stat.0]);
    let mut count = 0;
    loop {
        let n = syscall(GETDENTS64, &[fd as usize, b.dirents.0, DIRENT_BUFFER]);
        if n <= 0 {
            break;
        }
        let mut names = Names::new();
        names.parse(b.dirents, n as usize);
        for i in 0..names.len {
            let name = names.get(i);
            if name != b"." && name != b".." {
                count += 1;
            }
        }
    }
    syscall(CLOSE, &[fd as usize]);
    count
}

/// `remove_recursive`: `lstat`; for a directory `opendir`, `readdir` with the
/// recursion into every other entry, `closedir`, `rmdir`.
fn remove_recursive(m: &mut User, b: Bufs, path: &Text) {
    if syscall(
        NEWFSTATAT,
        &[AT_FDCWD as usize, path.ptr(), b.stat.0, AT_SYMLINK_NOFOLLOW],
    ) != 0
    {
        return;
    }
    let mode = b.stat.field::<u32>(ST_MODE).load();
    if mode & S_IFMT != S_IFDIR {
        syscall(UNLINK, &[path.ptr()]);
        return;
    }
    let fd = syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            path.ptr(),
            O_RDONLY | O_NONBLOCK | O_CLOEXEC | O_DIRECTORY,
            0,
        ],
    );
    if fd >= 0 {
        let fd = fd as usize;
        syscall(FSTAT, &[fd, b.stat.0]);
        loop {
            let n = syscall(GETDENTS64, &[fd, b.dirents.0, DIRENT_BUFFER]);
            if n <= 0 {
                break;
            }
            let mut names = Names::new();
            names.parse(b.dirents, n as usize);
            for i in 0..names.len {
                let name = names.get(i);
                if name == b"." || name == b".." {
                    continue;
                }
                let child = join(m, path, name);
                remove_recursive(m, b, &child);
            }
        }
        syscall(CLOSE, &[fd]);
    }
    syscall(RMDIR, &[path.ptr()]);
}

/// `options`: `lowerdir=<lower>,upperdir=<upper>,workdir=<work>`.
fn options(m: &mut User, lower: &Text, upper: &Text, work: &Text) -> Text {
    let mut data = Text::new(m, OPTION_CAP);
    data.push(b"lowerdir=");
    data.push_text(lower);
    data.push(b",upperdir=");
    data.push_text(upper);
    data.push(b",workdir=");
    data.push_text(work);
    data
}

/// `repeated_lowerdirs`: `dir`, `count` times, joined by `:` (the caller makes
/// the options of it).
fn repeated_lowerdirs(m: &mut User, dir: &[u8], count: usize) -> Text {
    let mut lower = Text::new(m, OPTION_CAP);
    lower.push(dir);
    for _ in 1..count {
        lower.push(b":");
        lower.push(dir);
    }
    lower
}

/// `OverlayMountValidationEnv`: the directories of one test case.
struct Env {
    root: Text,
    upper: Text,
    upper_sibling: Text,
    upper_child_work: Text,
    work: Text,
    upper_in_work: Text,
    lower1: Text,
    lower1_child: Text,
    lower2: Text,
    merged: Text,
    lower_file: Text,
    bind_mounts: [Option<Text>; BIND_CAP],
    bind_len: usize,
    mounted: bool,
}

impl Env {
    /// The constructor: `/tmp/<name>_<pid>` and its subdirectories.
    fn new(m: &mut User, name: &[u8]) -> Self {
        let pid = syscall(GETPID, &[]) as usize;
        let mut root = Text::new(m, PATH_CAP);
        root.push(b"/tmp/");
        root.push(name);
        root.push(b"_");
        root.push_decimal(pid);

        let upper = join(m, &root, b"u");
        let upper_sibling = join(m, &root, b"u2");
        let upper_child_work = join(m, &upper, b"w");
        let work = join(m, &root, b"w");
        let upper_in_work = join(m, &work, b"u");
        let lower1 = join(m, &root, b"l1");
        let lower1_child = join(m, &lower1, b"child");
        let lower2 = join(m, &root, b"l2");
        let merged = join(m, &root, b"m");
        let lower_file = join(m, &root, b"lower_file");

        Env {
            root,
            upper,
            upper_sibling,
            upper_child_work,
            work,
            upper_in_work,
            lower1,
            lower1_child,
            lower2,
            merged,
            lower_file,
            bind_mounts: [None; BIND_CAP],
            bind_len: 0,
            mounted: false,
        }
    }

    /// `prepare`: the directories and the file that is not a directory.
    fn prepare(&self, m: &mut User, b: Bufs) {
        let mut tmp = Text::new(m, PATH_CAP);
        tmp.push(b"/tmp");
        assert_eq!(ensure_dir(b, tmp.ptr()), 0);
        assert_eq!(ensure_dir(b, self.root.ptr()), 0);
        assert_eq!(ensure_dir(b, self.upper.ptr()), 0);
        assert_eq!(ensure_dir(b, self.upper_sibling.ptr()), 0);
        assert_eq!(ensure_dir(b, self.upper_child_work.ptr()), 0);
        assert_eq!(ensure_dir(b, self.work.ptr()), 0);
        assert_eq!(ensure_dir(b, self.upper_in_work.ptr()), 0);
        assert_eq!(ensure_dir(b, self.lower1.ptr()), 0);
        assert_eq!(ensure_dir(b, self.lower1_child.ptr()), 0);
        assert_eq!(ensure_dir(b, self.lower2.ptr()), 0);
        assert_eq!(ensure_dir(b, self.merged.ptr()), 0);
        assert_eq!(
            write_text(m, b, self.lower_file.ptr(), b"not a directory"),
            0
        );
    }

    /// `bind_mount`: a bind mount of `source` on `target`.
    fn bind_mount(&mut self, source: &Text, target: &Text) {
        assert_eq!(
            syscall(MOUNT, &[source.ptr(), target.ptr(), 0, MS_BIND, 0]),
            0
        );
        self.bind_mounts[self.bind_len] = Some(*target);
        self.bind_len += 1;
    }

    /// `cleanup_mount`: the overlay mount, taken down if it is still there.
    fn cleanup_mount(&mut self) {
        if !self.mounted {
            return;
        }
        if syscall(UMOUNT2, &[self.merged.ptr(), 0]) != 0 {
            syscall(UMOUNT2, &[self.merged.ptr(), MNT_DETACH]);
        }
        self.mounted = false;
    }

    /// `cleanup_bind_mounts`: the bind mounts, in reverse order.
    fn cleanup_bind_mounts(&mut self) {
        while self.bind_len > 0 {
            self.bind_len -= 1;
            if let Some(target) = self.bind_mounts[self.bind_len] {
                if syscall(UMOUNT2, &[target.ptr(), 0]) != 0 {
                    syscall(UMOUNT2, &[target.ptr(), MNT_DETACH]);
                }
            }
        }
    }

    /// `expect_mount_errno`: the counts before and after do not change, and
    /// the mount fails with `expected`.
    fn expect_mount_errno(&mut self, m: &mut User, b: Bufs, data: Option<usize>, expected: isize) {
        let paths = [
            self.upper.ptr(),
            self.work.ptr(),
            self.lower1.ptr(),
            self.lower2.ptr(),
            self.merged.ptr(),
        ];
        let mut before = [0isize; 5];
        for i in 0..5 {
            before[i] = count_entries(b, paths[i]);
        }

        let overlay = m.str("overlay");
        let ret = syscall(
            MOUNT,
            &[overlay, self.merged.ptr(), overlay, 0, data.unwrap_or(0)],
        );
        if ret == 0 {
            self.mounted = true;
            self.cleanup_mount();
        }
        assert_ne!(ret, 0, "mount unexpectedly succeeded");
        assert_eq!(-ret, expected, "unexpected errno");

        for i in 0..5 {
            assert_eq!(
                count_entries(b, paths[i]),
                before[i],
                "invalid mount changed a directory"
            );
        }
    }

    /// `expect_mount_ok`: the mount succeeds and stays.
    fn expect_mount_ok(&mut self, m: &mut User, data: &Text) {
        assert!(!self.mounted);
        let overlay = m.str("overlay");
        assert_eq!(
            syscall(MOUNT, &[overlay, self.merged.ptr(), overlay, 0, data.ptr()]),
            0
        );
        self.mounted = true;
    }

    /// `expect_umount_ok`: the mount is taken down.
    fn expect_umount_ok(&mut self) {
        assert!(self.mounted);
        assert_eq!(syscall(UMOUNT2, &[self.merged.ptr(), 0]), 0);
        self.mounted = false;
    }

    /// The destructor: the mounts, then the directories and the file.
    fn destroy(&mut self, m: &mut User, b: Bufs) {
        self.cleanup_mount();
        self.cleanup_bind_mounts();
        remove_recursive(m, b, &self.upper);
        remove_recursive(m, b, &self.upper_sibling);
        remove_recursive(m, b, &self.work);
        remove_recursive(m, b, &self.lower1);
        remove_recursive(m, b, &self.lower2);
        syscall(UNLINK, &[self.lower_file.ptr()]);
        syscall(RMDIR, &[self.merged.ptr()]);
        syscall(RMDIR, &[self.root.ptr()]);
    }
}

/// `OverlayFsMountValidation.RejectsMissingAndEmptyOptions`.
fn rejects_missing_and_empty_options(m: &mut User, b: Bufs) {
    let mut env = Env::new(m, b"overlayfs_mount_missing");
    env.prepare(m, b);

    env.expect_mount_errno(m, b, None, EINVAL);

    let empty = Text::new(m, 1);
    env.expect_mount_errno(m, b, Some(empty.ptr()), EINVAL);

    let data = m.str("lowerdir=/tmp,workdir=/tmp");
    env.expect_mount_errno(m, b, Some(data), EINVAL);

    let data = m.str("lowerdir=/tmp,upperdir=/tmp");
    env.expect_mount_errno(m, b, Some(data), EINVAL);

    let data = m.str("upperdir=/tmp,workdir=/tmp");
    env.expect_mount_errno(m, b, Some(data), EINVAL);

    let data = options(m, &env.lower1, &empty, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), EINVAL);

    let data = options(m, &empty, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), EINVAL);

    let data = options(m, &env.lower1, &env.upper, &empty);
    env.expect_mount_errno(m, b, Some(data.ptr()), EINVAL);

    env.destroy(m, b);
}

/// `OverlayFsMountValidation.RejectsInvalidLowerdirComponentsAndTypes`.
fn rejects_invalid_lowerdir_components_and_types(m: &mut User, b: Bufs) {
    let mut env = Env::new(m, b"overlayfs_mount_lower");
    env.prepare(m, b);

    let mut lower = Text::new(m, PATH_CAP);
    lower.push_text(&env.lower1);
    lower.push(b":");
    let data = options(m, &lower, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), EINVAL);

    let mut lower = Text::new(m, PATH_CAP);
    lower.push(b":");
    lower.push_text(&env.lower1);
    let data = options(m, &lower, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), EINVAL);

    let mut lower = Text::new(m, PATH_CAP);
    lower.push_text(&env.lower1);
    lower.push(b"::");
    lower.push_text(&env.lower2);
    let data = options(m, &lower, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), EINVAL);

    let lower = repeated_lowerdirs(m, b"/", 501);
    let data = options(m, &lower, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), EINVAL);

    let data = options(m, &env.lower_file, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), EINVAL);

    env.destroy(m, b);
}

/// `OverlayFsMountValidation.RejectsUpperWorkOverlap`.
fn rejects_upper_work_overlap(m: &mut User, b: Bufs) {
    let mut env = Env::new(m, b"overlayfs_mount_overlap");
    env.prepare(m, b);

    let data = options(m, &env.lower1, &env.upper, &env.upper);
    env.expect_mount_errno(m, b, Some(data.ptr()), EINVAL);

    let mut upper_dot = Text::new(m, PATH_CAP);
    upper_dot.push_text(&env.upper);
    upper_dot.push(b"/.");
    let data = options(m, &env.lower1, &env.upper, &upper_dot);
    env.expect_mount_errno(m, b, Some(data.ptr()), EINVAL);

    let data = options(m, &env.lower1, &env.upper, &env.upper_child_work);
    env.expect_mount_errno(m, b, Some(data.ptr()), EINVAL);

    let data = options(m, &env.lower1, &env.upper_in_work, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), EINVAL);

    env.destroy(m, b);
}

/// `OverlayFsMountValidation.RejectsLowerUpperWorkOverlap`.
fn rejects_lower_upper_work_overlap(m: &mut User, b: Bufs) {
    let mut env = Env::new(m, b"overlayfs_mount_lower_overlap");
    env.prepare(m, b);

    let data = options(m, &env.upper, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), ELOOP);

    let data = options(m, &env.work, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), ELOOP);

    let data = options(m, &env.upper_child_work, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), ELOOP);

    let data = options(m, &env.upper_in_work, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), ELOOP);

    env.destroy(m, b);
}

/// `OverlayFsMountValidation.RejectsLowerLayerOverlap`.
fn rejects_lower_layer_overlap(m: &mut User, b: Bufs) {
    let mut env = Env::new(m, b"overlayfs_mount_lower_layer_overlap");
    env.prepare(m, b);

    let mut lower = Text::new(m, PATH_CAP);
    lower.push_text(&env.lower1);
    lower.push(b":");
    lower.push_text(&env.lower1);
    let data = options(m, &lower, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), ELOOP);

    let mut lower = Text::new(m, PATH_CAP);
    lower.push_text(&env.lower1);
    lower.push(b":");
    lower.push_text(&env.lower1_child);
    let data = options(m, &lower, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), ELOOP);

    let mut lower = Text::new(m, PATH_CAP);
    lower.push_text(&env.lower1_child);
    lower.push(b":");
    lower.push_text(&env.lower1);
    let data = options(m, &lower, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), ELOOP);

    env.destroy(m, b);
}

/// `OverlayFsMountValidation.RejectsBindMountedLowerAlias`.
fn rejects_bind_mounted_lower_alias(m: &mut User, b: Bufs) {
    let mut env = Env::new(m, b"overlayfs_mount_bind_lower_alias");
    env.prepare(m, b);

    let upper = join(m, &env.lower1, b"upper");
    assert_eq!(ensure_dir(b, upper.ptr()), 0);
    let work = join(m, &env.lower1, b"work");
    assert_eq!(ensure_dir(b, work.ptr()), 0);

    let source = env.lower1;
    let target = env.lower2;
    env.bind_mount(&source, &target);

    let alias_work = join(m, &env.lower2, b"work");
    let data = options(m, &env.lower1, &upper, &alias_work);
    env.expect_mount_errno(m, b, Some(data.ptr()), EINVAL);

    let mut lower = Text::new(m, PATH_CAP);
    lower.push_text(&env.lower1);
    lower.push(b":");
    lower.push_text(&env.lower2);
    let data = options(m, &lower, &env.upper, &env.work);
    env.expect_mount_errno(m, b, Some(data.ptr()), ELOOP);

    env.destroy(m, b);
}

/// `OverlayFsMountValidation.AcceptsValidSingleAndMultipleLowerdirs`.
fn accepts_valid_single_and_multiple_lowerdirs(m: &mut User, b: Bufs) {
    let mut env = Env::new(m, b"overlayfs_mount_valid");
    env.prepare(m, b);

    let data = options(m, &env.lower1, &env.upper, &env.upper_sibling);
    env.expect_mount_ok(m, &data);
    env.expect_umount_ok();

    let upper = join(m, &env.lower1, b"upper");
    assert_eq!(ensure_dir(b, upper.ptr()), 0);
    let work = join(m, &env.lower1, b"work");
    assert_eq!(ensure_dir(b, work.ptr()), 0);

    let data = options(m, &env.lower1, &upper, &work);
    env.expect_mount_ok(m, &data);
    env.expect_umount_ok();

    let shared = join(m, &env.lower1, b"shared");
    assert_eq!(write_text(m, b, shared.ptr(), b"lower1"), 0);
    let shared = join(m, &env.lower2, b"shared");
    assert_eq!(write_text(m, b, shared.ptr(), b"lower2"), 0);
    let only2 = join(m, &env.lower2, b"only2");
    assert_eq!(write_text(m, b, only2.ptr(), b"only2"), 0);

    let mut lower = Text::new(m, PATH_CAP);
    lower.push_text(&env.lower1);
    lower.push(b":");
    lower.push_text(&env.lower2);
    let data = options(m, &lower, &env.upper, &env.work);
    env.expect_mount_ok(m, &data);

    let shared = join(m, &env.merged, b"shared");
    let n = read_text(b, shared.ptr());
    let mut text = [0u8; 128];
    b.read.get(&mut text[..n]);
    assert_eq!(&text[..n], b"lower1");

    let only2 = join(m, &env.merged, b"only2");
    let n = read_text(b, only2.ptr());
    b.read.get(&mut text[..n]);
    assert_eq!(&text[..n], b"only2");

    env.expect_umount_ok();
    env.destroy(m, b);
}

pub fn main() {
    let mut m = User::new(0x40000);
    let b = Bufs {
        stat: m.room::<u8>(STAT_SIZE),
        dirents: m.room::<u8>(DIRENT_BUFFER),
        read: m.room::<u8>(READ_BUFFER),
    };
    rejects_missing_and_empty_options(&mut m, b);
    rejects_invalid_lowerdir_components_and_types(&mut m, b);
    rejects_upper_work_overlap(&mut m, b);
    rejects_lower_upper_work_overlap(&mut m, b);
    rejects_lower_layer_overlap(&mut m, b);
    rejects_bind_mounted_lower_alias(&mut m, b);
    accepts_valid_single_and_multiple_lowerdirs(&mut m, b);
    exit_group(0)
}
