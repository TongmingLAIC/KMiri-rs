//! DragonOS, `mount_control.cc`: the new mount API on a mount that is already
//! there. `fspick` takes a mount or, with an empty path, the directory of a
//! descriptor, and its flags decide whether the descriptor may cross an
//! `execve`; `fsconfig` reconfigures the superblock that it picked, also
//! through a `dup` of it, and keeps the flags that a round does not select;
//! a round that selects `dirsync`, which a reconfiguration may not change,
//! fails without changing anything (not `sync` either) and poisons the context; `fsopen` rejects a
//! parameter at `fsconfig` and may be retried; `fsmount` moves the context
//! into reconfiguration; and `umount2` does not trim the white space of a
//! target, so a mount with a trailing space stays where it is.
//! From `mount_control.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const LSEEK: usize = 8;
const ACCESS: usize = 21;
const DUP: usize = 32;
const FCNTL: usize = 72;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const SYMLINK: usize = 88;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const UNSHARE: usize = 272;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;
const MOVE_MOUNT: usize = 429;
const FSOPEN: usize = 430;
const FSCONFIG: usize = 431;
const FSMOUNT: usize = 432;
const FSPICK: usize = 433;

// The flags of the calls (`fcntl.h`, `sys/mount.h`, `sys/stat.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_DIRECTORY: usize = 0x10000;
const O_PATH: usize = 0x20_0000;
const O_CLOEXEC: usize = 0x80000;

const F_GETFD: usize = 1;
const FD_CLOEXEC: isize = 1;

const MS_RDONLY: usize = 1;
const MS_NOSUID: usize = 2;
const MS_NODEV: usize = 4;
const MS_NOEXEC: usize = 8;
const MS_REMOUNT: usize = 0x20;
const MS_DIRSYNC: usize = 0x80;
const MS_BIND: usize = 0x1000;
const MS_REC: usize = 0x4000;
const MS_PRIVATE: usize = 0x40000;

const MNT_DETACH: usize = 2;
const UMOUNT_NOFOLLOW: usize = 8;

const CLONE_NEWNS: usize = 0x20000;

const FSPICK_CLOEXEC: usize = 1;
const FSPICK_SYMLINK_NOFOLLOW: usize = 2;
const FSPICK_NO_AUTOMOUNT: usize = 4;
const FSPICK_EMPTY_PATH: usize = 8;

const FSCONFIG_SET_FLAG: usize = 0;
const FSCONFIG_SET_STRING: usize = 1;
const FSCONFIG_CMD_CREATE: usize = 6;
const FSCONFIG_CMD_RECONFIGURE: usize = 7;

const MOVE_MOUNT_F_EMPTY_PATH: usize = 4;

const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;

// The errors that the test expects.
const ENOENT: isize = 2;
const EBADF: isize = 9;
const EBUSY: isize = 16;
const EINVAL: isize = 22;

const F_OK: usize = 0;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_blksize` at 56.
const STAT_SIZE: usize = 144;
const ST_BLKSIZE: usize = 56;

/// The block that `getline` reads: the `st_blksize` of the file, or `BUFSIZ`.
const BUFSIZ: usize = 8192;

/// A path of the test.
const PATH_CAP: usize = 96;

/// The whole of `/proc/self/mounts`, which is a few hundred bytes here.
const MOUNTS_CAP: usize = BUFSIZ;

/// The mounts that one test makes and its `TearDown` takes down.
const MOUNT_LIST_CAP: usize = 4;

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

/// The buffers that the tests share: one `struct stat`, and the block that
/// `mount_option` reads `/proc/self/mounts` into.
#[derive(Clone, Copy)]
struct Bufs {
    stat: UPtr<u8>,
    read: UPtr<u8>,
}

/// What one test has: its directory of `/tmp`, the two directories in it, the
/// link of the root, and the mounts that its `TearDown` takes down.
struct Env {
    root: Text,
    src: Text,
    alias: Text,
    link: Text,
    mounts: [Option<Text>; MOUNT_LIST_CAP],
    mount_len: usize,
}

/// `SetUp`: a private mount namespace, `/tmp` if it is missing, and a `tmpfs`
/// on `src`.
fn setup(m: &mut User, b: Bufs, name: &[u8]) -> Env {
    assert_eq!(syscall(UNSHARE, &[CLONE_NEWNS]), 0);
    let slash = m.str("/");
    assert_eq!(syscall(MOUNT, &[0, slash, 0, MS_REC | MS_PRIVATE, 0]), 0);
    let tmp = m.str("/tmp");
    if syscall(NEWFSTATAT, &[AT_FDCWD as usize, tmp, b.stat.0, 0]) != 0 {
        assert_eq!(syscall(MKDIR, &[tmp, 0o777]), 0);
    }

    // `mkdtemp("/tmp/mount_control_XXXXXX")`, with a fixed six.
    let mut root = Text::new(m, PATH_CAP);
    root.push(b"/tmp/mount_control_");
    root.push(name);
    assert_eq!(syscall(MKDIR, &[root.ptr(), 0o700]), 0);

    let src = join(m, &root, b"/src");
    let alias = join(m, &root, b"/alias");
    let link = join(m, &root, b"/link");
    assert_eq!(syscall(MKDIR, &[src.ptr(), 0o755]), 0);
    assert_eq!(syscall(MKDIR, &[alias.ptr(), 0o755]), 0);
    let source = m.str("mount_control");
    let kind = m.str("tmpfs");
    let mode = m.str("mode=0755");
    assert_eq!(syscall(MOUNT, &[source, src.ptr(), kind, 0, mode]), 0);

    let mut mounts = [None; MOUNT_LIST_CAP];
    mounts[0] = Some(src);
    Env {
        root,
        src,
        alias,
        link,
        mounts,
        mount_len: 1,
    }
}

/// `TearDown`: the mounts, in reverse order, then the directories.
fn teardown(env: &mut Env) {
    while env.mount_len > 0 {
        env.mount_len -= 1;
        let target = env.mounts[env.mount_len].unwrap();
        let result = syscall(UMOUNT2, &[target.ptr(), MNT_DETACH]);
        assert!(
            result == 0 || result == -EINVAL || result == -ENOENT,
            "cleanup umount"
        );
    }
    if env.root.len != 0 {
        syscall(UNLINK, &[env.link.ptr()]);
        syscall(RMDIR, &[env.alias.ptr()]);
        syscall(RMDIR, &[env.src.ptr()]);
        syscall(RMDIR, &[env.root.ptr()]);
    }
}

/// `mount_tmpfs_with_marker`: a `tmpfs` on `path`, with a marker file on it.
fn mount_tmpfs_with_marker(m: &mut User, env: &mut Env, path: &Text) {
    let source = m.str("mount_control");
    let kind = m.str("tmpfs");
    assert_eq!(syscall(MOUNT, &[source, path.ptr(), kind, 0, 0]), 0);
    // A trailing slash also lets teardown address the exact directory on
    // kernels that still trim white space from umount targets.
    let mounted = join(m, path, b"/");
    env.mounts[env.mount_len] = Some(mounted);
    env.mount_len += 1;
    let marker = join(m, path, b"/marker");
    let fd = syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            marker.ptr(),
            O_WRONLY | O_CREAT | O_EXCL,
            0o600,
        ],
    );
    assert!(fd >= 0, "open marker: {}", -fd);
    syscall(CLOSE, &[fd as usize]);
}

/// `bind_alias`: a bind mount of `src` on `alias`, remounted with `flags`.
fn bind_alias(env: &mut Env, flags: usize) {
    assert_eq!(
        syscall(MOUNT, &[env.src.ptr(), env.alias.ptr(), 0, MS_BIND, 0]),
        0
    );
    env.mounts[env.mount_len] = Some(env.alias);
    env.mount_len += 1;
    if flags != 0 {
        assert_eq!(
            syscall(
                MOUNT,
                &[0, env.alias.ptr(), 0, MS_REMOUNT | MS_BIND | flags, 0]
            ),
            0
        );
    }
}

/// The first `byte` of `data` from `from`, or none.
fn memchr(data: &[u8], from: usize, byte: u8) -> Option<usize> {
    let mut i = from;
    while i < data.len() {
        if data[i] == byte {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// The first line of `data` whose target is `path`: the offset just after the
/// line, and whether `wanted` is one of its complete option tokens. The
/// options are compared as whole tokens, so that `sync` is not found in
/// `dirsync`.
fn find_mount(data: &[u8], path: &[u8], wanted: &[u8]) -> Option<(usize, bool)> {
    let mut at = 0;
    while at < data.len() {
        let end = match memchr(data, at, b'\n') {
            Some(end) => end,
            None => break,
        };
        let mut fields = data[at..end]
            .split(|&c| c == b' ')
            .filter(|field| !field.is_empty());
        let _ = fields.next();
        if fields.next() == Some(path) {
            let _ = fields.next();
            let options = fields.next().unwrap_or(&[]);
            let found = options.split(|&c| c == b',').any(|item| item == wanted);
            return Some((end + 1, found));
        }
        at = end + 1;
    }
    None
}

/// `mount_option`: whether the mount whose target is `path` has the complete
/// option token `wanted`. `/proc/self/mounts` is read as the C library's
/// `getline` reads it: in blocks of the `st_blksize` of the file, and only
/// until the line of that mount is complete.
fn mount_option(m: &mut User, b: Bufs, path: &Text, wanted: &[u8]) -> bool {
    let name = m.str("/proc/self/mounts");
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, name, O_RDONLY]);
    assert!(fd >= 0, "read mount options: {}", -fd);
    let fd = fd as usize;
    syscall(FSTAT, &[fd, b.stat.0]);
    let block = b.stat.field::<i64>(ST_BLKSIZE).load();
    let block = if block > 0 && block < BUFSIZ as i64 {
        block as usize
    } else {
        BUFSIZ
    };

    let mut path_bytes = [0u8; PATH_CAP];
    path.at.get(&mut path_bytes[..path.len]);
    let mut data = [0u8; MOUNTS_CAP];
    let mut len = 0;
    let mut found = false;
    let mut matched = false;
    let mut after = 0;
    loop {
        let n = syscall(READ, &[fd, b.read.0, block]);
        if n <= 0 {
            break;
        }
        let n = n as usize;
        assert!(len + n <= data.len(), "/proc/self/mounts does not fit");
        b.read.get(&mut data[len..len + n]);
        len += n;
        if let Some((end, has)) = find_mount(&data[..len], &path_bytes[..path.len], wanted) {
            matched = true;
            found = has;
            after = end;
            break;
        }
    }
    // `fclose` seeks back over what `getline` has not consumed.
    if matched && after < len {
        syscall(LSEEK, &[fd, 0, SEEK_CUR]);
        syscall(LSEEK, &[fd, after, SEEK_SET]);
    }
    syscall(CLOSE, &[fd]);
    assert!(matched, "mount options absent");
    found
}

/// `UmountDoesNotTrimMissingTargets`.
fn umount_does_not_trim_missing_targets(m: &mut User, b: Bufs) {
    let mut env = setup(m, b, b"AAAAAA");
    let target = join(m, &env.src, b"/m");
    let marker = join(m, &target, b"/marker");
    assert_eq!(syscall(MKDIR, &[target.ptr(), 0o700]), 0);

    // A white space or an empty target before and after, and a detach. The
    // last case is the empty path itself.
    let cases: [(&[u8], &[u8], usize, bool); 9] = [
        (b"", b" ", 0, false),
        (b"", b"\t", 0, false),
        (b"", b"\n", 0, false),
        (b"", b"\r", 0, false),
        (b"", b"\xc2\xa0", 0, false),
        (b"", b"\xe3\x80\x80", 0, false),
        (b" ", b"", 0, false),
        (b"", b" ", MNT_DETACH, false),
        (b"", b"", 0, true),
    ];
    for (prefix, suffix, flags, empty) in cases {
        mount_tmpfs_with_marker(m, &mut env, &target);
        let mut path = Text::new(m, PATH_CAP);
        if !empty {
            path.push(prefix);
            path.push_text(&target);
            path.push(suffix);
        }
        let rc = syscall(UMOUNT2, &[path.ptr(), flags]);
        assert_eq!(rc, -ENOENT);
        assert_eq!(syscall(ACCESS, &[marker.ptr(), F_OK]), 0);
        if rc != 0 {
            assert_eq!(syscall(UMOUNT2, &[target.ptr(), 0]), 0);
        }
        env.mount_len -= 1;
    }
    teardown(&mut env);
}

/// `UmountDistinguishesAdjacentTargetsWithWhitespace`.
fn umount_distinguishes_adjacent_targets_with_whitespace(m: &mut User, b: Bufs) {
    let mut env = setup(m, b, b"BBBBBB");
    let plain = join(m, &env.src, b"/m");
    let mut spaced = Text::new(m, PATH_CAP);
    spaced.push_text(&plain);
    spaced.push(b" ");
    let spaced_dir = join(m, &spaced, b"/");
    let spaced_marker = join(m, &spaced, b"/marker");
    let plain_marker = join(m, &plain, b"/marker");
    assert_eq!(syscall(MKDIR, &[plain.ptr(), 0o700]), 0);
    assert_eq!(syscall(MKDIR, &[spaced_dir.ptr(), 0o700]), 0);

    mount_tmpfs_with_marker(m, &mut env, &plain);
    mount_tmpfs_with_marker(m, &mut env, &spaced);
    assert_eq!(syscall(SYMLINK, &[spaced.ptr(), env.link.ptr()]), 0);

    let rc = syscall(UMOUNT2, &[env.link.ptr(), UMOUNT_NOFOLLOW]);
    assert_eq!(rc, -EINVAL);
    assert_eq!(syscall(ACCESS, &[spaced_marker.ptr(), F_OK]), 0);
    assert_eq!(syscall(UMOUNT2, &[spaced.ptr(), 0]), 0);
    assert_eq!(syscall(ACCESS, &[plain_marker.ptr(), F_OK]), 0);
    assert_eq!(syscall(ACCESS, &[spaced_marker.ptr(), F_OK]), -ENOENT);
    teardown(&mut env);
}

/// `PickFlagsRootSymlinkAndEmptyPath`.
fn pick_flags_root_symlink_and_empty_path(m: &mut User, b: Bufs) {
    let mut env = setup(m, b, b"CCCCCC");
    let empty = m.str("");
    let plain = ok(syscall(FSPICK, &[AT_FDCWD as usize, env.src.ptr(), 0]));
    assert_eq!(syscall(FCNTL, &[plain, F_GETFD, 0]) & FD_CLOEXEC, 0);
    let cloexec = ok(syscall(
        FSPICK,
        &[
            AT_FDCWD as usize,
            env.src.ptr(),
            FSPICK_CLOEXEC | FSPICK_NO_AUTOMOUNT,
        ],
    ));
    assert_ne!(syscall(FCNTL, &[cloexec, F_GETFD, 0]) & FD_CLOEXEC, 0);

    // A flag that is not one of `fspick`, and two directories that are not the
    // root of a mount: that of the test, and one inside the mount.
    assert_eq!(
        syscall(FSPICK, &[AT_FDCWD as usize, env.src.ptr(), 0x8000_0000]),
        -EINVAL
    );
    assert_eq!(
        syscall(FSPICK, &[AT_FDCWD as usize, env.root.ptr(), 0]),
        -EINVAL
    );
    let child = join(m, &env.src, b"/child");
    assert_eq!(syscall(MKDIR, &[child.ptr(), 0o755]), 0);
    assert_eq!(
        syscall(FSPICK, &[AT_FDCWD as usize, child.ptr(), 0]),
        -EINVAL
    );

    // A symlink is followed, unless the flag says not to.
    assert_eq!(syscall(SYMLINK, &[env.src.ptr(), env.link.ptr()]), 0);
    let followed = ok(syscall(FSPICK, &[AT_FDCWD as usize, env.link.ptr(), 0]));
    assert_eq!(
        syscall(
            FSPICK,
            &[AT_FDCWD as usize, env.link.ptr(), FSPICK_SYMLINK_NOFOLLOW,]
        ),
        -EINVAL
    );

    // An empty path names the directory of the descriptor.
    let path = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            env.src.ptr(),
            O_PATH | O_DIRECTORY | O_CLOEXEC,
            0,
        ],
    ));
    let picked = ok(syscall(
        FSPICK,
        &[path, empty, FSPICK_EMPTY_PATH | FSPICK_CLOEXEC],
    ));
    assert_ne!(syscall(FCNTL, &[picked, F_GETFD, 0]) & FD_CLOEXEC, 0);
    assert_eq!(syscall(FSPICK, &[path, empty, 0]), -ENOENT);
    assert_eq!(
        syscall(FSPICK, &[usize::MAX, empty, FSPICK_EMPTY_PATH]),
        -EBADF
    );

    // The `Fd` destructors, in reverse order.
    syscall(CLOSE, &[picked]);
    syscall(CLOSE, &[path]);
    syscall(CLOSE, &[followed]);
    syscall(CLOSE, &[cloexec]);
    syscall(CLOSE, &[plain]);
    teardown(&mut env);
}

/// `DupSharesContextAndPickCannotFsmount`.
fn dup_shares_context_and_pick_cannot_fsmount(m: &mut User, b: Bufs) {
    let mut env = setup(m, b, b"DDDDDD");
    let fs = ok(syscall(
        FSPICK,
        &[AT_FDCWD as usize, env.src.ptr(), FSPICK_CLOEXEC],
    ));
    let copy = ok(syscall(DUP, &[fs]));
    assert_eq!(syscall(FCNTL, &[copy, F_GETFD, 0]) & FD_CLOEXEC, 0);
    assert_eq!(
        syscall(FSCONFIG, &[copy, FSCONFIG_SET_FLAG, m.str("sync"), 0, 0]),
        0
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    assert!(mount_option(m, b, &env.src, b"sync"));
    assert_eq!(syscall(FSMOUNT, &[copy, 0, 0]), -EBUSY);
    // The duplicate also sees the post-reconfigure lazy-clean phase.
    assert_eq!(
        syscall(FSCONFIG, &[copy, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    assert!(!mount_option(m, b, &env.src, b"sync"));
    syscall(CLOSE, &[copy]);
    syscall(CLOSE, &[fs]);
    teardown(&mut env);
}

/// `MultipleRoundsKeepCumulativeMaskAndUnselectedFlags`.
fn multiple_rounds_keep_cumulative_mask_and_unselected_flags(m: &mut User, b: Bufs) {
    let mut env = setup(m, b, b"EEEEEE");
    // A legacy mount sets an SB flag that the new API cannot select for
    // reconfiguration.
    assert_eq!(syscall(UMOUNT2, &[env.src.ptr(), 0]), 0);
    let source = m.str("mount_control");
    let kind = m.str("tmpfs");
    assert_eq!(
        syscall(MOUNT, &[source, env.src.ptr(), kind, MS_DIRSYNC, 0]),
        0
    );
    let fs = ok(syscall(FSPICK, &[AT_FDCWD as usize, env.src.ptr(), 0]));
    assert!(mount_option(m, b, &env.src, b"dirsync"));
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_SET_FLAG, m.str("sync"), 0, 0]),
        0
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    assert!(mount_option(m, b, &env.src, b"sync"));
    assert!(mount_option(m, b, &env.src, b"dirsync"));
    // Linux vfs_clean_context clears sb_flags but retains sb_flags_mask.
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    assert!(!mount_option(m, b, &env.src, b"sync"));
    assert!(mount_option(m, b, &env.src, b"dirsync"));
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_SET_FLAG, m.str("sync"), 0, 0]),
        0
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    assert!(mount_option(m, b, &env.src, b"sync"));
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_SET_FLAG, m.str("async"), 0, 0]),
        0
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    assert!(!mount_option(m, b, &env.src, b"sync"));
    syscall(CLOSE, &[fs]);
    teardown(&mut env);
}

/// `ForbiddenDirsyncMaskFailsWithoutMutationAndPoisonsContext`.
fn forbidden_dirsync_mask_fails_without_mutation_and_poisons_context(m: &mut User, b: Bufs) {
    let mut env = setup(m, b, b"FFFFFF");
    let fs = ok(syscall(FSPICK, &[AT_FDCWD as usize, env.src.ptr(), 0]));
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_SET_FLAG, m.str("sync"), 0, 0]),
        0
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_SET_FLAG, m.str("dirsync"), 0, 0]),
        0
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        -EINVAL
    );
    assert!(!mount_option(m, b, &env.src, b"sync"));
    assert!(!mount_option(m, b, &env.src, b"dirsync"));
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_SET_FLAG, m.str("async"), 0, 0]),
        -EBUSY
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        -EBUSY
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_CREATE, 0, 0, 0]),
        -EBUSY
    );
    let fresh = ok(syscall(FSPICK, &[AT_FDCWD as usize, env.src.ptr(), 0]));
    assert_eq!(
        syscall(FSCONFIG, &[fresh, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    syscall(CLOSE, &[fresh]);
    syscall(CLOSE, &[fs]);
    teardown(&mut env);
}

/// `ParameterParseErrorDoesNotEnterFailedPhase`.
fn parameter_parse_error_does_not_enter_failed_phase(m: &mut User, b: Bufs) {
    let mut env = setup(m, b, b"GGGGGG");
    let fs = ok(syscall(FSPICK, &[AT_FDCWD as usize, env.src.ptr(), 0]));
    assert_eq!(
        syscall(
            FSCONFIG,
            &[
                fs,
                FSCONFIG_SET_STRING,
                m.str("size"),
                m.str("not-a-number"),
                0,
            ]
        ),
        -EINVAL
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_SET_FLAG, m.str("sync"), 0, 0]),
        0
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    assert!(mount_option(m, b, &env.src, b"sync"));
    syscall(CLOSE, &[fs]);
    teardown(&mut env);
}

/// `InvalidCreateSizeIsRejectedAtSetStringAndCanBeRetried`.
fn invalid_create_size_is_rejected_at_set_string_and_can_be_retried(m: &mut User, b: Bufs) {
    let mut env = setup(m, b, b"HHHHHH");
    let defaults = ok(syscall(FSOPEN, &[m.str("tmpfs"), FSPICK_CLOEXEC]));
    assert_eq!(
        syscall(
            FSCONFIG,
            &[
                defaults,
                FSCONFIG_SET_STRING,
                m.str("size"),
                m.str("not-a-number"),
                0,
            ]
        ),
        -EINVAL
    );
    // The rejected option must not be queued until Create, nor turn the
    // context into Failed. Creating without resubmitting it uses defaults.
    assert_eq!(
        syscall(FSCONFIG, &[defaults, FSCONFIG_CMD_CREATE, 0, 0, 0]),
        0
    );
    let default_tree = ok(syscall(FSMOUNT, &[defaults, FSPICK_CLOEXEC, 0]));

    let retry = ok(syscall(FSOPEN, &[m.str("tmpfs"), FSPICK_CLOEXEC]));
    assert_eq!(
        syscall(
            FSCONFIG,
            &[
                retry,
                FSCONFIG_SET_STRING,
                m.str("size"),
                m.str("not-a-number"),
                0,
            ]
        ),
        -EINVAL
    );
    assert_eq!(
        syscall(
            FSCONFIG,
            &[
                retry,
                FSCONFIG_SET_STRING,
                m.str("size"),
                m.str("1048576"),
                0,
            ]
        ),
        0
    );
    assert_eq!(syscall(FSCONFIG, &[retry, FSCONFIG_CMD_CREATE, 0, 0, 0]), 0);
    let retry_tree = ok(syscall(FSMOUNT, &[retry, FSPICK_CLOEXEC, 0]));

    syscall(CLOSE, &[retry_tree]);
    syscall(CLOSE, &[retry]);
    syscall(CLOSE, &[default_tree]);
    syscall(CLOSE, &[defaults]);
    teardown(&mut env);
}

/// `PickRetainsSuperblockWithoutBlockingOrdinaryUmount`.
fn pick_retains_superblock_without_blocking_ordinary_umount(m: &mut User, b: Bufs) {
    let mut env = setup(m, b, b"IIIIII");
    let fs = ok(syscall(FSPICK, &[AT_FDCWD as usize, env.src.ptr(), 0]));
    assert_eq!(syscall(UMOUNT2, &[env.src.ptr(), 0]), 0);
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_SET_FLAG, m.str("sync"), 0, 0]),
        0
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    syscall(CLOSE, &[fs]);
    teardown(&mut env);
}

/// `SuperblockFlagsAreSharedButMountEntryFlagsStayIsolated`.
fn superblock_flags_are_shared_but_mount_entry_flags_stay_isolated(m: &mut User, b: Bufs) {
    let mut env = setup(m, b, b"JJJJJJ");
    bind_alias(&mut env, MS_RDONLY | MS_NOSUID | MS_NOEXEC | MS_NODEV);
    let fs = ok(syscall(FSPICK, &[AT_FDCWD as usize, env.src.ptr(), 0]));
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_SET_FLAG, m.str("sync"), 0, 0]),
        0
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    assert!(mount_option(m, b, &env.src, b"sync"));
    assert!(mount_option(m, b, &env.alias, b"sync"));
    assert!(mount_option(m, b, &env.src, b"rw"));
    assert!(mount_option(m, b, &env.alias, b"ro"));
    assert!(mount_option(m, b, &env.alias, b"nosuid"));
    assert!(mount_option(m, b, &env.alias, b"noexec"));
    assert!(mount_option(m, b, &env.alias, b"nodev"));
    assert!(!mount_option(m, b, &env.src, b"nosuid"));
    assert!(!mount_option(m, b, &env.src, b"noexec"));
    assert!(!mount_option(m, b, &env.src, b"nodev"));
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_SET_FLAG, m.str("ro"), 0, 0]),
        0
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    assert!(mount_option(m, b, &env.src, b"ro"));
    assert!(mount_option(m, b, &env.alias, b"ro"));
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_SET_FLAG, m.str("rw"), 0, 0]),
        0
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    assert!(mount_option(m, b, &env.src, b"rw"));
    assert!(mount_option(m, b, &env.alias, b"ro"));
    assert!(mount_option(m, b, &env.alias, b"nosuid"));
    assert!(mount_option(m, b, &env.alias, b"noexec"));
    syscall(CLOSE, &[fs]);
    teardown(&mut env);
}

/// `FsmountTransitionsOriginalFsfdToReconfiguration`.
fn fsmount_transitions_original_fsfd_to_reconfiguration(m: &mut User, b: Bufs) {
    let mut env = setup(m, b, b"KKKKKK");
    let empty = m.str("");
    let fs = ok(syscall(FSOPEN, &[m.str("tmpfs"), FSPICK_CLOEXEC]));
    assert_eq!(syscall(FSCONFIG, &[fs, FSCONFIG_CMD_CREATE, 0, 0, 0]), 0);
    // Before consuming the mount, fsconfig cannot reconfigure this context.
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        -EBUSY
    );
    let tree = ok(syscall(FSMOUNT, &[fs, FSPICK_CLOEXEC, 0]));
    assert_eq!(
        syscall(
            MOVE_MOUNT,
            &[
                tree,
                empty,
                AT_FDCWD as usize,
                env.alias.ptr(),
                MOVE_MOUNT_F_EMPTY_PATH,
            ]
        ),
        0
    );
    env.mounts[env.mount_len] = Some(env.alias);
    env.mount_len += 1;
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_SET_FLAG, m.str("sync"), 0, 0]),
        0
    );
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    assert!(mount_option(m, b, &env.alias, b"sync"));
    assert_eq!(syscall(FSMOUNT, &[fs, 0, 0]), -EBUSY);
    assert_eq!(
        syscall(FSCONFIG, &[fs, FSCONFIG_CMD_RECONFIGURE, 0, 0, 0]),
        0
    );
    assert!(!mount_option(m, b, &env.alias, b"sync"));
    syscall(CLOSE, &[tree]);
    syscall(CLOSE, &[fs]);
    teardown(&mut env);
}

pub fn main() {
    let mut m = User::new(0x10000);
    let b = Bufs {
        stat: m.room::<u8>(STAT_SIZE),
        read: m.room::<u8>(BUFSIZ),
    };
    umount_does_not_trim_missing_targets(&mut m, b);
    umount_distinguishes_adjacent_targets_with_whitespace(&mut m, b);
    pick_flags_root_symlink_and_empty_path(&mut m, b);
    dup_shares_context_and_pick_cannot_fsmount(&mut m, b);
    multiple_rounds_keep_cumulative_mask_and_unselected_flags(&mut m, b);
    forbidden_dirsync_mask_fails_without_mutation_and_poisons_context(&mut m, b);
    parameter_parse_error_does_not_enter_failed_phase(&mut m, b);
    invalid_create_size_is_rejected_at_set_string_and_can_be_retried(&mut m, b);
    pick_retains_superblock_without_blocking_ordinary_umount(&mut m, b);
    superblock_flags_are_shared_but_mount_entry_flags_stay_isolated(&mut m, b);
    fsmount_transitions_original_fsfd_to_reconfiguration(&mut m, b);
    exit_group(0)
}
