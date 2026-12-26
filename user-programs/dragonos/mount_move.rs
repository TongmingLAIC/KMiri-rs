//! DragonOS, `mount_move.cc`: moving a mount with `mount(.., MS_MOVE)`: the
//! top mount of a stack moves and the lower one stays behind; a moved mount
//! covers the target's mount; the children of a moved mount move with it and
//! their `mountinfo` paths change; a move into the moved mount's own descendant
//! fails with `ELOOP`; a move of a directory that is not a mount point, of the
//! namespace root, and of a mount onto a regular file fail with `EINVAL`,
//! `EINVAL` and `ENOTDIR`; a child of a shared parent cannot be moved, and a
//! move into a shared target propagates to the peer. A second `unshare` after a
//! move checks that the copied namespace is consistent.
//! From `mount_move.cc`.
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
const UNSHARE: usize = 272;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;

// The flags of the calls (`fcntl.h`, `sys/mount.h`, `sys/stat.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_CREAT: usize = 0x40;
const O_TRUNC: usize = 0x200;

const CLONE_NEWNS: usize = 0x2_0000;

const MS_MOVE: usize = 0x2000;
const MS_REC: usize = 0x4000;
const MS_BIND: usize = 0x1000;
const MS_PRIVATE: usize = 0x4_0000;
const MS_SHARED: usize = 0x10_0000;

// The errors that the test expects.
const ENOENT: isize = 2;
const ENOTDIR: isize = 20;
const EINVAL: isize = 22;
const ENOTEMPTY: isize = 39;
const ELOOP: isize = 40;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at 24 and
/// `st_blksize` at 56.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;
const ST_BLKSIZE: usize = 56;

const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;

/// The block that `fgets` reads: the `st_blksize` of the file, or `BUFSIZ`.
const BUFSIZ: usize = 8192;
/// `char line[1024]` of `mountinfo_count_mountpoint`.
const LINE: usize = 1024;
/// `char path[256]`, the longest of the test.
const PATH_CAP: usize = 256;
/// `char root_[128]`.
const ROOT_CAP: usize = 128;

/// A C string in user memory, with its length: the `char path[N]` of the C.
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
        assert!(self.len + bytes.len() < self.cap, "path buffer too small");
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

    /// Appends `n` in decimal, as `snprintf(.., "%d", n)` writes it.
    fn push_number(&mut self, mut n: usize) {
        let mut digits = [0u8; 20];
        let mut i = digits.len();
        loop {
            i -= 1;
            digits[i] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        self.push(&digits[i..]);
    }

    /// The address of the C string.
    fn ptr(&self) -> usize {
        self.at.0
    }
}

/// `base + suffix`.
fn join(m: &mut User, base: &Text, suffix: &[u8]) -> Text {
    let mut path = Text::new(m, PATH_CAP);
    path.push_text(base);
    path.push(suffix);
    path
}

/// `base + prefix + n`, as `snprintf(path, size, "%s%s%d", ..)` makes it.
fn join_number(m: &mut User, base: &Text, prefix: &[u8], n: usize) -> Text {
    let mut path = Text::new(m, PATH_CAP);
    path.push_text(base);
    path.push(prefix);
    path.push_number(n);
    path
}

/// The buffers that the tests share: a `struct stat`, the block that `fgets`
/// reads `/proc/self/mountinfo` into, and the `"x"` of `create_marker`.
#[derive(Clone, Copy)]
struct Bufs {
    stat: UPtr<u8>,
    read: UPtr<u8>,
    byte: UPtr<u8>,
}

fn bufs(m: &mut User) -> Bufs {
    Bufs {
        stat: m.room::<u8>(STAT_SIZE),
        read: m.room::<u8>(BUFSIZ),
        byte: m.bytes(b"x"),
    }
}

/// A `struct stat st = {}` of the C: zeroed before the call.
fn zero_stat(b: Bufs) {
    b.stat.put(&[0u8; STAT_SIZE]);
}

/// `ensure_dir`: whether `path` is a directory, made one if it is missing.
fn ensure_dir(b: Bufs, path: usize) -> isize {
    zero_stat(b);
    if syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, b.stat.0, 0]) == 0 {
        let mode = b.stat.field::<u32>(ST_MODE).load();
        return if mode & S_IFMT == S_IFDIR { 0 } else { -1 };
    }
    syscall(MKDIR, &[path, 0o755])
}

/// `path_exists`: `stat(path, &st) == 0`.
fn path_exists(b: Bufs, path: usize) -> bool {
    zero_stat(b);
    syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, b.stat.0, 0]) == 0
}

/// `create_marker`: a file `name` with one `x` in it on the mount at `dir`.
fn create_marker(m: &mut User, b: Bufs, dir: &Text, name: &[u8]) -> isize {
    let mut path = join(m, dir, b"/");
    path.push(name);
    let fd = syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            path.ptr(),
            O_WRONLY | O_CREAT | O_TRUNC,
            0o644,
        ],
    );
    if fd < 0 {
        return -1;
    }
    let ret = syscall(WRITE, &[fd as usize, b.byte.0, 1]);
    syscall(CLOSE, &[fd as usize]);
    if ret == 1 {
        0
    } else {
        -1
    }
}

/// `marker_exists`: whether the file `name` is on the mount at `dir`.
fn marker_exists(m: &mut User, b: Bufs, dir: &Text, name: &[u8]) -> bool {
    let mut path = join(m, dir, b"/");
    path.push(name);
    path_exists(b, path.ptr())
}

/// Whether the fifth space-separated field of `line` is `mount_point`, as
/// `strtok_r(line, " ", ..)` counts it.
fn line_matches(line: &[u8], mount_point: &[u8]) -> isize {
    let mut at = 0;
    let mut field = 0;
    while at < line.len() {
        while at < line.len() && line[at] == b' ' {
            at += 1;
        }
        if at == line.len() {
            break;
        }
        let start = at;
        while at < line.len() && line[at] != b' ' {
            at += 1;
        }
        if field == 4 {
            return if &line[start..at] == mount_point {
                1
            } else {
                0
            };
        }
        field += 1;
    }
    0
}

/// `mountinfo_count_mountpoint`: how many records of `/proc/self/mountinfo`
/// have `mount_point` as their fifth field. `fgets` reads the file in blocks
/// of the `st_blksize` that `fstat` reports.
fn mountinfo_count_mountpoint(m: &mut User, b: Bufs, mount_point: &Text) -> isize {
    let name = m.str("/proc/self/mountinfo");
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, name, O_RDONLY]);
    if fd < 0 {
        return -1;
    }
    let fd = fd as usize;
    zero_stat(b);
    syscall(FSTAT, &[fd, b.stat.0]);
    let block = b.stat.field::<i64>(ST_BLKSIZE).load();
    let block = if block > 0 && (block as usize) < BUFSIZ {
        block as usize
    } else {
        BUFSIZ
    };

    let mut wanted = [0u8; PATH_CAP];
    mount_point.at.get(&mut wanted[..mount_point.len]);

    let mut line = [0u8; LINE];
    let mut len = 0;
    let mut count = 0;
    loop {
        let n = syscall(READ, &[fd, b.read.0, block]);
        if n <= 0 {
            break;
        }
        for i in 0..n as usize {
            let byte = b.read.at(i).load();
            line[len] = byte;
            len += 1;
            if byte == b'\n' || len == LINE - 1 {
                count += line_matches(&line[..len], &wanted[..mount_point.len]);
                len = 0;
            }
        }
    }
    // The last line, if the file does not end with a newline.
    if len != 0 {
        count += line_matches(&line[..len], &wanted[..mount_point.len]);
    }
    syscall(CLOSE, &[fd]);
    count
}

/// `mountinfo_has_mountpoint`.
fn mountinfo_has_mountpoint(m: &mut User, b: Bufs, mount_point: &Text) -> bool {
    mountinfo_count_mountpoint(m, b, mount_point) > 0
}

/// `best_effort_umount`: an `umount` that may find nothing to do.
fn best_effort_umount(path: usize) {
    let r = syscall(UMOUNT2, &[path, 0]);
    assert!(
        r == 0 || r == -EINVAL || r == -ENOENT,
        "umount failed: {}",
        r
    );
}

/// `best_effort_umount_all`: `umount` until it finds nothing, at most 16 times.
fn best_effort_umount_all(path: usize) {
    for _ in 0..16 {
        let r = syscall(UMOUNT2, &[path, 0]);
        if r == 0 {
            continue;
        }
        assert!(r == -EINVAL || r == -ENOENT, "umount failed: {}", r);
        return;
    }
    panic!("too many stacked mounts while cleaning up");
}

/// `best_effort_rmdir`: an `rmdir` that may find nothing to do.
fn best_effort_rmdir(path: usize) {
    let r = syscall(RMDIR, &[path]);
    assert!(
        r == 0 || r == -ENOENT || r == -ENOTEMPTY,
        "rmdir failed: {}",
        r
    );
}

/// `cleanup_path`: the mounts of `path`, then the directory.
fn cleanup_path(path: usize) {
    best_effort_umount_all(path);
    syscall(RMDIR, &[path]);
}

/// The directory of `/tmp` that one test works in.
struct Env {
    root: Text,
}

/// `SetUp`: `/tmp`, a private mount namespace, and the directory of the test.
/// `None` if there is no new mount namespace: the test is skipped, after its
/// `TearDown`.
fn setup(m: &mut User, b: Bufs) -> Option<Env> {
    let tmp = m.str("/tmp");
    assert_eq!(ensure_dir(b, tmp), 0);
    let mut root = Text::new(m, ROOT_CAP);
    root.push(b"/tmp/mount_move_");
    root.push_number(syscall(GETPID, &[]) as usize);
    assert_eq!(ensure_dir(b, root.ptr()), 0);
    if syscall(UNSHARE, &[CLONE_NEWNS]) != 0 {
        teardown(m, &Env { root });
        skip("there is no new mount namespace");
        return None;
    }
    let slash = m.str("/");
    assert_eq!(syscall(MOUNT, &[0, slash, 0, MS_REC | MS_PRIVATE, 0]), 0);
    Some(Env { root })
}

/// `TearDown`: every path that a test may have made, deepest first.
fn teardown(m: &mut User, env: &Env) {
    const SUFFIXES: [&[u8]; 11] = [
        b"/dst/child",
        b"/src/child",
        b"/dst_a/mp",
        b"/dst_b/mp",
        b"/dst_a",
        b"/dst_b",
        b"/base/sub",
        b"/base",
        b"/dst",
        b"/src",
        b"/dst_file",
    ];
    for suffix in SUFFIXES {
        let path = join(m, &env.root, suffix);
        cleanup_path(path.ptr());
    }
    for i in 0..16 {
        let path = join_number(m, &env.root, b"/src_", i);
        cleanup_path(path.ptr());
        let path = join_number(m, &env.root, b"/dst_", i);
        cleanup_path(path.ptr());
    }
    // dst_file is a regular file, not a directory.
    let path = join(m, &env.root, b"/dst_file");
    syscall(UNLINK, &[path.ptr()]);
    best_effort_rmdir(env.root.ptr());
}

/// `BasicMoveRelocatesMount`.
fn basic_move_relocates_mount(m: &mut User, b: Bufs) {
    let Some(env) = setup(m, b) else {
        return;
    };
    let src = join(m, &env.root, b"/src");
    let dst = join(m, &env.root, b"/dst");
    assert_eq!(ensure_dir(b, src.ptr()), 0);
    assert_eq!(ensure_dir(b, dst.ptr()), 0);
    let empty = m.str("");
    let ramfs = m.str("ramfs");
    assert_eq!(syscall(MOUNT, &[empty, src.ptr(), ramfs, 0, 0]), 0);
    assert_eq!(create_marker(m, b, &src, b"marker"), 0);
    assert_eq!(syscall(MOUNT, &[src.ptr(), dst.ptr(), 0, MS_MOVE, 0]), 0);

    assert!(marker_exists(m, b, &dst, b"marker"));
    // src reverts to the underlying empty directory.
    assert!(!marker_exists(m, b, &src, b"marker"));
    assert!(mountinfo_has_mountpoint(m, b, &dst));
    assert!(!mountinfo_has_mountpoint(m, b, &src));

    best_effort_umount(dst.ptr());
    teardown(m, &env);
}

/// `MoveOnlyTopOfStackKeepsLowerAtSource`.
fn move_only_top_of_stack(m: &mut User, b: Bufs) {
    let Some(env) = setup(m, b) else {
        return;
    };
    let src = join(m, &env.root, b"/src");
    let dst = join(m, &env.root, b"/dst");
    assert_eq!(ensure_dir(b, src.ptr()), 0);
    assert_eq!(ensure_dir(b, dst.ptr()), 0);
    let empty = m.str("");
    let ramfs = m.str("ramfs");
    assert_eq!(syscall(MOUNT, &[empty, src.ptr(), ramfs, 0, 0]), 0);
    assert_eq!(create_marker(m, b, &src, b"lower_marker"), 0);
    assert_eq!(syscall(MOUNT, &[empty, src.ptr(), ramfs, 0, 0]), 0);
    assert_eq!(create_marker(m, b, &src, b"upper_marker"), 0);
    assert_eq!(syscall(MOUNT, &[src.ptr(), dst.ptr(), 0, MS_MOVE, 0]), 0);

    assert!(marker_exists(m, b, &dst, b"upper_marker"));
    assert!(!marker_exists(m, b, &dst, b"lower_marker"));
    assert!(marker_exists(m, b, &src, b"lower_marker"));
    assert!(!marker_exists(m, b, &src, b"upper_marker"));
    assert_eq!(mountinfo_count_mountpoint(m, b, &src), 1);
    assert_eq!(mountinfo_count_mountpoint(m, b, &dst), 1);

    best_effort_umount_all(dst.ptr());
    best_effort_umount_all(src.ptr());
    teardown(m, &env);
}

/// `MoveOntoMountedTargetBecomesTop`.
fn move_onto_mounted_target(m: &mut User, b: Bufs) {
    let Some(env) = setup(m, b) else {
        return;
    };
    let empty = m.str("");
    let ramfs = m.str("ramfs");
    for i in 0..8 {
        let src = join_number(m, &env.root, b"/src_", i);
        let dst = join_number(m, &env.root, b"/dst_", i);
        assert_eq!(ensure_dir(b, src.ptr()), 0);
        assert_eq!(ensure_dir(b, dst.ptr()), 0);
        assert_eq!(syscall(MOUNT, &[empty, dst.ptr(), ramfs, 0, 0]), 0);
        assert_eq!(create_marker(m, b, &dst, b"target_marker"), 0);
        assert_eq!(syscall(MOUNT, &[empty, src.ptr(), ramfs, 0, 0]), 0);
        assert_eq!(create_marker(m, b, &src, b"source_marker"), 0);
        assert_eq!(syscall(MOUNT, &[src.ptr(), dst.ptr(), 0, MS_MOVE, 0]), 0);

        assert!(marker_exists(m, b, &dst, b"source_marker"));
        assert!(!marker_exists(m, b, &dst, b"target_marker"));
        // Both the covered target mount and the moved top mount are records.
        assert_eq!(mountinfo_count_mountpoint(m, b, &dst), 2);

        best_effort_umount(dst.ptr());
        assert!(marker_exists(m, b, &dst, b"target_marker"));
        assert!(!marker_exists(m, b, &dst, b"source_marker"));

        best_effort_umount_all(dst.ptr());
        best_effort_umount_all(src.ptr());
        best_effort_rmdir(dst.ptr());
        best_effort_rmdir(src.ptr());
    }
    teardown(m, &env);
}

/// `MoveSubtreeUpdatesChildMountPath`.
fn move_subtree_updates_child_mount_path(m: &mut User, b: Bufs) {
    let Some(env) = setup(m, b) else {
        return;
    };
    let src = join(m, &env.root, b"/src");
    let dst = join(m, &env.root, b"/dst");
    let src_child = join(m, &src, b"/child");
    let dst_child = join(m, &dst, b"/child");
    assert_eq!(ensure_dir(b, src.ptr()), 0);
    assert_eq!(ensure_dir(b, dst.ptr()), 0);
    let empty = m.str("");
    let ramfs = m.str("ramfs");
    assert_eq!(syscall(MOUNT, &[empty, src.ptr(), ramfs, 0, 0]), 0);
    assert_eq!(ensure_dir(b, src_child.ptr()), 0);
    assert_eq!(syscall(MOUNT, &[empty, src_child.ptr(), ramfs, 0, 0]), 0);
    assert_eq!(create_marker(m, b, &src_child, b"child_marker"), 0);
    assert_eq!(syscall(MOUNT, &[src.ptr(), dst.ptr(), 0, MS_MOVE, 0]), 0);

    assert!(marker_exists(m, b, &dst_child, b"child_marker"));
    assert!(mountinfo_has_mountpoint(m, b, &dst_child));
    assert!(!mountinfo_has_mountpoint(m, b, &src_child));

    best_effort_umount(dst_child.ptr());
    best_effort_umount(dst.ptr());
    teardown(m, &env);
}

/// `MoveIntoOwnDescendantFailsWithEloop`.
fn move_into_own_descendant_fails_with_eloop(m: &mut User, b: Bufs) {
    let Some(env) = setup(m, b) else {
        return;
    };
    let src = join(m, &env.root, b"/src");
    let child = join(m, &src, b"/child");
    assert_eq!(ensure_dir(b, src.ptr()), 0);
    let empty = m.str("");
    let ramfs = m.str("ramfs");
    assert_eq!(syscall(MOUNT, &[empty, src.ptr(), ramfs, 0, 0]), 0);
    assert_eq!(ensure_dir(b, child.ptr()), 0);
    assert_eq!(create_marker(m, b, &src, b"marker"), 0);

    assert_eq!(
        syscall(MOUNT, &[src.ptr(), child.ptr(), 0, MS_MOVE, 0]),
        -ELOOP
    );
    assert!(marker_exists(m, b, &src, b"marker"));
    assert!(mountinfo_has_mountpoint(m, b, &src));
    assert!(!mountinfo_has_mountpoint(m, b, &child));

    best_effort_umount(src.ptr());
    teardown(m, &env);
}

/// `MoveNonMountpointFails`.
fn move_non_mountpoint_fails(m: &mut User, b: Bufs) {
    let Some(env) = setup(m, b) else {
        return;
    };
    let src = join(m, &env.root, b"/src");
    let dst = join(m, &env.root, b"/dst");
    assert_eq!(ensure_dir(b, src.ptr()), 0);
    assert_eq!(ensure_dir(b, dst.ptr()), 0);
    // src is just a regular directory, not a mount point.
    assert_eq!(
        syscall(MOUNT, &[src.ptr(), dst.ptr(), 0, MS_MOVE, 0]),
        -EINVAL
    );
    teardown(m, &env);
}

/// `MoveNamespaceRootFails`.
fn move_namespace_root_fails(m: &mut User, b: Bufs) {
    let Some(env) = setup(m, b) else {
        return;
    };
    let dst = join(m, &env.root, b"/dst");
    assert_eq!(ensure_dir(b, dst.ptr()), 0);
    let slash = m.str("/");
    assert_eq!(syscall(MOUNT, &[slash, dst.ptr(), 0, MS_MOVE, 0]), -EINVAL);
    teardown(m, &env);
}

/// `MoveTypeMismatchFails`.
fn move_type_mismatch_fails(m: &mut User, b: Bufs) {
    let Some(env) = setup(m, b) else {
        return;
    };
    let src = join(m, &env.root, b"/src");
    let dst_file = join(m, &env.root, b"/dst_file");
    assert_eq!(ensure_dir(b, src.ptr()), 0);
    let empty = m.str("");
    let ramfs = m.str("ramfs");
    assert_eq!(syscall(MOUNT, &[empty, src.ptr(), ramfs, 0, 0]), 0);
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, dst_file.ptr(), O_WRONLY | O_CREAT, 0o644],
    ));
    syscall(CLOSE, &[fd]);

    assert_eq!(
        syscall(MOUNT, &[src.ptr(), dst_file.ptr(), 0, MS_MOVE, 0]),
        -ENOTDIR
    );

    best_effort_umount(src.ptr());
    teardown(m, &env);
}

/// `MoveFromSharedParentFails`.
fn move_from_shared_parent_fails(m: &mut User, b: Bufs) {
    let Some(env) = setup(m, b) else {
        return;
    };
    let base = join(m, &env.root, b"/base");
    let sub = join(m, &base, b"/sub");
    let dst = join(m, &env.root, b"/dst");
    assert_eq!(ensure_dir(b, base.ptr()), 0);
    assert_eq!(ensure_dir(b, dst.ptr()), 0);
    let empty = m.str("");
    let ramfs = m.str("ramfs");
    assert_eq!(syscall(MOUNT, &[empty, base.ptr(), ramfs, 0, 0]), 0);
    assert_eq!(syscall(MOUNT, &[0, base.ptr(), 0, MS_SHARED, 0]), 0);
    assert_eq!(ensure_dir(b, sub.ptr()), 0);
    assert_eq!(syscall(MOUNT, &[empty, sub.ptr(), ramfs, 0, 0]), 0);

    // sub's parent mount base is shared; moving sub should fail.
    assert_eq!(
        syscall(MOUNT, &[sub.ptr(), dst.ptr(), 0, MS_MOVE, 0]),
        -EINVAL
    );

    best_effort_umount(sub.ptr());
    best_effort_umount(base.ptr());
    teardown(m, &env);
}

/// `MoveIntoSharedDestPropagatesToPeer`.
fn move_into_shared_dest_propagates_to_peer(m: &mut User, b: Bufs) {
    let Some(env) = setup(m, b) else {
        return;
    };
    let src = join(m, &env.root, b"/src");
    let dst_a = join(m, &env.root, b"/dst_a");
    let dst_b = join(m, &env.root, b"/dst_b");
    let mp_a = join(m, &dst_a, b"/mp");
    let mp_b = join(m, &dst_b, b"/mp");
    let src_child = join(m, &src, b"/child");
    let mp_a_child = join(m, &mp_a, b"/child");
    let mp_b_child = join(m, &mp_b, b"/child");
    assert_eq!(ensure_dir(b, src.ptr()), 0);
    assert_eq!(ensure_dir(b, dst_a.ptr()), 0);
    assert_eq!(ensure_dir(b, dst_b.ptr()), 0);
    let empty = m.str("");
    let ramfs = m.str("ramfs");
    // A shared peer pair: dst_a and dst_b are bind peers of the same ramfs.
    assert_eq!(syscall(MOUNT, &[empty, dst_a.ptr(), ramfs, 0, 0]), 0);
    assert_eq!(syscall(MOUNT, &[0, dst_a.ptr(), 0, MS_SHARED, 0]), 0);
    assert_eq!(
        syscall(MOUNT, &[dst_a.ptr(), dst_b.ptr(), 0, MS_BIND, 0]),
        0
    );
    // The mount point, on the shared ramfs, is visible to both peers.
    assert_eq!(ensure_dir(b, mp_a.ptr()), 0);
    // The private mount to be moved.
    assert_eq!(syscall(MOUNT, &[empty, src.ptr(), ramfs, 0, 0]), 0);
    assert_eq!(create_marker(m, b, &src, b"moved_marker"), 0);
    assert_eq!(ensure_dir(b, src_child.ptr()), 0);
    assert_eq!(syscall(MOUNT, &[empty, src_child.ptr(), ramfs, 0, 0]), 0);
    assert_eq!(create_marker(m, b, &src_child, b"child_marker"), 0);
    assert_eq!(syscall(MOUNT, &[src.ptr(), mp_a.ptr(), 0, MS_MOVE, 0]), 0);

    // The moved mount propagates to the peer dst_b/mp.
    assert!(marker_exists(m, b, &mp_a, b"moved_marker"));
    assert!(marker_exists(m, b, &mp_b, b"moved_marker"));
    assert!(marker_exists(m, b, &mp_a_child, b"child_marker"));
    assert!(marker_exists(m, b, &mp_b_child, b"child_marker"));

    best_effort_umount(mp_b_child.ptr());
    best_effort_umount(mp_a_child.ptr());
    best_effort_umount(mp_b.ptr());
    best_effort_umount(mp_a.ptr());
    best_effort_umount(dst_b.ptr());
    best_effort_umount(dst_a.ptr());
    teardown(m, &env);
}

/// `MoveThenUnshareKeepsCopyConsistent`.
fn move_then_unshare_keeps_copy_consistent(m: &mut User, b: Bufs) {
    let Some(env) = setup(m, b) else {
        return;
    };
    let src = join(m, &env.root, b"/src");
    let dst = join(m, &env.root, b"/dst");
    assert_eq!(ensure_dir(b, src.ptr()), 0);
    assert_eq!(ensure_dir(b, dst.ptr()), 0);
    let empty = m.str("");
    let ramfs = m.str("ramfs");
    assert_eq!(syscall(MOUNT, &[empty, src.ptr(), ramfs, 0, 0]), 0);
    assert_eq!(create_marker(m, b, &src, b"moved_marker"), 0);
    assert_eq!(syscall(MOUNT, &[src.ptr(), dst.ptr(), 0, MS_MOVE, 0]), 0);
    assert!(mountinfo_has_mountpoint(m, b, &dst));

    // The copied namespace must inherit the moved mount and its contents.
    assert_eq!(syscall(UNSHARE, &[CLONE_NEWNS]), 0);

    assert!(mountinfo_has_mountpoint(m, b, &dst));
    assert!(marker_exists(m, b, &dst, b"moved_marker"));
    assert!(!mountinfo_has_mountpoint(m, b, &src));

    best_effort_umount(dst.ptr());
    teardown(m, &env);
}

pub fn main() {
    let mut m = User::new(0x8_0000);
    let b = bufs(&mut m);
    basic_move_relocates_mount(&mut m, b);
    move_only_top_of_stack(&mut m, b);
    move_onto_mounted_target(&mut m, b);
    move_subtree_updates_child_mount_path(&mut m, b);
    move_into_own_descendant_fails_with_eloop(&mut m, b);
    move_non_mountpoint_fails(&mut m, b);
    move_namespace_root_fails(&mut m, b);
    move_type_mismatch_fails(&mut m, b);
    move_from_shared_parent_fails(&mut m, b);
    move_into_shared_dest_propagates_to_peer(&mut m, b);
    move_then_unshare_keeps_copy_consistent(&mut m, b);
    exit_group(0)
}
