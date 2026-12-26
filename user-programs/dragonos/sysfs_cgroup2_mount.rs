//! DragonOS, `sysfs_cgroup2_mount.cc`: `sysfs` and `cgroup2` mounted in a
//! private mount namespace. A remount of `sysfs` keeps the `cgroup` mount
//! point; `cgroup2` on it is listed in `/proc/self/mounts`; writes with
//! `O_APPEND` go to the end of a pseudo file; the files of the controllers
//! appear and disappear with `cgroup.subtree_control` and reject bad values;
//! and `sysfs` rejects a `mkdir` of a user. Every test runs in a child of its
//! own.
//! From `sysfs_cgroup2_mount.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const GETPID: usize = 39;
const WAIT4: usize = 61;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const MOUNT: usize = 165;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;
const UNSHARE: usize = 272;
const PIPE2: usize = 293;

// The flags of the calls (`fcntl.h`, `sys/mount.h`, `sched.h`).
const AT_FDCWD: usize = -100isize as usize;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_TRUNC: usize = 0x200;
const O_APPEND: usize = 0x400;

const MS_NOSUID: usize = 2;
const MS_NODEV: usize = 4;
const MS_NOEXEC: usize = 8;
const MS_REC: usize = 0x4000;
const MS_PRIVATE: usize = 0x40000;
const MS_RELATIME: usize = 1 << 21;

const CLONE_NEWNS: usize = 0x20000;

// The errors that the test expects.
const ENOENT: isize = 2;
const EEXIST: isize = 17;
const ERANGE: isize = 34;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at 24.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;
const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFREG: u32 = 0o100000;

/// The block that the test reads a file with.
const BLOCK: usize = 512;
/// The block that `std::ifstream` reads with.
const STREAM_BLOCK: usize = 8191;
/// The largest file that the test reads.
const FILE_CAP: usize = 8192;
/// A path of the test.
const PATH_CAP: usize = 96;

const CGROUP: &str = "/sys/fs/cgroup";
const SUBTREE_CONTROL: &str = "/sys/fs/cgroup/cgroup.subtree_control";
const PROCS: &str = "/sys/fs/cgroup/cgroup.procs";
const CONTROLLERS: &str = "/sys/fs/cgroup/cgroup.controllers";

/// The address of the path `base` followed by `suffix`, as a C string.
fn path(m: &mut User, base: &str, suffix: &str) -> usize {
    let at = m.room::<u8>(PATH_CAP);
    let len = put_text(at, format_args!("{base}{suffix}"));
    at.at(len).store(0);
    at.0
}

/// `stat`: the result, and the `st_mode` that the kernel filled in.
fn stat(m: &mut User, path: usize) -> (isize, u32) {
    let st = m.room::<u8>(STAT_SIZE);
    let result = syscall(NEWFSTATAT, &[AT_FDCWD, path, st.0, 0]);
    (result, st.field::<u32>(ST_MODE).load())
}

fn expect_dir(m: &mut User, name: &str) {
    let name = m.str(name);
    let (result, mode) = stat(m, name);
    assert_eq!(result, 0);
    assert_eq!(mode & S_IFMT, S_IFDIR);
}

fn expect_file(m: &mut User, name: usize) {
    let (result, mode) = stat(m, name);
    assert_eq!(result, 0);
    assert_eq!(mode & S_IFMT, S_IFREG);
}

fn expect_missing(m: &mut User, name: &str) {
    let name = m.str(name);
    let (result, _) = stat(m, name);
    assert_eq!(result, -ENOENT);
}

fn path_exists(m: &mut User, name: usize) -> bool {
    stat(m, name).0 == 0
}

fn make_private_mount_namespace(m: &mut User) {
    assert_eq!(syscall(UNSHARE, &[CLONE_NEWNS]), 0);
    let slash = m.str("/");
    assert_eq!(syscall(MOUNT, &[0, slash, 0, MS_REC | MS_PRIVATE, 0]), 0);
}

fn mount_sysfs_on_sys(m: &mut User) {
    let sysfs = m.str("sysfs");
    let sys = m.str("/sys");
    let flags = MS_NOSUID | MS_NODEV | MS_NOEXEC;
    assert_eq!(syscall(MOUNT, &[sysfs, sys, sysfs, flags, 0]), 0);
}

fn mount_cgroup2(m: &mut User) {
    let cgroup2 = m.str("cgroup2");
    let target = m.str(CGROUP);
    let options = m.str("nsdelegate");
    let flags = MS_NOSUID | MS_NODEV | MS_NOEXEC | MS_RELATIME;
    assert_eq!(
        syscall(MOUNT, &[cgroup2, target, cgroup2, flags, options]),
        0
    );
}

/// `ensure_dir_recursive`: every directory on the way to the absolute path
/// `name`, and `name` itself, made if it is missing.
fn ensure_dir_recursive(m: &mut User, name: &str) {
    let ends = name
        .bytes()
        .enumerate()
        .skip(1)
        .filter(|&(_, byte)| byte == b'/')
        .map(|(i, _)| i)
        .chain([name.len()]);
    for end in ends {
        let current = m.str(&name[..end]);
        let (result, mode) = stat(m, current);
        if result == 0 {
            assert_eq!(mode & S_IFMT, S_IFDIR);
        } else {
            assert_eq!(result, -ENOENT);
            let made = syscall(MKDIR, &[current, 0o755]);
            assert!(made == 0 || made == -EEXIST);
        }
    }
}

/// What `read_text_file` read.
struct Content {
    data: [u8; FILE_CAP],
    len: usize,
}

impl Content {
    fn contains(&self, needle: &str) -> bool {
        self.data[..self.len]
            .windows(needle.len())
            .any(|window| window == needle.as_bytes())
    }
}

/// `read_text_file`: the whole file, a block at a time.
fn read_text_file(m: &mut User, name: usize) -> Content {
    let fd = syscall(OPENAT, &[AT_FDCWD, name, O_RDONLY]);
    assert!(fd >= 0, "open: {}", -fd);
    let fd = fd as usize;
    let buf = m.room::<u8>(BLOCK);
    let mut content = Content {
        data: [0; FILE_CAP],
        len: 0,
    };
    let n = loop {
        let n = syscall(READ, &[fd, buf.0, BLOCK]);
        if n <= 0 {
            break n;
        }
        let end = content.len + n as usize;
        buf.get(&mut content.data[content.len..end]);
        content.len = end;
    };
    syscall(CLOSE, &[fd]);
    assert!(n >= 0, "read: {}", -n);
    content
}

/// `write_text_file`: 0, or the error of the call that failed.
fn write_text_file(m: &mut User, name: usize, content: &str) -> isize {
    let fd = syscall(OPENAT, &[AT_FDCWD, name, O_WRONLY | O_TRUNC]);
    if fd < 0 {
        return fd;
    }
    let fd = fd as usize;
    let data = m.bytes(content.as_bytes());
    let mut done = 0;
    while done < content.len() {
        let n = syscall(WRITE, &[fd, data.at(done).0, content.len() - done]);
        if n < 0 {
            syscall(CLOSE, &[fd]);
            return n;
        }
        done += n as usize;
    }
    syscall(CLOSE, &[fd])
}

fn expect_text_has(m: &mut User, name: usize, needle: &str) {
    assert!(read_text_file(m, name).contains(needle), "no {needle:?}");
}

fn expect_text_not_has(m: &mut User, name: usize, needle: &str) {
    assert!(!read_text_file(m, name).contains(needle), "has {needle:?}");
}

fn expect_write_errno(m: &mut User, name: usize, content: &str, errno: isize) {
    assert_eq!(write_text_file(m, name, content), -errno);
}

/// Whether `/proc/self/mounts` has a line with this mount point and type. It
/// is read as `std::getline` on a `std::ifstream` reads it: in large blocks,
/// and only until that line is complete.
fn mounts_has_exact_entry(m: &mut User, mountpoint: &str, fstype: &str) -> bool {
    let name = m.str("/proc/self/mounts");
    let fd = syscall(OPENAT, &[AT_FDCWD, name, O_RDONLY]);
    if fd < 0 {
        return false;
    }
    let fd = fd as usize;
    let buf = m.room::<u8>(STREAM_BLOCK);
    let mut data = [0u8; FILE_CAP];
    let mut len = 0;
    let found = loop {
        let n = syscall(READ, &[fd, buf.0, STREAM_BLOCK]);
        let end = len + n.max(0) as usize;
        assert!(end <= data.len(), "/proc/self/mounts does not fit");
        buf.get(&mut data[len..end]);
        len = end;
        // At the end of the file the last line needs no newline.
        let found = data[..len]
            .split_inclusive(|&c| c == b'\n')
            .filter(|line| n <= 0 || line.ends_with(b"\n"))
            .any(|line| {
                let mut fields = line
                    .split(u8::is_ascii_whitespace)
                    .filter(|field| !field.is_empty());
                let _source = fields.next();
                fields.next() == Some(mountpoint.as_bytes())
                    && fields.next() == Some(fstype.as_bytes())
            });
        if found || n <= 0 {
            break found;
        }
    };
    syscall(CLOSE, &[fd]);
    found
}

fn expect_root_p1_visibility(m: &mut User) {
    for name in [
        "/sys/fs/cgroup/cgroup.procs",
        "/sys/fs/cgroup/cgroup.controllers",
        "/sys/fs/cgroup/cgroup.subtree_control",
        "/sys/fs/cgroup/cpu.stat",
        "/sys/fs/cgroup/memory.stat",
    ] {
        let name = m.str(name);
        expect_file(m, name);
    }
    for name in [
        "/sys/fs/cgroup/cgroup.events",
        "/sys/fs/cgroup/cgroup.type",
        "/sys/fs/cgroup/cgroup.freeze",
        "/sys/fs/cgroup/cpu.weight",
        "/sys/fs/cgroup/cpu.max",
        "/sys/fs/cgroup/memory.current",
        "/sys/fs/cgroup/memory.max",
        "/sys/fs/cgroup/pids.current",
        "/sys/fs/cgroup/pids.max",
    ] {
        expect_missing(m, name);
    }
}

/// Runs `test` in a child, which tells the parent through a pipe why it failed
/// (here an assertion of the child ends it instead), and waits for it.
fn run_in_child<F: FnOnce(&mut User) + Copy + 'static>(m: &mut User, tid: UPtr<u32>, test: F) {
    let pipe = m.room::<i32>(2);
    assert_eq!(syscall(PIPE2, &[pipe.0, 0]), 0);
    let read_end = pipe.load() as usize;
    let write_end = pipe.at(1).load() as usize;

    let mut own = *m;
    let pid = fork_tid(tid, move || {
        syscall(CLOSE, &[read_end]);
        test(&mut own);
        syscall(CLOSE, &[write_end]);
        0
    });
    assert!(pid >= 0);

    syscall(CLOSE, &[write_end]);
    let buf = m.room::<u8>(256);
    while syscall(READ, &[read_end, buf.0, 256]) > 0 {}
    syscall(CLOSE, &[read_end]);

    let status = m.value(0i32);
    // No signal has a handler, so the wait cannot be interrupted.
    assert_eq!(syscall(WAIT4, &[pid as usize, status.0, 0, 0]), pid);
    let status = status.load();
    assert_eq!(status & 0x7f, 0, "the child terminated abnormally");
    assert_eq!(status >> 8 & 0xff, 0, "the child failed");
}

/// `SysfsRemountPreservesKernelMountPoint`.
fn sysfs_remount_preserves_kernel_mount_point(m: &mut User) {
    expect_dir(m, "/sys");
    expect_dir(m, "/sys/fs");
    expect_dir(m, CGROUP);

    make_private_mount_namespace(m);
    mount_sysfs_on_sys(m);

    expect_dir(m, "/sys/fs");
    expect_dir(m, CGROUP);
}

/// `CubeAgentUnifiedCgroupSequenceSucceeds`.
fn cube_agent_unified_cgroup_sequence_succeeds(m: &mut User) {
    make_private_mount_namespace(m);
    mount_sysfs_on_sys(m);
    ensure_dir_recursive(m, CGROUP);
    mount_cgroup2(m);

    let procs = m.str(PROCS);
    read_text_file(m, procs);
    let controllers = m.str(CONTROLLERS);
    read_text_file(m, controllers);
    assert!(mounts_has_exact_entry(m, CGROUP, "cgroup2"));
}

/// `AppendWritesKeepUsingPseudoFileEof`.
fn append_writes_keep_using_pseudo_file_eof(m: &mut User) {
    make_private_mount_namespace(m);
    mount_sysfs_on_sys(m);
    ensure_dir_recursive(m, CGROUP);
    mount_cgroup2(m);

    let procs = m.str(PROCS);
    let fd = syscall(OPENAT, &[AT_FDCWD, procs, O_WRONLY | O_APPEND]);
    assert!(fd >= 0, "open cgroup.procs O_APPEND: {}", -fd);
    let fd = fd as usize;
    let current_task = m.bytes(b"0\n");
    for _ in 0..2 {
        assert_eq!(syscall(WRITE, &[fd, current_task.0, 2]), 2);
    }
    syscall(CLOSE, &[fd]);
}

/// `Cgroup2P1ControllerFilesFollowSubtreeControl`.
fn cgroup2_p1_controller_files_follow_subtree_control(m: &mut User) {
    make_private_mount_namespace(m);
    mount_sysfs_on_sys(m);
    ensure_dir_recursive(m, CGROUP);
    mount_cgroup2(m);

    let controllers = m.str(CONTROLLERS);
    expect_text_has(m, controllers, "cpu");
    expect_text_has(m, controllers, "memory");
    expect_text_has(m, controllers, "pids");
    expect_text_not_has(m, controllers, "cpuacct");
    expect_text_not_has(m, controllers, "freezer");
    expect_text_not_has(m, controllers, "net_cls");
    expect_text_not_has(m, controllers, "net_prio");
    expect_text_not_has(m, controllers, "oom");
    expect_root_p1_visibility(m);

    let root_subtree = m.str(SUBTREE_CONTROL);
    assert_eq!(write_text_file(m, root_subtree, "+cpu +memory +pids"), 0);
    expect_root_p1_visibility(m);

    let pid = syscall(GETPID, &[]);
    let at = m.room::<u8>(PATH_CAP);
    let len = put_text(at, format_args!("{CGROUP}/dunit_cgv2_p1_{pid}"));
    let mut bytes = [0u8; PATH_CAP];
    at.get(&mut bytes[..len]);
    let parent = core::str::from_utf8(&bytes[..len]).unwrap();
    let parent_dir = m.str(parent);
    let child_dir = path(m, parent, "/child");
    let mut child_bytes = [0u8; PATH_CAP];
    UPtr::<u8>::new(child_dir).get(&mut child_bytes[..len + 6]);
    let child = core::str::from_utf8(&child_bytes[..len + 6]).unwrap();

    assert_eq!(syscall(MKDIR, &[parent_dir, 0o755]), 0);
    assert_eq!(syscall(MKDIR, &[child_dir, 0o755]), 0);

    let child_cpu_max = path(m, child, "/cpu.max");
    assert!(
        !path_exists(m, child_cpu_max),
        "child cpu.max before parent enable"
    );
    let child_cpu_stat = path(m, child, "/cpu.stat");
    expect_file(m, child_cpu_stat);

    let parent_subtree = path(m, parent, "/cgroup.subtree_control");
    assert_eq!(write_text_file(m, parent_subtree, "+cpu +memory +pids"), 0);

    for file in [
        "/cpu.stat",
        "/cpu.weight",
        "/cpu.max",
        "/memory.current",
        "/memory.peak",
        "/memory.min",
        "/memory.low",
        "/memory.high",
        "/memory.max",
        "/memory.events",
        "/memory.stat",
        "/memory.swap.current",
        "/memory.swap.peak",
        "/memory.swap.high",
        "/memory.swap.max",
        "/memory.swap.events",
        "/pids.current",
        "/pids.max",
        "/pids.events",
        "/cgroup.freeze",
    ] {
        let name = path(m, child, file);
        expect_file(m, name);
    }

    let cpu_weight = path(m, child, "/cpu.weight");
    assert_eq!(write_text_file(m, cpu_weight, "200"), 0);
    expect_text_has(m, cpu_weight, "200\n");
    expect_write_errno(m, cpu_weight, "0", ERANGE);

    assert_eq!(write_text_file(m, child_cpu_max, "50000 100000"), 0);
    expect_text_has(m, child_cpu_max, "50000 100000\n");
    assert_eq!(write_text_file(m, child_cpu_max, "max 100000"), 0);
    expect_text_has(m, child_cpu_max, "max 100000\n");

    let memory_max = path(m, child, "/memory.max");
    let memory_high = path(m, child, "/memory.high");
    let memory_low = path(m, child, "/memory.low");
    let memory_min = path(m, child, "/memory.min");
    let swap_max = path(m, child, "/memory.swap.max");
    assert_eq!(write_text_file(m, memory_max, "max"), 0);
    assert_eq!(write_text_file(m, memory_high, "4096"), 0);
    assert_eq!(write_text_file(m, memory_low, "4096"), 0);
    assert_eq!(write_text_file(m, memory_min, "0"), 0);
    assert_eq!(write_text_file(m, swap_max, "max"), 0);
    expect_text_has(m, memory_high, "4096\n");
    expect_text_has(m, memory_low, "4096\n");

    let freeze = path(m, child, "/cgroup.freeze");
    assert_eq!(write_text_file(m, freeze, "1"), 0);
    expect_text_has(m, freeze, "1\n");
    let events = path(m, child, "/cgroup.events");
    // An empty group completes freezing immediately, like Linux cgroup v2.
    expect_text_has(m, events, "frozen 1\n");
    assert_eq!(write_text_file(m, freeze, "0"), 0);
    expect_text_has(m, events, "frozen 0\n");
    expect_write_errno(m, freeze, "2", ERANGE);

    let memory_events = path(m, child, "/memory.events");
    expect_text_has(m, memory_events, "oom_group_kill 0\n");
    let swap_events = path(m, child, "/memory.swap.events");
    expect_text_has(m, swap_events, "fail 0\n");
    let cpu_stat = path(m, child, "/cpu.stat");
    expect_text_has(m, cpu_stat, "usage_usec 0\n");

    assert_eq!(write_text_file(m, parent_subtree, "-cpu"), 0);
    assert!(
        !path_exists(m, child_cpu_max),
        "child cpu.max after parent disable"
    );
    expect_file(m, child_cpu_stat);

    syscall(RMDIR, &[child_dir]);
    syscall(RMDIR, &[parent_dir]);
}

/// `SysfsRejectsArbitraryUserMkdir`.
fn sysfs_rejects_arbitrary_user_mkdir(m: &mut User) {
    make_private_mount_namespace(m);
    mount_sysfs_on_sys(m);

    let name = m.str("/sys/dragonos_user_created_should_fail");
    assert!(
        syscall(MKDIR, &[name, 0o755]) < 0,
        "mkdir unexpectedly succeeded in sysfs"
    );
}

pub fn main() {
    let mut m = User::new(0x20000);
    let tid = m.room::<u32>(1);
    run_in_child(&mut m, tid, sysfs_remount_preserves_kernel_mount_point);
    run_in_child(&mut m, tid, cube_agent_unified_cgroup_sequence_succeeds);
    run_in_child(&mut m, tid, append_writes_keep_using_pseudo_file_eof);
    run_in_child(
        &mut m,
        tid,
        cgroup2_p1_controller_files_follow_subtree_control,
    );
    run_in_child(&mut m, tid, sysfs_rejects_arbitrary_user_mkdir);
    exit_group(0)
}
