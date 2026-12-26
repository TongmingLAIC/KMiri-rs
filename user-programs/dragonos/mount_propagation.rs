//! DragonOS, `mount_propagation.cc`: how mounts and unmounts propagate between
//! shared, slave, private and unbindable mounts. The flags of a change of the
//! propagation type are validated strictly; a peer group keeps its number until
//! its last peer leaves; a mount and an unmount reach the peers and the slaves,
//! but not the masters; a mount namespace of the same user namespace stays in
//! the peer group, one of a new user namespace becomes a slave of it, with the
//! mounts and their attributes locked; and a recursive change of the type is
//! atomic for a reader of `mountinfo` and for a copy of the namespace.
//! From `mount_propagation.cc`, with `user_namespace_test_support.h`.
#![forbid(unsafe_code)]

use core::fmt;
use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const LSEEK: usize = 8;
const SCHED_YIELD: usize = 24;
const GETPID: usize = 39;
const WAIT4: usize = 61;
const FCNTL: usize = 72;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const GETUID: usize = 102;
const GETGID: usize = 104;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const CLOCK_GETTIME: usize = 228;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;
const UNSHARE: usize = 272;
const PIPE2: usize = 293;

// The flags of the calls (`fcntl.h`, `sched.h`, `sys/mount.h`, `sys/wait.h`).
const AT_FDCWD: usize = -100isize as usize;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_CREAT: usize = 0x40;
const O_TRUNC: usize = 0x200;
const O_NONBLOCK: usize = 0x800;
const O_DIRECTORY: usize = 0x1_0000;
const O_CLOEXEC: usize = 0x8_0000;

const F_GETFL: usize = 3;
const F_SETFL: usize = 4;

const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;

const CLONE_NEWNS: usize = 0x2_0000;
const CLONE_NEWUSER: usize = 0x1000_0000;

const MS_RDONLY: usize = 1;
const MS_NOSUID: usize = 2;
const MS_NODEV: usize = 4;
const MS_NOEXEC: usize = 8;
const MS_REMOUNT: usize = 0x20;
/// A bit that is no mount flag.
const MS_UNKNOWN: usize = 0x200;
const MS_NOATIME: usize = 0x400;
const MS_BIND: usize = 0x1000;
const MS_REC: usize = 0x4000;
const MS_SILENT: usize = 0x8000;
const MS_UNBINDABLE: usize = 0x2_0000;
const MS_PRIVATE: usize = 0x4_0000;
const MS_SLAVE: usize = 0x8_0000;
const MS_SHARED: usize = 0x10_0000;

const MNT_DETACH: usize = 2;

const WNOHANG: usize = 1;
const CLOCK_MONOTONIC: usize = 1;

// Errors.
const EPERM: isize = 1;
const ENOENT: isize = 2;
const EINTR: isize = 4;
const EAGAIN: isize = 11;
const EBUSY: isize = 16;
const EINVAL: isize = 22;
const ENOTEMPTY: isize = 39;

/// `struct stat`: its size, and the offsets of two fields.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;
const ST_BLKSIZE: usize = 56;
const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;

/// The largest buffer of a `FILE`.
const BUFSIZ: usize = 8192;
/// The `char line[..]` that the readers of `mountinfo` give to `fgets`.
const LINE: usize = 1024;
const LONG_LINE: usize = 2048;
/// What one `read` of `mountinfo` covers with one snapshot of the mounts.
const MOUNTINFO_SLICE: usize = 4096;
/// Room for a path.
const PATH: usize = 256;

/// A C string in user memory: a `char path[..]` of the test.
#[derive(Clone, Copy)]
struct Path {
    at: UPtr<u8>,
    len: usize,
}

impl Path {
    /// `snprintf(at, .., text)`.
    fn put(at: UPtr<u8>, text: impl fmt::Display) -> Self {
        let len = put_text(at, text);
        at.at(len).store(0);
        Path { at, len }
    }

    fn new(m: &mut User, text: impl fmt::Display) -> Self {
        Self::put(m.room(PATH), text)
    }

    /// Whether the path is `bytes`.
    fn is(&self, bytes: &[u8]) -> bool {
        self.len == bytes.len() && self.at.holds(bytes)
    }
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut bytes = [0; PATH];
        self.at.get(&mut bytes[..self.len]);
        f.write_str(core::str::from_utf8(&bytes[..self.len]).unwrap())
    }
}

/// What every test case has: its directory, and memory for the system calls of
/// the helpers.
#[derive(Clone, Copy)]
struct Fixture {
    /// `/tmp/mount_propagation_<pid>`.
    root: Path,
    /// The path that a helper makes.
    path: UPtr<u8>,
    stat: UPtr<u8>,
    /// What is read from `mountinfo`.
    contents: UPtr<u8>,
    /// The bytes that go through a pipe, or into a file.
    tokens: UPtr<u8>,
    status: UPtr<i32>,
    time: UPtr<[i64; 2]>,
    /// The strings `""`, `"ramfs"` and `"/proc/self/mountinfo"`.
    empty: usize,
    ramfs: usize,
    mountinfo: usize,
}

/// `SetUp`: the directory of the test, and a private mount namespace.
fn set_up(m: &mut User) -> Fixture {
    let mut t = Fixture {
        root: Path::new(m, ""),
        path: m.room(PATH),
        stat: m.room(STAT_SIZE),
        contents: m.room(BUFSIZ),
        tokens: m.room(64),
        status: m.room(1),
        time: m.room(1),
        empty: m.str(""),
        ramfs: m.str("ramfs"),
        mountinfo: m.str("/proc/self/mountinfo"),
    };
    let tmp = Path::new(m, "/tmp");
    assert_eq!(ensure_dir(&t, &tmp), 0);
    let pid = syscall(GETPID, &[]);
    t.root = Path::new(m, format_args!("/tmp/mount_propagation_{pid}"));
    assert_eq!(ensure_dir(&t, &t.root), 0);

    assert_eq!(syscall(UNSHARE, &[CLONE_NEWNS]), 0);
    let slash = Path::new(m, "/");
    assert_eq!(mount(0, &slash, 0, MS_REC | MS_PRIVATE), 0);
    t
}

/// `TearDown`: every path that a test may have left, the deepest first.
fn tear_down(t: &Fixture) {
    let suffixes = [
        "/target_b/bind/host",
        "/target_a/bind/host",
        "/source/host",
        "/master/host",
        "/src/host",
        "/target_b/bind",
        "/target_a/bind",
        "/target_b",
        "/target_a",
        "/source",
        "/master",
        "/src",
        "/slave_a/local",
        "/slave_b/local",
        "/slave/local",
        "/base/host",
        "/slave_a/host",
        "/slave_b/host",
        "/slave/host",
        "/slave_b",
        "/slave_a",
        "/slave",
        "/base/child/grandchild",
        "/base/child",
        "/base/dynamic",
        "/base",
    ];
    for suffix in suffixes {
        cleanup_path(&Path::put(t.path, format_args!("{}{suffix}", t.root)));
    }
    best_effort_rmdir(&t.root);
}

/// `mount(source, target, kind, flags, nullptr)`; 0 is a null pointer.
fn mount(source: usize, target: &Path, kind: usize, flags: usize) -> isize {
    syscall(MOUNT, &[source, target.at.0, kind, flags, 0])
}

/// `mount("", target, "ramfs", 0, nullptr)`.
fn mount_ramfs(t: &Fixture, target: &Path) -> isize {
    mount(t.empty, target, t.ramfs, 0)
}

/// `mount(source, target, nullptr, MS_BIND, nullptr)`.
fn bind(source: &Path, target: &Path) -> isize {
    mount(source.at.0, target, 0, MS_BIND)
}

/// `mount(nullptr, target, nullptr, flags, nullptr)`: a change of the
/// propagation type, or a remount.
fn change(target: &Path, flags: usize) -> isize {
    mount(0, target, 0, flags)
}

fn umount(path: &Path) -> isize {
    umount2(path, 0)
}

fn umount2(path: &Path, flags: usize) -> isize {
    syscall(UMOUNT2, &[path.at.0, flags])
}

fn unshare(flags: usize) -> isize {
    syscall(UNSHARE, &[flags])
}

fn close(fd: usize) {
    syscall(CLOSE, &[fd]);
}

/// `pipe`: the end to read from and the end to write to.
#[track_caller]
fn pipe(m: &mut User) -> [usize; 2] {
    let fds = m.room::<[i32; 2]>(1);
    assert_eq!(syscall(PIPE2, &[fds.0, 0]), 0);
    fds.load().map(|fd| fd as usize)
}

/// Makes the directory `path`, unless it is there.
fn ensure_dir(t: &Fixture, path: &Path) -> isize {
    // The mode must come from this call, not from an earlier one.
    t.stat.field::<u32>(ST_MODE).store(0);
    if path_exists(t, path) {
        let mode = t.stat.field::<u32>(ST_MODE).load();
        return if mode & S_IFMT == S_IFDIR { 0 } else { -1 };
    }
    syscall(MKDIR, &[path.at.0, 0o755])
}

fn path_exists(t: &Fixture, path: &Path) -> bool {
    syscall(NEWFSTATAT, &[AT_FDCWD, path.at.0, t.stat.0, 0]) == 0
}

/// Writes a file `name` on the mount at `mount_point`.
fn create_marker(t: &Fixture, mount_point: &Path, name: &str) -> isize {
    let path = Path::put(t.path, format_args!("{mount_point}/{name}"));
    let flags = O_CREAT | O_WRONLY | O_TRUNC;
    let fd = syscall(OPENAT, &[AT_FDCWD, path.at.0, flags, 0o644]);
    if fd < 0 {
        return -1;
    }
    let written = write_token(t, fd as usize, b'x');
    close(fd as usize);
    if written == 1 {
        0
    } else {
        -1
    }
}

fn marker_exists(t: &Fixture, mount_point: &Path, name: &str) -> bool {
    path_exists(t, &Path::put(t.path, format_args!("{mount_point}/{name}")))
}

#[track_caller]
fn best_effort_umount(path: &Path) {
    let r = umount2(path, MNT_DETACH);
    assert!(
        r == 0 || r == -EINVAL || r == -ENOENT,
        "umount failed for {path}: {r}"
    );
}

#[track_caller]
fn best_effort_rmdir(path: &Path) {
    let r = syscall(RMDIR, &[path.at.0]);
    assert!(
        r == 0 || r == -ENOENT || r == -ENOTEMPTY,
        "rmdir failed for {path}: {r}"
    );
}

fn cleanup_path(path: &Path) {
    umount(path);
    syscall(RMDIR, &[path.at.0]);
}

/// Hands the lines of `/proc/self/mountinfo` to `stop`, until it returns true;
/// false if the file cannot be opened. The calls are those of `fopen`, `fgets`
/// with a buffer of `size` bytes, and `fclose`, which moves the file back to
/// the end of the last line that was taken.
fn scan_mountinfo(t: &Fixture, size: usize, mut stop: impl FnMut(&[u8]) -> bool) -> bool {
    let fd = syscall(OPENAT, &[AT_FDCWD, t.mountinfo, O_RDONLY]);
    if fd < 0 {
        return false;
    }
    let fd = fd as usize;
    syscall(FSTAT, &[fd, t.stat.0]);
    let block = match t.stat.field::<i64>(ST_BLKSIZE).load() as usize {
        n @ 1..BUFSIZ => n,
        _ => BUFSIZ,
    };

    let mut contents = [0; BUFSIZ];
    let mut line = [0; LONG_LINE];
    let mut len = 0;
    let (mut received, mut taken) = (0, 0);
    let mut stopped = false;
    while !stopped {
        let n = syscall(READ, &[fd, t.contents.0, block]);
        if n <= 0 {
            // A last line without a newline.
            if len > 0 {
                stop(&line[..len]);
            }
            break;
        }
        let contents = &mut contents[..n as usize];
        t.contents.get(contents);
        received += contents.len();
        for &byte in contents.iter() {
            line[len] = byte;
            len += 1;
            taken += 1;
            if byte == b'\n' || len == size - 1 {
                stopped = stop(&line[..len]);
                len = 0;
                if stopped {
                    break;
                }
            }
        }
    }
    if taken < received {
        syscall(LSEEK, &[fd, 0, SEEK_CUR]);
        syscall(LSEEK, &[fd, taken, SEEK_SET]);
    }
    close(fd);
    true
}

/// The words of `text`, as `sscanf` takes them with `%s`.
fn words(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(u8::is_ascii_whitespace)
        .filter(|word| !word.is_empty())
}

/// Where `part` starts in `text`: `strstr`.
fn find(text: &[u8], part: &[u8]) -> Option<usize> {
    text.windows(part.len()).position(|window| window == part)
}

/// The number after `prefix`, with which `text` starts: `sscanf` with
/// `"<prefix>%d"`.
fn number_after(text: &[u8], prefix: &[u8]) -> Option<i32> {
    let text = text.strip_prefix(prefix)?;
    let digits = text.iter().take_while(|c| c.is_ascii_digit()).count();
    core::str::from_utf8(&text[..digits]).ok()?.parse().ok()
}

/// The number of the peer group of the mount at `mount_point`, or -1.
fn shared_group_id(t: &Fixture, mount_point: &Path) -> i32 {
    let mut result = -1;
    scan_mountinfo(t, LINE, |line| {
        if !words(line).nth(4).is_some_and(|word| mount_point.is(word)) {
            return false;
        }
        if let (Some(shared), Some(end)) = (find(line, b" shared:"), find(line, b" - ")) {
            if shared < end {
                result = number_after(&line[shared..], b" shared:").unwrap_or(-1);
            }
        }
        true
    });
    result
}

/// Whether the source of the mount at `mount_point` is `expected`.
fn mount_source_at(t: &Fixture, mount_point: &Path, expected: &str) -> bool {
    let mut found = false;
    scan_mountinfo(t, LINE, |line| {
        if !words(line).nth(4).is_some_and(|word| mount_point.is(word)) {
            return false;
        }
        // The file system type and the source come after the separator.
        found = find(line, b" - ")
            .and_then(|separator| words(&line[separator + 3..]).nth(1))
            .is_some_and(|source| source == expected.as_bytes());
        true
    });
    found
}

/// Whether the mount at `mount_point` has the option `expected`.
fn mount_has_option(t: &Fixture, mount_point: &Path, expected: &str) -> bool {
    let mut found = false;
    scan_mountinfo(t, LONG_LINE, |line| {
        let mut words = words(line).skip(4);
        let (Some(word), Some(options)) = (words.next(), words.next()) else {
            return false;
        };
        if !mount_point.is(word) {
            return false;
        }
        found = options
            .split(|&c| c == b',')
            .any(|option| option == expected.as_bytes());
        true
    });
    found
}

/// The optional fields of a line of `mountinfo`; -1 for one that is not there.
#[derive(Clone, Copy)]
struct PropagationTags {
    shared: i32,
    master: i32,
    propagate_from: i32,
    unbindable: bool,
}

/// The tags in `line`, if it is that of the mount at `mount_point`, and
/// complete up to the separator.
fn parse_mountinfo_tags(line: &[u8], mount_point: &Path) -> Option<PropagationTags> {
    let mut tokens = line.split(|&c| c == b' ').filter(|token| !token.is_empty());
    if !mount_point.is(tokens.nth(4)?) {
        return None;
    }
    // The options of the mount.
    tokens.next()?;
    let mut tags = PropagationTags {
        shared: -1,
        master: -1,
        propagate_from: -1,
        unbindable: false,
    };
    loop {
        let token = tokens.next()?;
        if token == b"-" {
            return Some(tags);
        }
        if let Some(group) = number_after(token, b"shared:") {
            tags.shared = group;
        } else if let Some(group) = number_after(token, b"master:") {
            tags.master = group;
        } else if let Some(group) = number_after(token, b"propagate_from:") {
            tags.propagate_from = group;
        } else if token == b"unbindable" {
            tags.unbindable = true;
        }
    }
}

/// Fills in the tags of the mount points that are not found yet, if `line` is
/// theirs.
fn scan_propagation_line<const N: usize>(
    line: &[u8],
    mount_points: &[Path; N],
    tags: &mut [Option<PropagationTags>; N],
) {
    for (mount_point, tags) in mount_points.iter().zip(tags) {
        if tags.is_none() {
            *tags = parse_mountinfo_tags(line, mount_point);
        }
    }
}

/// The tags, if every mount point was found.
fn all_found<const N: usize>(tags: [Option<PropagationTags>; N]) -> Option<[PropagationTags; N]> {
    tags.iter()
        .all(|tags| tags.is_some())
        .then(|| tags.map(|tags| tags.unwrap()))
}

/// The tags of the mounts at `mount_points`; none if one of them is missing.
fn read_propagation_snapshot<const N: usize>(
    t: &Fixture,
    mount_points: &[Path; N],
) -> Option<[PropagationTags; N]> {
    let mut tags = [None; N];
    let opened = scan_mountinfo(t, LONG_LINE, |line| {
        scan_propagation_line(line, mount_points, &mut tags);
        false
    });
    if !opened {
        return None;
    }
    all_found(tags)
}

/// The same from a single `read`. Linux holds `namespace_sem` only while it
/// fills one buffer of the seq file, and DragonOS takes a snapshot of the
/// topology for each slice of 4 KiB, even when one `read` asks for more. So
/// the request is one page, and it counts only if all the lines are complete
/// in that slice.
fn read_propagation_snapshot_once<const N: usize>(
    t: &Fixture,
    mount_points: &[Path; N],
) -> Option<[PropagationTags; N]> {
    let fd = syscall(OPENAT, &[AT_FDCWD, t.mountinfo, O_RDONLY]);
    if fd < 0 {
        return None;
    }
    let fd = fd as usize;
    // No line of an earlier snapshot may count.
    t.contents.put(&[0; MOUNTINFO_SLICE]);
    let length = loop {
        let length = syscall(READ, &[fd, t.contents.0, MOUNTINFO_SLICE]);
        if length != -EINTR {
            break length;
        }
    };
    close(fd);
    if length <= 0 {
        return None;
    }

    let mut contents = [0; MOUNTINFO_SLICE];
    let contents = &mut contents[..length as usize];
    t.contents.get(contents);
    let mut tags = [None; N];
    // Only complete lines count.
    for line in contents.split_inclusive(|&c| c == b'\n') {
        if let Some(line) = line.strip_suffix(b"\n") {
            scan_propagation_line(line, mount_points, &mut tags);
        }
    }
    all_found(tags)
}

/// Whether all the mounts are shared, or all are private.
fn snapshot_is_uniform(tags: &[PropagationTags]) -> bool {
    let shared = tags[0].shared > 0;
    tags.iter().all(|tags| {
        (tags.shared > 0) == shared
            && tags.master < 0
            && tags.propagate_from < 0
            && !tags.unbindable
    })
}

/// Makes the system call `nr`, `READ` or `WRITE`, until `length` bytes are
/// through; false at an error or the end of the file.
fn transfer_exact(nr: usize, fd: usize, buffer: UPtr<u8>, length: usize) -> bool {
    let mut offset = 0;
    while offset < length {
        let result = syscall(nr, &[fd, buffer.at(offset).0, length - offset]);
        if result > 0 {
            offset += result as usize;
        } else if result != -EINTR {
            return false;
        }
    }
    true
}

fn read_exact(fd: usize, buffer: UPtr<u8>, length: usize) -> bool {
    transfer_exact(READ, fd, buffer, length)
}

fn write_exact(fd: usize, buffer: UPtr<u8>, length: usize) -> bool {
    transfer_exact(WRITE, fd, buffer, length)
}

/// `read_exact` of `N` tokens; none if it fails.
fn receive<const N: usize>(t: &Fixture, fd: usize) -> Option<[u8; N]> {
    // The token sent last may be the one that is expected now.
    t.tokens.put(&[0; N]);
    read_exact(fd, t.tokens, N).then(|| t.tokens.field(0).load())
}

/// `write_exact` of `tokens`.
fn send(t: &Fixture, fd: usize, tokens: &[u8]) -> bool {
    t.tokens.put(tokens);
    write_exact(fd, t.tokens, tokens.len())
}

/// One `read` of one byte, which is then in `t.tokens`.
fn read_token(t: &Fixture, fd: usize) -> isize {
    syscall(READ, &[fd, t.tokens.0, 1])
}

/// One `write` of one byte.
fn write_token(t: &Fixture, fd: usize, token: u8) -> isize {
    t.tokens.store(token);
    syscall(WRITE, &[fd, t.tokens.0, 1])
}

/// Waits for `child`, which must have exited; returns its exit status.
#[track_caller]
fn wait_exited(t: &Fixture, child: isize) -> i32 {
    assert_eq!(syscall(WAIT4, &[child as usize, t.status.0, 0, 0]), child);
    let status = t.status.load();
    assert_eq!(status & 0x7f, 0, "the child did not exit: {status:#x}");
    status >> 8 & 0xff
}

/// `CLOCK_MONOTONIC`, in seconds and nanoseconds.
#[track_caller]
fn now(t: &Fixture) -> [i64; 2] {
    assert_eq!(syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, t.time.0]), 0);
    t.time.load()
}

/// Polls the children until all have exited with 0, for at most
/// `timeout_seconds`. The C test kills the others when one fails; here the
/// failed assertion ends the program.
#[track_caller]
fn wait_children_until<const N: usize>(t: &Fixture, children: [isize; N], timeout_seconds: i64) {
    let [seconds, nanoseconds] = now(t);
    let deadline = [seconds + timeout_seconds, nanoseconds];
    let mut running = children.map(Some);
    loop {
        for (i, slot) in running.iter_mut().enumerate() {
            let Some(child) = *slot else {
                continue;
            };
            let result = syscall(WAIT4, &[child as usize, t.status.0, WNOHANG, 0]);
            if result == child {
                let status = t.status.load();
                assert_eq!(status, 0, "child[{i}] returned wait status {status:#x}");
                *slot = None;
            } else {
                assert!(result >= 0 || result == -EINTR, "wait for child[{i}]");
            }
        }
        if running.iter().all(|slot| slot.is_none()) {
            return;
        }
        assert!(now(t) < deadline, "the children take too long");
        syscall(SCHED_YIELD, &[]);
    }
}

/// `install_self_user_namespace_maps`: maps root of the new user namespace to
/// the user and the group that the process had before.
fn install_self_user_namespace_maps(
    m: &mut User,
    t: &Fixture,
    parent_uid: isize,
    parent_gid: isize,
) -> bool {
    let mut write_map = |path: &str, value: fmt::Arguments| {
        let fd = syscall(OPENAT, &[AT_FDCWD, m.str(path), O_WRONLY | O_CLOEXEC]);
        if fd < 0 {
            return false;
        }
        let length = put_text(t.tokens, value);
        let written = syscall(WRITE, &[fd as usize, t.tokens.0, length]);
        close(fd as usize);
        written == length as isize
    };
    write_map("/proc/self/uid_map", format_args!("0 {parent_uid} 1\n"))
        && write_map("/proc/self/setgroups", format_args!("deny\n"))
        && write_map("/proc/self/gid_map", format_args!("0 {parent_gid} 1\n"))
}

/// `PropagationFlagsAreStrictlyValidated`.
fn propagation_flags_are_strictly_validated(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);

    assert_eq!(change(&base, MS_SHARED | MS_PRIVATE), -EINVAL);
    assert_eq!(shared_group_id(&t, &base), -1);

    assert_eq!(change(&base, MS_SHARED | MS_UNKNOWN), -EINVAL);
    assert_eq!(shared_group_id(&t, &base), -1);

    assert_eq!(change(&base, MS_SHARED | MS_NODEV), -EINVAL);
    assert_eq!(shared_group_id(&t, &base), -1);

    assert_eq!(change(&base, MS_SHARED | MS_REC | MS_SILENT), 0);
    assert!(shared_group_id(&t, &base) > 0);

    best_effort_umount(&base);
    best_effort_rmdir(&base);
}

/// `GroupIdIsReusedOnlyAfterLastPeerLeaves`.
fn group_id_is_reused_only_after_last_peer_leaves(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let slave = Path::new(m, format_args!("{}/slave", t.root));
    let master = Path::new(m, format_args!("{}/master", t.root));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &slave), 0);
    assert_eq!(ensure_dir(&t, &master), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    let original_group = shared_group_id(&t, &base);
    assert!(original_group > 0);

    assert_eq!(bind(&base, &slave), 0);
    assert_eq!(shared_group_id(&t, &slave), original_group);
    assert_eq!(umount(&base), 0);

    assert_eq!(mount_ramfs(&t, &master), 0);
    assert_eq!(change(&master, MS_SHARED), 0);
    let live_peer_group = shared_group_id(&t, &master);
    assert!(live_peer_group > 0);
    assert_ne!(original_group, live_peer_group);

    assert_eq!(umount(&slave), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    assert_eq!(shared_group_id(&t, &base), original_group);

    best_effort_umount(&base);
    best_effort_umount(&master);
    best_effort_rmdir(&base);
    best_effort_rmdir(&slave);
    best_effort_rmdir(&master);
}

/// `PropagatedMountPreservesSourceMetadata`.
fn propagated_mount_preserves_source_metadata(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let peer = Path::new(m, format_args!("{}/slave", t.root));
    let base_host = Path::new(m, format_args!("{base}/host"));
    let peer_host = Path::new(m, format_args!("{peer}/host"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &peer), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    assert_eq!(bind(&base, &peer), 0);
    assert_eq!(ensure_dir(&t, &base_host), 0);

    let source = m.str("issue1978-source");
    assert_eq!(mount(source, &base_host, t.ramfs, 0), 0);
    assert!(mount_source_at(&t, &base_host, "issue1978-source"));
    assert!(mount_source_at(&t, &peer_host, "issue1978-source"));

    best_effort_umount(&base_host);
    best_effort_rmdir(&base_host);
    best_effort_umount(&peer);
    best_effort_rmdir(&peer);
    best_effort_umount(&base);
    best_effort_rmdir(&base);
}

/// `CrossUserNamespaceCanMakeLockedRootPrivate`.
fn cross_user_namespace_can_make_locked_root_private(m: &mut User, t: Fixture) {
    let slash = Path::new(m, "/");
    let child = fork_tid(m.room(1), move || {
        assert_eq!(unshare(CLONE_NEWUSER | CLONE_NEWNS), 0);
        assert_eq!(change(&slash, MS_REC | MS_PRIVATE), 0);
        0
    });
    assert!(child >= 0);
    assert_eq!(wait_exited(&t, child), 0);
}

// `struct ChildReport` of the next test: twenty `int`s, by their index. Each of
// the two tags is `shared`, `master`, `propagate_from` and `unbindable`.
const INITIAL_TAGS: usize = 0;
const NESTED_TAGS: usize = 4;
const INITIAL_REMOUNT_ERRNO: usize = 8;
const ADD_READONLY_ERRNO: usize = 9;
const READONLY_AFTER_ADD: usize = 10;
const REMOVE_READONLY_ERRNO: usize = 11;
const READONLY_AFTER_REMOVE: usize = 12;
const ATIME_REMOUNT_ERRNO: usize = 13;
const NESTED_UNSHARE_ERRNO: usize = 14;
const NESTED_REMOUNT_ERRNO: usize = 15;
const ORDINARY_REMOUNT_ERRNO: usize = 16;
const SAW_PARENT_MOUNT: usize = 17;
const LOCAL_MOUNT_ERRNO: usize = 18;
const SAW_LOCAL_MOUNT: usize = 19;
const REPORT_INTS: usize = 20;
const REPORT_SIZE: usize = 4 * REPORT_INTS;

/// `errno` after a call that returned `result`, or 0 if it did not fail.
fn errno(result: isize) -> i32 {
    if result < 0 {
        -result as i32
    } else {
        0
    }
}

/// `CrossUserCopyIsOneWayAndKeepsAttributeLocksAcrossCopy`. The child, in a new
/// user namespace, tries its mounts and reports; the parent mounts something
/// meanwhile, and checks the report.
fn cross_user_copy_is_one_way_and_keeps_attribute_locks_across_copy(m: &mut User, t: Fixture) {
    const LOCKED: usize = MS_NOSUID | MS_NODEV | MS_NOEXEC;
    let base = Path::new(m, format_args!("{}/base", t.root));
    let host = Path::new(m, format_args!("{base}/host"));
    let local = Path::new(m, format_args!("{base}/local"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &host), 0);
    assert_eq!(ensure_dir(&t, &local), 0);
    assert_eq!(change(&base, MS_REMOUNT | MS_BIND | LOCKED), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    let source_group = shared_group_id(&t, &base);
    assert!(source_group > 0);

    let parent_to_child = pipe(m);
    let child_to_parent = pipe(m);
    let report = m.room::<i32>(REPORT_INTS);
    let source = m.str("issue2103-child");

    let mut child_memory = *m;
    let child = fork_tid(m.room(1), move || {
        let m = &mut child_memory;
        close(parent_to_child[1]);
        close(child_to_parent[0]);
        report.field(0).store([0i32; REPORT_INTS]);
        let set = |index, value: i32| report.at(index).store(value);
        let set_tags = |index, tags: PropagationTags| {
            set(index, tags.shared);
            set(index + 1, tags.master);
            set(index + 2, tags.propagate_from);
            set(index + 3, tags.unbindable as i32);
        };

        let parent_uid = syscall(GETUID, &[]);
        let parent_gid = syscall(GETGID, &[]);
        assert_eq!(unshare(CLONE_NEWUSER | CLONE_NEWNS), 0);
        assert!(install_self_user_namespace_maps(
            m, &t, parent_uid, parent_gid
        ));
        let [tags] = read_propagation_snapshot(&t, &[base]).unwrap();
        set_tags(INITIAL_TAGS, tags);
        let r = change(&base, MS_REMOUNT | MS_BIND);
        set(INITIAL_REMOUNT_ERRNO, errno(r));
        let r = change(&base, MS_REMOUNT | MS_BIND | MS_RDONLY | LOCKED);
        set(ADD_READONLY_ERRNO, errno(r));
        set(READONLY_AFTER_ADD, mount_has_option(&t, &base, "ro") as i32);
        let r = change(&base, MS_REMOUNT | MS_BIND | LOCKED);
        set(REMOVE_READONLY_ERRNO, errno(r));
        set(
            READONLY_AFTER_REMOVE,
            mount_has_option(&t, &base, "ro") as i32,
        );
        let r = change(&base, MS_REMOUNT | MS_BIND | MS_NOATIME | LOCKED);
        set(ATIME_REMOUNT_ERRNO, errno(r));

        let r = unshare(CLONE_NEWNS);
        set(NESTED_UNSHARE_ERRNO, errno(r));
        if r == 0 {
            let [tags] = read_propagation_snapshot(&t, &[base]).unwrap();
            set_tags(NESTED_TAGS, tags);
            let r = change(&base, MS_REMOUNT | MS_BIND);
            set(NESTED_REMOUNT_ERRNO, errno(r));
            let r = change(&base, MS_REMOUNT);
            set(ORDINARY_REMOUNT_ERRNO, errno(r));
        }

        assert!(send(&t, child_to_parent[1], b"R"));
        assert!(receive::<1>(&t, parent_to_child[0]).is_some());
        set(
            SAW_PARENT_MOUNT,
            marker_exists(&t, &host, "from_parent") as i32,
        );
        let r = mount(source, &local, t.ramfs, 0);
        set(LOCAL_MOUNT_ERRNO, errno(r));
        set(
            SAW_LOCAL_MOUNT,
            mount_source_at(&t, &local, "issue2103-child") as i32,
        );
        assert!(write_exact(
            child_to_parent[1],
            report.field(0),
            REPORT_SIZE
        ));
        0
    });
    assert!(child >= 0);

    close(parent_to_child[0]);
    close(child_to_parent[1]);
    assert_eq!(receive(&t, child_to_parent[0]), Some([b'R']));
    assert_eq!(mount_ramfs(&t, &host), 0);
    assert_eq!(create_marker(&t, &host, "from_parent"), 0);
    assert!(send(&t, parent_to_child[1], b"G"));

    assert!(read_exact(child_to_parent[0], report.field(0), REPORT_SIZE));
    assert_eq!(wait_exited(&t, child), 0);

    let reported = |index| report.at(index).load();
    let eperm = EPERM as i32;
    assert_eq!(reported(INITIAL_TAGS), -1);
    assert_eq!(reported(INITIAL_TAGS + 1), source_group);
    assert_eq!(reported(INITIAL_REMOUNT_ERRNO), eperm);
    assert_eq!(reported(ADD_READONLY_ERRNO), 0);
    assert_eq!(reported(READONLY_AFTER_ADD), 1);
    assert_eq!(reported(REMOVE_READONLY_ERRNO), 0);
    assert_eq!(reported(READONLY_AFTER_REMOVE), 0);
    assert_eq!(reported(ATIME_REMOUNT_ERRNO), eperm);
    assert_eq!(reported(NESTED_UNSHARE_ERRNO), 0);
    assert_eq!(reported(NESTED_TAGS), -1);
    assert_eq!(reported(NESTED_TAGS + 1), source_group);
    assert_eq!(reported(NESTED_REMOUNT_ERRNO), eperm);
    assert_eq!(reported(ORDINARY_REMOUNT_ERRNO), eperm);
    assert_eq!(reported(SAW_PARENT_MOUNT), 1);
    assert_eq!(reported(LOCAL_MOUNT_ERRNO), 0);
    assert_eq!(reported(SAW_LOCAL_MOUNT), 1);
    assert!(!mount_source_at(&t, &local, "issue2103-child"));

    close(parent_to_child[1]);
    close(child_to_parent[0]);
    best_effort_umount(&host);
    best_effort_umount(&base);
    best_effort_rmdir(&host);
    best_effort_rmdir(&local);
    best_effort_rmdir(&base);
}

/// `SameUserNamespaceCopyRemainsInSharedPeerGroup`.
fn same_user_namespace_copy_remains_in_shared_peer_group(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let local = Path::new(m, format_args!("{base}/local"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &local), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    let source_group = shared_group_id(&t, &base);
    assert!(source_group > 0);

    let child = fork_tid(m.room(1), move || {
        assert_eq!(unshare(CLONE_NEWNS), 0);
        let [tags] = read_propagation_snapshot(&t, &[base]).unwrap();
        assert_eq!(tags.shared, source_group);
        assert!(tags.master < 0);
        assert_eq!(change(&base, MS_REMOUNT | MS_BIND | MS_NOATIME), 0);
        assert!(mount_has_option(&t, &base, "noatime"));
        assert_eq!(mount_ramfs(&t, &local), 0);
        assert_eq!(create_marker(&t, &local, "same_user"), 0);
        0
    });
    assert!(child >= 0);
    assert_eq!(wait_exited(&t, child), 0);
    assert!(marker_exists(&t, &local, "same_user"));

    best_effort_umount(&local);
    best_effort_umount(&base);
    best_effort_rmdir(&local);
    best_effort_rmdir(&base);
}

/// `CrossUserCopyCannotReconfigureSourceSuperblock`.
fn cross_user_copy_cannot_reconfigure_source_superblock(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);

    let child = fork_tid(m.room(1), move || {
        assert_eq!(unshare(CLONE_NEWUSER | CLONE_NEWNS), 0);
        assert_eq!(change(&base, MS_REMOUNT | MS_RDONLY), -EPERM);
        0
    });
    assert!(child >= 0);
    assert_eq!(wait_exited(&t, child), 0);
    assert_eq!(change(&base, MS_REMOUNT | MS_RDONLY), 0);
    assert!(mount_has_option(&t, &base, "ro"));
    assert_eq!(change(&base, MS_REMOUNT), 0);
    assert!(!mount_has_option(&t, &base, "ro"));

    best_effort_umount(&base);
    best_effort_rmdir(&base);
}

/// `UserAndMountNamespaceCreationOrderMatchesLinux`.
fn user_and_mount_namespace_creation_order_matches_linux(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    let source_group = shared_group_id(&t, &base);
    assert!(source_group > 0);

    let sequential = fork_tid(m.room(1), move || {
        assert_eq!(unshare(CLONE_NEWUSER), 0);
        assert_eq!(unshare(CLONE_NEWNS), 0);
        let [tags] = read_propagation_snapshot(&t, &[base]).unwrap();
        assert!(tags.shared < 0);
        assert_eq!(tags.master, source_group);
        0
    });
    assert!(sequential >= 0);
    assert_eq!(wait_exited(&t, sequential), 0);

    let reverse = fork_tid(m.room(1), move || {
        assert_eq!(unshare(CLONE_NEWNS), 0);
        assert_eq!(unshare(CLONE_NEWUSER), 0);
        // The mount namespace still belongs to the old user namespace.
        assert_eq!(change(&base, MS_PRIVATE), -EPERM);
        assert_eq!(unshare(CLONE_NEWNS), 0);
        let [tags] = read_propagation_snapshot(&t, &[base]).unwrap();
        assert!(tags.shared < 0);
        assert_eq!(tags.master, source_group);
        assert_eq!(change(&base, MS_PRIVATE), 0);
        0
    });
    assert!(reverse >= 0);
    assert_eq!(wait_exited(&t, reverse), 0);

    best_effort_umount(&base);
    best_effort_rmdir(&base);
}

/// `CrossUserSharedSlaveUsesSourceAsImmediateMaster`.
fn cross_user_shared_slave_uses_source_as_immediate_master(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let slave = Path::new(m, format_args!("{}/slave", t.root));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &slave), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    assert_eq!(bind(&base, &slave), 0);
    assert_eq!(change(&slave, MS_SLAVE), 0);
    assert_eq!(change(&slave, MS_SHARED), 0);
    let source_group = shared_group_id(&t, &slave);
    assert!(source_group > 0);

    let child = fork_tid(m.room(1), move || {
        assert_eq!(unshare(CLONE_NEWUSER | CLONE_NEWNS), 0);
        let [tags] = read_propagation_snapshot(&t, &[slave]).unwrap();
        assert!(tags.shared < 0);
        assert_eq!(tags.master, source_group);
        0
    });
    assert!(child >= 0);
    assert_eq!(wait_exited(&t, child), 0);

    best_effort_umount(&slave);
    best_effort_umount(&base);
    best_effort_rmdir(&slave);
    best_effort_rmdir(&base);
}

/// `OrdinaryUmountRejectsMountedDescendant`.
fn ordinary_umount_rejects_mounted_descendant(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let child_dir = Path::new(m, format_args!("{base}/host"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &child_dir), 0);
    assert_eq!(mount_ramfs(&t, &child_dir), 0);
    assert_eq!(create_marker(&t, &child_dir, "child_marker"), 0);

    assert_eq!(umount(&base), -EBUSY);
    assert!(marker_exists(&t, &child_dir, "child_marker"));

    assert_eq!(umount(&child_dir), 0);
    assert_eq!(umount(&base), 0);
    best_effort_rmdir(&child_dir);
    best_effort_rmdir(&base);
}

/// `UmountUsesExactEdgeAfterChildBecomesPrivate`.
fn umount_uses_exact_edge_after_child_becomes_private(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let peer = Path::new(m, format_args!("{}/slave", t.root));
    let child = Path::new(m, format_args!("{base}/child"));
    let peer_child = Path::new(m, format_args!("{peer}/child"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &peer), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    assert_eq!(bind(&base, &peer), 0);
    assert_eq!(ensure_dir(&t, &child), 0);
    assert_eq!(mount_ramfs(&t, &child), 0);
    assert_eq!(create_marker(&t, &child, "propagated"), 0);
    assert!(marker_exists(&t, &peer_child, "propagated"));

    assert_eq!(change(&child, MS_PRIVATE), 0);
    assert_eq!(umount2(&child, MNT_DETACH), 0);
    assert_eq!(create_marker(&t, &peer_child, "after_umount"), 0);
    assert!(marker_exists(&t, &child, "after_umount"));

    best_effort_umount(&peer_child);
    best_effort_umount(&peer);
    best_effort_umount(&base);
    best_effort_rmdir(&child);
    best_effort_rmdir(&peer);
    best_effort_rmdir(&base);
}

/// `LazyUmountPropagatesCompleteSourceSubtree`.
fn lazy_umount_propagates_complete_source_subtree(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let peer = Path::new(m, format_args!("{}/slave", t.root));
    let child = Path::new(m, format_args!("{base}/child"));
    let peer_child = Path::new(m, format_args!("{peer}/child"));
    let grandchild = Path::new(m, format_args!("{child}/grandchild"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &peer), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    assert_eq!(bind(&base, &peer), 0);
    assert_eq!(ensure_dir(&t, &child), 0);
    assert_eq!(mount_ramfs(&t, &child), 0);
    assert_eq!(ensure_dir(&t, &grandchild), 0);
    assert_eq!(mount_ramfs(&t, &grandchild), 0);

    assert_eq!(umount2(&child, MNT_DETACH), 0);
    assert_eq!(create_marker(&t, &peer_child, "subtree_removed"), 0);
    assert!(marker_exists(&t, &child, "subtree_removed"));

    best_effort_umount(&peer_child);
    best_effort_umount(&peer);
    best_effort_umount(&base);
    best_effort_rmdir(&grandchild);
    best_effort_rmdir(&child);
    best_effort_rmdir(&peer);
    best_effort_rmdir(&base);
}

/// `LazyUmountRemovesSelectedRootTopper`.
fn lazy_umount_removes_selected_root_topper(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let peer = Path::new(m, format_args!("{}/slave", t.root));
    let child = Path::new(m, format_args!("{base}/child"));
    let peer_child = Path::new(m, format_args!("{peer}/child"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &peer), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    assert_eq!(bind(&base, &peer), 0);
    assert_eq!(ensure_dir(&t, &child), 0);
    assert_eq!(create_marker(&t, &child, "underlay"), 0);
    assert_eq!(mount_ramfs(&t, &child), 0);
    assert_eq!(create_marker(&t, &child, "lower"), 0);
    assert_eq!(mount_ramfs(&t, &child), 0);
    assert_eq!(create_marker(&t, &child, "topper"), 0);
    assert!(marker_exists(&t, &peer_child, "topper"));

    assert_eq!(umount2(&base, MNT_DETACH), 0);
    assert!(marker_exists(&t, &peer_child, "underlay"));
    assert!(!marker_exists(&t, &peer_child, "lower"));
    assert!(!marker_exists(&t, &peer_child, "topper"));

    best_effort_umount(&peer_child);
    best_effort_umount(&peer);
    best_effort_umount(&base);
    best_effort_rmdir(&child);
    best_effort_rmdir(&peer);
    best_effort_rmdir(&base);
}

/// `UmountRetainsPeerWithPrivateNonRootChild`.
fn umount_retains_peer_with_private_non_root_child(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let peer = Path::new(m, format_args!("{}/slave", t.root));
    let child = Path::new(m, format_args!("{base}/child"));
    let peer_child = Path::new(m, format_args!("{peer}/child"));
    let peer_grandchild = Path::new(m, format_args!("{peer_child}/grandchild"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &peer), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    assert_eq!(bind(&base, &peer), 0);
    assert_eq!(ensure_dir(&t, &child), 0);
    assert_eq!(mount_ramfs(&t, &child), 0);
    assert_eq!(change(&peer_child, MS_PRIVATE), 0);
    assert_eq!(ensure_dir(&t, &peer_grandchild), 0);
    assert_eq!(mount_ramfs(&t, &peer_grandchild), 0);
    assert_eq!(create_marker(&t, &peer_grandchild, "retained"), 0);

    assert_eq!(umount(&child), 0);
    assert!(marker_exists(&t, &peer_grandchild, "retained"));
    assert_eq!(create_marker(&t, &peer_child, "peer_only"), 0);
    assert!(!marker_exists(&t, &child, "peer_only"));

    best_effort_umount(&peer_grandchild);
    best_effort_umount(&peer_child);
    best_effort_umount(&peer);
    best_effort_umount(&base);
    best_effort_rmdir(&peer_grandchild);
    best_effort_rmdir(&child);
    best_effort_rmdir(&peer);
    best_effort_rmdir(&base);
}

/// `UmountRestoresPeerRootCover`.
fn umount_restores_peer_root_cover(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let peer = Path::new(m, format_args!("{}/slave", t.root));
    let child = Path::new(m, format_args!("{base}/child"));
    let peer_child = Path::new(m, format_args!("{peer}/child"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &peer), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    assert_eq!(bind(&base, &peer), 0);
    assert_eq!(ensure_dir(&t, &child), 0);
    assert_eq!(mount_ramfs(&t, &child), 0);
    assert_eq!(change(&peer_child, MS_PRIVATE), 0);
    assert_eq!(mount_ramfs(&t, &peer_child), 0);
    assert_eq!(create_marker(&t, &peer_child, "cover"), 0);

    assert_eq!(change(&child, MS_PRIVATE), 0);
    assert_eq!(umount2(&child, MNT_DETACH), 0);
    assert!(marker_exists(&t, &peer_child, "cover"));
    assert_eq!(create_marker(&t, &peer_child, "cover_only"), 0);
    assert!(!marker_exists(&t, &child, "cover_only"));

    best_effort_umount(&peer_child);
    best_effort_umount(&peer);
    best_effort_umount(&base);
    best_effort_rmdir(&child);
    best_effort_rmdir(&peer);
    best_effort_rmdir(&base);
}

/// `ParentUmountRemovesLockedCrossUserNamespaceCopy`.
fn parent_umount_removes_locked_cross_user_namespace_copy(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let host = Path::new(m, format_args!("{base}/host"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(bind(&base, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    assert_eq!(ensure_dir(&t, &host), 0);
    assert_eq!(mount_ramfs(&t, &host), 0);
    assert_eq!(create_marker(&t, &host, "propagated_marker"), 0);

    let ready_pipe = pipe(m);
    let continue_pipe = pipe(m);

    let child = fork_tid(m.room(1), move || {
        close(ready_pipe[0]);
        close(continue_pipe[1]);
        assert_eq!(unshare(CLONE_NEWUSER | CLONE_NEWNS), 0);
        assert!(marker_exists(&t, &host, "propagated_marker"));
        assert_eq!(umount2(&host, MNT_DETACH), -EINVAL);
        assert_eq!(write_token(&t, ready_pipe[1], b'r'), 1);
        assert_eq!(read_token(&t, continue_pipe[0]), 1);
        assert!(!marker_exists(&t, &host, "propagated_marker"));
        0
    });
    assert!(child >= 0);

    close(ready_pipe[1]);
    close(continue_pipe[0]);
    assert_eq!(read_token(&t, ready_pipe[0]), 1);
    let umount_result = umount(&host);
    let wake_result = write_token(&t, continue_pipe[1], b'c');
    close(ready_pipe[0]);
    close(continue_pipe[1]);

    let exit_status = wait_exited(&t, child);
    assert_eq!(umount_result, 0);
    assert_eq!(wake_result, 1);
    assert_eq!(exit_status, 0);

    best_effort_umount(&base);
    best_effort_rmdir(&host);
    best_effort_rmdir(&base);
}

/// `LazyDetachPreservesLockedPropagatedSubtree`.
fn lazy_detach_preserves_locked_propagated_subtree(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let child_dir = Path::new(m, format_args!("{base}/child"));
    let sibling_dir = Path::new(m, format_args!("{base}/sibling"));
    let grandchild_dir = Path::new(m, format_args!("{child_dir}/grandchild"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(bind(&base, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    assert_eq!(ensure_dir(&t, &child_dir), 0);
    assert_eq!(ensure_dir(&t, &sibling_dir), 0);
    assert_eq!(mount_ramfs(&t, &child_dir), 0);
    assert_eq!(change(&child_dir, MS_PRIVATE), 0);
    assert_eq!(ensure_dir(&t, &grandchild_dir), 0);
    assert_eq!(create_marker(&t, &grandchild_dir, "foo"), 0);
    assert_eq!(mount_ramfs(&t, &grandchild_dir), 0);
    assert_eq!(change(&grandchild_dir, MS_PRIVATE), 0);

    let ready_pipe = pipe(m);
    let continue_pipe = pipe(m);

    let covered_file = m.str("grandchild/foo");
    let child = fork_tid(m.room(1), move || {
        close(ready_pipe[0]);
        close(continue_pipe[1]);
        assert_eq!(unshare(CLONE_NEWUSER | CLONE_NEWNS), 0);
        assert_eq!(write_token(&t, ready_pipe[1], b'r'), 1);
        assert_eq!(read_token(&t, continue_pipe[0]), 1);
        assert_eq!(umount2(&grandchild_dir, MNT_DETACH), -EINVAL);
        let dirfd = ok(syscall(
            OPENAT,
            &[AT_FDCWD, sibling_dir.at.0, O_RDONLY | O_DIRECTORY],
        ));
        assert_eq!(umount2(&sibling_dir, MNT_DETACH), 0);
        // The file under the locked mount must stay covered.
        let fd = syscall(OPENAT, &[dirfd, covered_file, O_RDONLY]);
        if fd >= 0 {
            close(fd as usize);
        }
        close(dirfd);
        assert_eq!(fd, -ENOENT);
        0
    });
    assert!(child >= 0);

    close(ready_pipe[1]);
    close(continue_pipe[0]);
    assert_eq!(read_token(&t, ready_pipe[0]), 1);
    let bind_result = mount(child_dir.at.0, &sibling_dir, 0, MS_BIND | MS_REC);
    let private_result = if bind_result == 0 {
        change(&sibling_dir, MS_PRIVATE | MS_REC)
    } else {
        -1
    };
    let wake_result = write_token(&t, continue_pipe[1], b'c');
    close(ready_pipe[0]);
    close(continue_pipe[1]);

    let exit_status = wait_exited(&t, child);
    assert_eq!(bind_result, 0);
    assert_eq!(private_result, 0);
    assert_eq!(wake_result, 1);
    assert_eq!(exit_status, 0);

    best_effort_umount(&sibling_dir);
    best_effort_umount(&grandchild_dir);
    best_effort_umount(&child_dir);
    best_effort_umount(&base);
    best_effort_rmdir(&grandchild_dir);
    best_effort_rmdir(&child_dir);
    best_effort_rmdir(&sibling_dir);
    best_effort_rmdir(&base);
}

/// `SlaveReceivesMasterPropagationOnly`.
fn slave_receives_master_propagation_only(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let slave = Path::new(m, format_args!("{}/slave", t.root));
    let host_sub = Path::new(m, format_args!("{base}/host"));
    let slave_host_sub = Path::new(m, format_args!("{slave}/host"));
    let slave_local = Path::new(m, format_args!("{slave}/local"));
    let base_local = Path::new(m, format_args!("{base}/local"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &slave), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    assert_eq!(bind(&base, &slave), 0);
    assert_eq!(change(&slave, MS_SLAVE), 0);

    assert_eq!(ensure_dir(&t, &host_sub), 0);
    assert_eq!(mount_ramfs(&t, &host_sub), 0);
    assert_eq!(create_marker(&t, &host_sub, "host_marker"), 0);
    assert!(marker_exists(&t, &slave_host_sub, "host_marker"));

    assert_eq!(ensure_dir(&t, &slave_local), 0);
    assert_eq!(mount_ramfs(&t, &slave_local), 0);
    assert_eq!(create_marker(&t, &slave_local, "slave_marker"), 0);
    assert!(!marker_exists(&t, &base_local, "slave_marker"));

    best_effort_umount(&slave_local);
    best_effort_rmdir(&slave_local);
    best_effort_umount(&host_sub);
    best_effort_rmdir(&host_sub);
    best_effort_umount(&slave);
    best_effort_rmdir(&slave);
    best_effort_umount(&base);
    best_effort_rmdir(&base);
}

/// `SharedSlaveKeepsPeerPropagation`.
fn shared_slave_keeps_peer_propagation(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let slave_a = Path::new(m, format_args!("{}/slave_a", t.root));
    let slave_b = Path::new(m, format_args!("{}/slave_b", t.root));
    let host_sub = Path::new(m, format_args!("{base}/host"));
    let slave_a_host = Path::new(m, format_args!("{slave_a}/host"));
    let slave_b_host = Path::new(m, format_args!("{slave_b}/host"));
    let slave_a_local = Path::new(m, format_args!("{slave_a}/local"));
    let slave_b_local = Path::new(m, format_args!("{slave_b}/local"));
    let base_local = Path::new(m, format_args!("{base}/local"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &slave_a), 0);
    assert_eq!(ensure_dir(&t, &slave_b), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(change(&base, MS_SHARED), 0);
    assert_eq!(bind(&base, &slave_a), 0);
    assert_eq!(change(&slave_a, MS_SLAVE), 0);
    assert_eq!(change(&slave_a, MS_SHARED), 0);
    assert_eq!(bind(&slave_a, &slave_b), 0);

    assert_eq!(ensure_dir(&t, &host_sub), 0);
    assert_eq!(mount_ramfs(&t, &host_sub), 0);
    assert_eq!(create_marker(&t, &host_sub, "host_marker"), 0);
    assert!(marker_exists(&t, &slave_a_host, "host_marker"));
    assert!(marker_exists(&t, &slave_b_host, "host_marker"));

    assert_eq!(ensure_dir(&t, &slave_a_local), 0);
    assert_eq!(mount_ramfs(&t, &slave_a_local), 0);
    assert_eq!(create_marker(&t, &slave_a_local, "slave_marker"), 0);
    assert!(marker_exists(&t, &slave_b_local, "slave_marker"));
    assert!(!marker_exists(&t, &base_local, "slave_marker"));

    best_effort_umount(&slave_a_local);
    best_effort_rmdir(&slave_a_local);
    best_effort_umount(&host_sub);
    best_effort_rmdir(&host_sub);
    best_effort_umount(&slave_b);
    best_effort_rmdir(&slave_b);
    best_effort_umount(&slave_a);
    best_effort_rmdir(&slave_a);
    best_effort_umount(&base);
    best_effort_rmdir(&base);
}

/// `DeepSlaveUnmountFollowsImmediateMasterChain`.
fn deep_slave_unmount_follows_immediate_master_chain(m: &mut User, t: Fixture) {
    let master = Path::new(m, format_args!("{}/base", t.root));
    let middle = Path::new(m, format_args!("{}/slave_a", t.root));
    let leaf = Path::new(m, format_args!("{}/slave_b", t.root));
    let master_host = Path::new(m, format_args!("{master}/host"));
    let middle_host = Path::new(m, format_args!("{middle}/host"));
    let leaf_host = Path::new(m, format_args!("{leaf}/host"));

    assert_eq!(ensure_dir(&t, &master), 0);
    assert_eq!(ensure_dir(&t, &middle), 0);
    assert_eq!(ensure_dir(&t, &leaf), 0);
    assert_eq!(mount_ramfs(&t, &master), 0);
    assert_eq!(change(&master, MS_SHARED), 0);
    assert_eq!(bind(&master, &middle), 0);
    assert_eq!(change(&middle, MS_SLAVE), 0);
    assert_eq!(change(&middle, MS_SHARED), 0);
    assert_eq!(bind(&middle, &leaf), 0);
    assert_eq!(change(&leaf, MS_SLAVE), 0);

    assert_eq!(ensure_dir(&t, &master_host), 0);
    assert_eq!(mount_ramfs(&t, &master_host), 0);
    assert_eq!(create_marker(&t, &master_host, "chain_marker"), 0);
    assert!(marker_exists(&t, &middle_host, "chain_marker"));
    assert!(marker_exists(&t, &leaf_host, "chain_marker"));

    assert_eq!(umount(&master_host), 0);
    assert!(!marker_exists(&t, &master_host, "chain_marker"));
    assert!(!marker_exists(&t, &middle_host, "chain_marker"));
    assert!(!marker_exists(&t, &leaf_host, "chain_marker"));

    best_effort_umount(&leaf);
    best_effort_umount(&middle);
    best_effort_umount(&master);
}

/// `BindSharedSourceIntoSharedTargetUpdatesPropagatedClone`.
fn bind_shared_source_into_shared_target_updates_propagated_clone(m: &mut User, t: Fixture) {
    let src = Path::new(m, format_args!("{}/src", t.root));
    let target_a = Path::new(m, format_args!("{}/target_a", t.root));
    let target_b = Path::new(m, format_args!("{}/target_b", t.root));
    let bind_a = Path::new(m, format_args!("{target_a}/bind"));
    let bind_b = Path::new(m, format_args!("{target_b}/bind"));
    let src_host = Path::new(m, format_args!("{src}/host"));
    let bind_a_host = Path::new(m, format_args!("{bind_a}/host"));
    let bind_b_host = Path::new(m, format_args!("{bind_b}/host"));

    assert_eq!(ensure_dir(&t, &src), 0);
    assert_eq!(ensure_dir(&t, &target_a), 0);
    assert_eq!(ensure_dir(&t, &target_b), 0);
    assert_eq!(mount_ramfs(&t, &src), 0);
    assert_eq!(mount_ramfs(&t, &target_a), 0);
    assert_eq!(change(&src, MS_SHARED), 0);
    assert_eq!(change(&target_a, MS_SHARED), 0);
    assert_eq!(bind(&target_a, &target_b), 0);

    assert_eq!(ensure_dir(&t, &bind_a), 0);
    assert_eq!(bind(&src, &bind_a), 0);

    assert_eq!(ensure_dir(&t, &src_host), 0);
    assert_eq!(mount_ramfs(&t, &src_host), 0);
    assert_eq!(create_marker(&t, &src_host, "host_marker"), 0);
    assert!(marker_exists(&t, &bind_a_host, "host_marker"));
    assert!(marker_exists(&t, &bind_b_host, "host_marker"));

    best_effort_umount(&src_host);
    best_effort_rmdir(&src_host);
    best_effort_umount(&bind_a);
    best_effort_rmdir(&bind_a);
    best_effort_umount(&target_b);
    best_effort_rmdir(&target_b);
    best_effort_umount(&target_a);
    best_effort_rmdir(&target_a);
    best_effort_umount(&src);
    best_effort_rmdir(&src);
}

/// `BindSharedSlaveIntoSharedTargetRegistersPropagatedCloneAsSlave`.
fn bind_shared_slave_into_shared_target_registers_propagated_clone_as_slave(
    m: &mut User,
    t: Fixture,
) {
    let master = Path::new(m, format_args!("{}/master", t.root));
    let source = Path::new(m, format_args!("{}/source", t.root));
    let target_a = Path::new(m, format_args!("{}/target_a", t.root));
    let target_b = Path::new(m, format_args!("{}/target_b", t.root));
    let bind_a = Path::new(m, format_args!("{target_a}/bind"));
    let bind_b = Path::new(m, format_args!("{target_b}/bind"));
    let master_host = Path::new(m, format_args!("{master}/host"));
    let source_host = Path::new(m, format_args!("{source}/host"));
    let bind_a_host = Path::new(m, format_args!("{bind_a}/host"));
    let bind_b_host = Path::new(m, format_args!("{bind_b}/host"));

    assert_eq!(ensure_dir(&t, &master), 0);
    assert_eq!(ensure_dir(&t, &source), 0);
    assert_eq!(ensure_dir(&t, &target_a), 0);
    assert_eq!(ensure_dir(&t, &target_b), 0);
    assert_eq!(mount_ramfs(&t, &master), 0);
    assert_eq!(mount_ramfs(&t, &target_a), 0);
    assert_eq!(change(&master, MS_SHARED), 0);
    assert_eq!(bind(&master, &source), 0);
    assert_eq!(change(&source, MS_SLAVE), 0);
    assert_eq!(change(&source, MS_SHARED), 0);
    assert_eq!(change(&target_a, MS_SHARED), 0);
    assert_eq!(bind(&target_a, &target_b), 0);

    assert_eq!(ensure_dir(&t, &bind_a), 0);
    assert_eq!(bind(&source, &bind_a), 0);

    assert_eq!(ensure_dir(&t, &master_host), 0);
    assert_eq!(mount_ramfs(&t, &master_host), 0);
    assert_eq!(create_marker(&t, &master_host, "host_marker"), 0);
    assert!(marker_exists(&t, &source_host, "host_marker"));
    assert!(marker_exists(&t, &bind_a_host, "host_marker"));
    assert!(marker_exists(&t, &bind_b_host, "host_marker"));

    best_effort_umount(&master_host);
    best_effort_rmdir(&master_host);
    best_effort_umount(&bind_a);
    best_effort_rmdir(&bind_a);
    best_effort_umount(&target_b);
    best_effort_rmdir(&target_b);
    best_effort_umount(&target_a);
    best_effort_rmdir(&target_a);
    best_effort_umount(&source);
    best_effort_rmdir(&source);
    best_effort_umount(&master);
    best_effort_rmdir(&master);
}

/// `RecursiveTypeChangesMatchLinuxMountinfoSemantics`.
fn recursive_type_changes_match_linux_mountinfo_semantics(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let child = Path::new(m, format_args!("{base}/child"));
    let grandchild = Path::new(m, format_args!("{child}/grandchild"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &child), 0);
    assert_eq!(mount_ramfs(&t, &child), 0);
    assert_eq!(ensure_dir(&t, &grandchild), 0);
    assert_eq!(mount_ramfs(&t, &grandchild), 0);

    let paths = [base, child, grandchild];

    assert_eq!(change(&base, MS_REC | MS_SHARED), 0);
    let tags = read_propagation_snapshot(&t, &paths).unwrap();
    assert!(tags[0].shared > 0);
    assert!(tags[1].shared > 0);
    assert!(tags[2].shared > 0);
    assert_ne!(tags[0].shared, tags[1].shared);
    assert_ne!(tags[0].shared, tags[2].shared);
    assert_ne!(tags[1].shared, tags[2].shared);

    // Linux do_make_slave() turns a shared group of one mount that has no
    // master into private; MS_SLAVE does not manufacture a master.
    assert_eq!(change(&base, MS_REC | MS_SLAVE), 0);
    for tag in read_propagation_snapshot(&t, &paths).unwrap() {
        assert_eq!(tag.shared, -1);
        assert_eq!(tag.master, -1);
        assert!(!tag.unbindable);
    }

    assert_eq!(change(&base, MS_REC | MS_UNBINDABLE), 0);
    for tag in read_propagation_snapshot(&t, &paths).unwrap() {
        assert_eq!(tag.shared, -1);
        assert_eq!(tag.master, -1);
        assert!(tag.unbindable);
    }

    assert_eq!(change(&base, MS_REC | MS_PRIVATE), 0);
    for tag in read_propagation_snapshot(&t, &paths).unwrap() {
        assert_eq!(tag.shared, -1);
        assert_eq!(tag.master, -1);
        assert_eq!(tag.propagate_from, -1);
        assert!(!tag.unbindable);
    }
}

/// The pipes between the processes of the next test. All workers wait for the
/// parent at `start`; the toggler talks to the observer through `activity` and
/// hears from it, and first from every worker, through `ready`; it starts the
/// two others through `worker_activity`, and they tell it through `worker_done`
/// that they are through.
#[derive(Clone, Copy)]
struct Pipes {
    start: [usize; 2],
    activity: [usize; 2],
    ready: [usize; 2],
    worker_activity: [usize; 2],
    worker_done: [usize; 2],
}

/// The two states between which the toggler switches, with their tokens.
const PHASES: [(usize, u8); 2] = [(MS_SHARED, b'S'), (MS_PRIVATE, b'P')];

/// Makes the tree at `base` shared and private in turn, 1024 times.
fn toggler(t: &Fixture, base: &Path, pipes: Pipes) {
    close(pipes.start[1]);
    close(pipes.activity[0]);
    close(pipes.ready[1]);
    close(pipes.worker_activity[0]);
    close(pipes.worker_done[1]);
    assert!(receive::<1>(t, pipes.start[0]).is_some());
    assert!(receive::<3>(t, pipes.ready[0]).is_some());
    assert!(send(t, pipes.activity[1], b"A"));
    assert_eq!(receive(t, pipes.ready[0]), Some([b'O']));
    for (phase, token) in PHASES {
        assert_eq!(change(base, MS_REC | phase), 0);
        assert!(send(t, pipes.activity[1], &[token]));
        assert_eq!(receive(t, pipes.ready[0]), Some([token]));
    }
    assert!(send(t, pipes.worker_activity[1], b"AA"));
    for i in 0..1024 {
        let kind = if i & 1 == 0 { MS_SHARED } else { MS_PRIVATE };
        assert_eq!(change(base, MS_REC | kind), 0);
        if i & 15 == 15 {
            syscall(SCHED_YIELD, &[]);
        }
        // The stress phase must not outrun the observer. The token at its
        // midpoint keeps a snapshot from before it from satisfying this
        // hand-off.
        if i == 511 {
            assert!(send(t, pipes.activity[1], b"M"));
            assert_eq!(receive(t, pipes.ready[0]), Some([b'X']));
        }
    }
    assert!(receive::<2>(t, pipes.worker_done[0]).is_some());
    assert!(send(t, pipes.activity[1], b"D"));
}

/// Reads snapshots of the three mounts, which must be in one state in each.
fn observer(t: &Fixture, paths: &[Path; 3], pipes: Pipes) {
    close(pipes.start[1]);
    close(pipes.activity[1]);
    close(pipes.ready[0]);
    close(pipes.worker_activity[0]);
    close(pipes.worker_activity[1]);
    close(pipes.worker_done[0]);
    close(pipes.worker_done[1]);
    assert!(receive::<1>(t, pipes.start[0]).is_some());
    assert!(send(t, pipes.ready[1], b"R"));
    assert_eq!(receive(t, pipes.activity[0]), Some([b'A']));
    assert!(send(t, pipes.ready[1], b"O"));
    // Both states are seen for certain before the stress phase: in that phase the
    // observer need not happen to see both, as sched_yield() is no hand-off.
    for (phase, token) in PHASES {
        assert_eq!(receive(t, pipes.activity[0]), Some([token]));
        let tags = read_propagation_snapshot_once(t, paths).unwrap();
        assert!(snapshot_is_uniform(&tags));
        assert_eq!(tags[0].shared > 0, phase == MS_SHARED);
        assert!(send(t, pipes.ready[1], &[token]));
    }
    assert_eq!(receive(t, pipes.activity[0]), Some([b'M']));
    let tags = read_propagation_snapshot_once(t, paths).unwrap();
    assert!(snapshot_is_uniform(&tags));
    assert!(send(t, pipes.ready[1], b"X"));

    let flags = ok(syscall(FCNTL, &[pipes.activity[0], F_GETFL, 0]));
    let nonblocking = [pipes.activity[0], F_SETFL, flags | O_NONBLOCK];
    assert_eq!(syscall(FCNTL, &nonblocking), 0);
    loop {
        let status = read_token(t, pipes.activity[0]);
        if status == 1 && t.tokens.load() == b'D' {
            break;
        }
        assert!(status > 0 || status == -EAGAIN || status == -EINTR);
        let tags = read_propagation_snapshot_once(t, paths).unwrap();
        assert!(snapshot_is_uniform(&tags));
    }
}

/// What the namespace copier and the topology worker do before they start.
fn start_worker(t: &Fixture, pipes: Pipes) {
    close(pipes.start[1]);
    close(pipes.activity[0]);
    close(pipes.activity[1]);
    close(pipes.ready[0]);
    close(pipes.worker_activity[1]);
    close(pipes.worker_done[0]);
    assert!(receive::<1>(t, pipes.start[0]).is_some());
    assert!(send(t, pipes.ready[1], b"R"));
    assert!(receive::<1>(t, pipes.worker_activity[0]).is_some());
}

/// Copies the mount namespace while the tree changes; the copy must be in one
/// state.
fn namespace_copier(t: &Fixture, paths: &[Path; 3], pipes: Pipes) {
    start_worker(t, pipes);
    assert_eq!(unshare(CLONE_NEWNS), 0);
    let tags = read_propagation_snapshot_once(t, paths).unwrap();
    assert!(snapshot_is_uniform(&tags));
    assert!(send(t, pipes.worker_done[1], b"D"));
}

/// Mounts and unmounts at `dynamic`, in the tree that changes.
fn topology_worker(t: &Fixture, dynamic: &Path, pipes: Pipes) {
    start_worker(t, pipes);
    for _ in 0..32 {
        assert_eq!(mount_ramfs(t, dynamic), 0);
        assert_eq!(umount(dynamic), 0);
    }
    assert!(send(t, pipes.worker_done[1], b"D"));
}

/// `RecursiveChangesAreAtomicAgainstSnapshotsAndNamespaceCopy`. When a pipe, a
/// fork or a worker fails, the C test closes the pipes and kills the workers;
/// here the failed assertion ends the program.
fn recursive_changes_are_atomic_against_snapshots_and_namespace_copy(m: &mut User, t: Fixture) {
    let base = Path::new(m, format_args!("{}/base", t.root));
    let child = Path::new(m, format_args!("{base}/child"));
    let grandchild = Path::new(m, format_args!("{child}/grandchild"));
    let dynamic = Path::new(m, format_args!("{base}/dynamic"));

    assert_eq!(ensure_dir(&t, &base), 0);
    assert_eq!(mount_ramfs(&t, &base), 0);
    assert_eq!(ensure_dir(&t, &child), 0);
    assert_eq!(mount_ramfs(&t, &child), 0);
    assert_eq!(ensure_dir(&t, &grandchild), 0);
    assert_eq!(mount_ramfs(&t, &grandchild), 0);
    assert_eq!(ensure_dir(&t, &dynamic), 0);

    // The snapshots compare three records of one slice. That they fit is
    // checked before the workers race, so that a larger mount table does not
    // look like a change that is not atomic.
    let paths = [base, child, grandchild];
    assert!(
        read_propagation_snapshot_once(&t, &paths).is_some(),
        "test mounts must fit as complete lines in the first mountinfo page"
    );

    let pipes = Pipes {
        start: pipe(m),
        activity: pipe(m),
        ready: pipe(m),
        worker_activity: pipe(m),
        worker_done: pipe(m),
    };
    let toggler = fork_tid(m.room(1), move || {
        toggler(&t, &base, pipes);
        0
    });
    assert!(toggler >= 0);
    let observer = fork_tid(m.room(1), move || {
        observer(&t, &paths, pipes);
        0
    });
    assert!(observer >= 0);
    let copier = fork_tid(m.room(1), move || {
        namespace_copier(&t, &paths, pipes);
        0
    });
    assert!(copier >= 0);
    let topology = fork_tid(m.room(1), move || {
        topology_worker(&t, &dynamic, pipes);
        0
    });
    assert!(topology >= 0);

    close(pipes.start[0]);
    close(pipes.activity[0]);
    close(pipes.activity[1]);
    close(pipes.ready[0]);
    close(pipes.ready[1]);
    close(pipes.worker_activity[0]);
    close(pipes.worker_activity[1]);
    close(pipes.worker_done[0]);
    close(pipes.worker_done[1]);
    assert!(send(&t, pipes.start[1], b"ssss"));
    close(pipes.start[1]);
    wait_children_until(&t, [toggler, observer, copier, topology], 20);

    // One final state, now that the topology worker has stopped; a mount that
    // raced into the tree may have inherited an earlier one.
    assert_eq!(change(&base, MS_REC | MS_PRIVATE), 0);
    let tags = read_propagation_snapshot(&t, &paths).unwrap();
    assert!(snapshot_is_uniform(&tags));
    assert_eq!(tags[0].shared, -1);
}

pub fn main() {
    let tests: [fn(&mut User, Fixture); 24] = [
        propagation_flags_are_strictly_validated,
        group_id_is_reused_only_after_last_peer_leaves,
        propagated_mount_preserves_source_metadata,
        cross_user_namespace_can_make_locked_root_private,
        cross_user_copy_is_one_way_and_keeps_attribute_locks_across_copy,
        same_user_namespace_copy_remains_in_shared_peer_group,
        cross_user_copy_cannot_reconfigure_source_superblock,
        user_and_mount_namespace_creation_order_matches_linux,
        cross_user_shared_slave_uses_source_as_immediate_master,
        ordinary_umount_rejects_mounted_descendant,
        umount_uses_exact_edge_after_child_becomes_private,
        lazy_umount_propagates_complete_source_subtree,
        lazy_umount_removes_selected_root_topper,
        umount_retains_peer_with_private_non_root_child,
        umount_restores_peer_root_cover,
        parent_umount_removes_locked_cross_user_namespace_copy,
        lazy_detach_preserves_locked_propagated_subtree,
        slave_receives_master_propagation_only,
        shared_slave_keeps_peer_propagation,
        deep_slave_unmount_follows_immediate_master_chain,
        bind_shared_source_into_shared_target_updates_propagated_clone,
        bind_shared_slave_into_shared_target_registers_propagated_clone_as_slave,
        recursive_type_changes_match_linux_mountinfo_semantics,
        recursive_changes_are_atomic_against_snapshots_and_namespace_copy,
    ];
    let memory = User::new(0x8000);
    for test in tests {
        // Every test uses the same memory from its start, like a stack.
        let mut m = memory;
        let t = set_up(&mut m);
        test(&mut m, t);
        tear_down(&t);
    }
    exit_group(0)
}
