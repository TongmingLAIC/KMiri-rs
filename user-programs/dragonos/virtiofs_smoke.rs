//! What `virtiofs_smoke.cc` tests: the virtiofs share `hostshare` mounts; its
//! directory lists and its files read, write, sync, map and execute, from the
//! mount, from a copy, and after a remount through an overlay whose lower
//! directory it is. Where there is no such share the test is skipped.
//! From `virtiofs_smoke.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const LSEEK: usize = 8;
const MMAP: usize = 9;
const MUNMAP: usize = 11;
const IOCTL: usize = 16;
const PREAD64: usize = 17;
const GETPID: usize = 39;
const EXECVE: usize = 59;
const WAIT4: usize = 61;
const KILL: usize = 62;
const FSYNC: usize = 74;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const CHMOD: usize = 90;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const LISTXATTR: usize = 194;
const GETDENTS64: usize = 217;
const CLOCK_NANOSLEEP: usize = 230;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;

// Errors.
const ENOENT: isize = 2;
const ENODEV: isize = 19;
const EINVAL: isize = 22;
const ENOTTY: isize = 25;
const ENOSYS: isize = 38;
const ENOTEMPTY: isize = 39;
const ENODATA: isize = 61;
const EOPNOTSUPP: isize = 95;

// The flags and commands of the calls.
const AT_FDCWD: isize = -100;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_TRUNC: usize = 0x200;
const O_NONBLOCK: usize = 0x800;
const O_DIRECTORY: usize = 0x1_0000;
const O_CLOEXEC: usize = 0x8_0000;
const SEEK_SET: usize = 0;
const PROT_READ: usize = 1;
const PROT_EXEC: usize = 4;
const MAP_PRIVATE: usize = 2;
const WNOHANG: usize = 1;
const SIGKILL: usize = 9;
const CLOCK_REALTIME: usize = 0;
const FS_IOC_GETFLAGS: usize = 0x8008_6601;

// `struct stat`.
const STAT_SIZE: usize = 144;
const STAT_MODE: usize = 24;
const STAT_LENGTH: usize = 48;
const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFREG: u32 = 0o100000;

// `struct linux_dirent64`.
const DIRENT_RECLEN: usize = 16;
const DIRENT_NAME: usize = 19;
/// The size of the buffer of the C library's `readdir`.
const DIR_BUFFER: usize = 32768;

const BUSYBOX: &str = "/bin/busybox";
/// What `write_fsync_read_ioctl` writes, with its terminator.
const PAYLOAD: &[u8] = b"virtiofs-device-output-prefix\0";

/// The C string `<root><dir><name>`, where `root` is the directory of the test
/// in `/tmp`, which has the pid in its name.
fn in_root(m: &mut User, pid: isize, dir: &str, name: &str) -> usize {
    let path = m.room::<u8>(256);
    let len = put_text(path, format_args!("/tmp/virtiofs_smoke_{pid}{dir}{name}"));
    path.at(len).store(0);
    path.0
}

fn open(path: usize, flags: usize, mode: usize) -> isize {
    syscall(OPENAT, &[AT_FDCWD as usize, path, flags, mode])
}

/// `stat` or, with `AT_SYMLINK_NOFOLLOW`, `lstat`: the result, and `st_mode`.
fn stat(m: &mut User, path: usize, flags: usize) -> (isize, u32) {
    let st = m.room::<u8>(STAT_SIZE);
    st.put(&[0; STAT_SIZE]);
    let result = syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, st.0, flags]);
    (result, st.field::<u32>(STAT_MODE).load())
}

/// `ensure_dir`.
fn ensure_dir(m: &mut User, path: usize) -> isize {
    let (result, mode) = stat(m, path, 0);
    if result == 0 {
        return if mode & S_IFMT == S_IFDIR { 0 } else { -1 };
    }
    syscall(MKDIR, &[path, 0o755])
}

/// `best_effort_umount`.
fn best_effort_umount(path: usize) {
    let result = syscall(UMOUNT2, &[path, 0]);
    assert!(
        result == 0 || result == -EINVAL || result == -ENOENT,
        "umount: {result}"
    );
}

/// `best_effort_rmdir`.
fn best_effort_rmdir(path: usize) {
    let result = syscall(RMDIR, &[path]);
    assert!(
        result == 0 || result == -ENOENT || result == -ENOTEMPTY,
        "rmdir: {result}"
    );
}

/// `cleanup_tree`.
fn cleanup_tree(mut m: User, pid: isize) {
    let m = &mut m;
    syscall(UNLINK, &[in_root(m, pid, "", "/local_busybox")]);
    let path = in_root(m, pid, "", "/merged");
    best_effort_umount(path);
    best_effort_rmdir(path);
    let path = in_root(m, pid, "", "/mnt");
    best_effort_umount(path);
    best_effort_rmdir(path);
    best_effort_rmdir(in_root(m, pid, "", "/upper"));
    best_effort_rmdir(in_root(m, pid, "", "/work"));
    best_effort_rmdir(in_root(m, pid, "", ""));
}

/// `assert_file_contains_prefix`.
fn assert_file_contains_prefix(mut m: User, path: usize, expected: &[u8]) {
    let fd = open(path, O_RDONLY, 0);
    assert!(fd >= 0, "open: {fd}");
    let buffer = m.room::<u8>(128);
    buffer.put(&[0; 128]);
    let n = syscall(READ, &[fd as usize, buffer.0, 127]);
    syscall(CLOSE, &[fd as usize]);
    assert!(n > 0, "read: {n}");
    assert!(buffer.holds(expected));
}

/// `assert_copy_file`.
fn assert_copy_file(mut m: User, source: usize, destination: usize) {
    let input = open(source, O_RDONLY, 0);
    assert!(input >= 0, "open: {input}");
    let input = input as usize;
    let output = open(destination, O_CREAT | O_TRUNC | O_WRONLY, 0o755);
    assert!(output >= 0, "open: {output}");
    let output = output as usize;

    let buffer = m.room::<u8>(8192);
    loop {
        let n = syscall(READ, &[input, buffer.0, 8192]);
        assert!(n >= 0, "read: {n}");
        if n == 0 {
            break;
        }
        let n = n as usize;
        let mut at = 0;
        while at < n {
            let written = syscall(WRITE, &[output, buffer.0 + at, n - at]);
            assert!(written > 0, "write: {written}");
            at += written as usize;
        }
    }
    assert_eq!(syscall(CLOSE, &[output]), 0);
    assert_eq!(syscall(CLOSE, &[input]), 0);
    assert_eq!(syscall(CHMOD, &[destination, 0o755]), 0);
}

/// Waits for the child and asserts that it exited with 0.
fn expect_child_success(m: &mut User, child: isize) {
    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
    expect_exit_status(status.load());
}

/// `WIFEXITED(status)` and `WEXITSTATUS(status) == 0`.
#[track_caller]
fn expect_exit_status(status: i32) {
    assert!(
        status & 0x7f == 0,
        "the child was signaled, status {status}"
    );
    assert_eq!(status >> 8 & 0xff, 0, "status {status}");
}

/// The child of `assert_mmap_matches_pread`.
fn compare_mmap_with_pread(mut m: User, path: usize) -> usize {
    let fd = open(path, O_RDONLY, 0);
    assert!(fd >= 0, "open: {fd}");
    let fd = fd as usize;
    let st = m.room::<u8>(STAT_SIZE);
    st.put(&[0; STAT_SIZE]);
    assert_eq!(syscall(FSTAT, &[fd, st.0]), 0);
    let size = st.field::<i64>(STAT_LENGTH).load();
    assert!(size > 0);
    let size = size as usize;
    let map = ok(syscall(
        MMAP,
        &[0, size, PROT_READ | PROT_EXEC, MAP_PRIVATE, fd, 0],
    ));
    let mapped = UPtr::<u8>::new(map);

    let buffer = m.room::<u8>(4096);
    for offset in (0..size).step_by(4096) {
        let want = (size - offset).min(4096);
        let n = syscall(PREAD64, &[fd, buffer.0, want, offset]);
        assert_eq!(n, want as isize, "pread at {offset}");
        for i in 0..want {
            assert_eq!(
                mapped.at(offset + i).load(),
                buffer.at(i).load(),
                "mmap and pread differ at {offset} + {i}"
            );
        }
    }
    syscall(MUNMAP, &[map, size]);
    syscall(CLOSE, &[fd]);
    0
}

/// `assert_mmap_matches_pread`.
fn assert_mmap_matches_pread(mut m: User, path: usize) {
    let tid = m.room(1);
    let child = fork_tid(tid, move || compare_mmap_with_pread(m, path));
    assert!(child >= 0, "fork: {child}");
    expect_child_success(&mut m, child);
}

/// Whether the C string at `entry` is `name`.
fn is_name(entry: UPtr<u8>, name: &[u8]) -> bool {
    entry.holds(name) && entry.at(name.len()).load() == 0
}

/// `assert_dir_has_entry`, with `opendir`, `readdir` and `closedir` as the C
/// library makes them.
fn assert_dir_has_entry(mut m: User, path: usize, name: &[u8]) {
    let fd = open(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC | O_DIRECTORY, 0);
    assert!(fd >= 0, "opendir: {fd}");
    let fd = fd as usize;
    let st = m.room::<u8>(STAT_SIZE);
    assert_eq!(syscall(FSTAT, &[fd, st.0]), 0);

    let buffer = m.room::<u8>(DIR_BUFFER);
    let mut found = false;
    while !found {
        let length = syscall(GETDENTS64, &[fd, buffer.0, DIR_BUFFER]);
        if length <= 0 {
            break;
        }
        let mut at = 0;
        while at < length as usize && !found {
            found = is_name(buffer.at(at + DIRENT_NAME), name);
            at += buffer.field::<u16>(at + DIRENT_RECLEN).load() as usize;
        }
    }
    syscall(CLOSE, &[fd]);
    assert!(found, "the entry is missing");
}

/// `assert_listxattr_reaches_filesystem`.
fn assert_listxattr_reaches_filesystem(path: usize) {
    let n = syscall(LISTXATTR, &[path, 0, 0]);
    if n >= 0 {
        return;
    }
    assert_ne!(n, -ENOSYS, "listxattr is not registered");
    // `ENOTSUP` is `EOPNOTSUPP`.
    assert!(n == -EOPNOTSUPP || n == -ENODATA, "listxattr: {n}");
}

/// `assert_exec_busybox`.
fn assert_exec_busybox(mut m: User, busybox: usize, applet: &str, iteration: usize) {
    let tid = m.room(1);
    // `argv` and the environment that the child inherits.
    let (name, applet_name, all) = (m.str("busybox"), m.str(applet), m.str("-a"));
    let argv = m.value([name, applet_name, all, 0]);
    let (path_variable, home) = (m.str("PATH=/bin:/usr/bin"), m.str("HOME=/root"));
    let envp = m.value([path_variable, home, 0]);
    let child = fork_tid(tid, move || {
        syscall(EXECVE, &[busybox, argv.0, envp.0]);
        127
    });
    assert!(child >= 0, "fork: {child}");

    let status = m.value(0i32);
    // `usleep(100000)`: seconds and nanoseconds.
    let time = m.value([0i64, 100_000_000]);
    for _ in 0..100 {
        let result = syscall(WAIT4, &[child as usize, status.0, WNOHANG, 0]);
        if result == child {
            expect_exit_status(status.load());
            return;
        }
        assert_eq!(result, 0, "waitpid, iteration {iteration}");
        syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, time.0, 0]);
    }

    syscall(KILL, &[child as usize, SIGKILL]);
    syscall(WAIT4, &[child as usize, status.0, 0, 0]);
    panic!("exec of {applet} timed out, iteration {iteration}");
}

/// `assert_repeated_busybox_exec`.
fn assert_repeated_busybox_exec(m: User, busybox: usize, applet: &str, count: usize) {
    for i in 0..count {
        assert_exec_busybox(m, busybox, applet, i);
    }
}

/// `assert_directory_probe_loop` of the directory `dir` of the test.
fn assert_directory_probe_loop(m: User, pid: isize, dir: &str, count: usize, probe_xattr: bool) {
    let mut own = m;
    let path = in_root(&mut own, pid, dir, "");
    for _ in 0..count {
        let mut round = own;
        assert_dir_has_entry(round, path, b"busybox");
        if probe_xattr {
            assert_listxattr_reaches_filesystem(path);
        }

        let child = in_root(&mut round, pid, dir, "/hello.txt");
        let (result, mode) = stat(&mut round, child, AT_SYMLINK_NOFOLLOW);
        assert_eq!(result, 0, "lstat: {result}");
        assert!(mode & S_IFMT == S_IFREG, "not a regular file: {mode:#o}");
    }
}

/// `assert_virtiofs_write_fsync_read_ioctl`.
fn assert_virtiofs_write_fsync_read_ioctl(mut m: User, pid: isize, mountpoint: &str) {
    let path = in_root(&mut m, pid, mountpoint, "/.dragonos_output_buffer_test");
    let fd = open(path, O_CREAT | O_TRUNC | O_RDWR, 0o644);
    assert!(fd >= 0, "open: {fd}");
    let fd = fd as usize;

    let size = PAYLOAD.len();
    let payload = m.bytes(PAYLOAD);
    assert_eq!(syscall(WRITE, &[fd, payload.0, size]), size as isize);
    assert_eq!(syscall(FSYNC, &[fd]), 0);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_SET]), 0);

    let readback = m.room::<u8>(size);
    readback.put(&[0; PAYLOAD.len()]);
    assert_eq!(syscall(READ, &[fd, readback.0, size]), size as isize);
    assert!(readback.holds(PAYLOAD));

    let flags = m.value(0i64);
    let result = syscall(IOCTL, &[fd, FS_IOC_GETFLAGS, flags.0]);
    if result != 0 {
        assert!(
            [-ENOTTY, -EOPNOTSUPP, -ENOSYS, -EINVAL].contains(&result),
            "FS_IOC_GETFLAGS: {result}"
        );
    }

    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(syscall(UNLINK, &[path]), 0);
}

/// `should_skip_missing_virtiofs`.
fn should_skip_missing_virtiofs(result: isize) -> bool {
    [-ENODEV, -ENOENT, -EINVAL, -EOPNOTSUPP, -ENOSYS].contains(&result)
}

/// `VirtioFsSmoke.MountReadExecAndOverlayLower`.
fn mount_read_exec_and_overlay_lower(m: &mut User) {
    let pid = syscall(GETPID, &[]);
    let root = in_root(m, pid, "", "");
    let mnt = in_root(m, pid, "/mnt", "");
    let upper = in_root(m, pid, "/upper", "");
    let work = in_root(m, pid, "/work", "");
    let merged = in_root(m, pid, "/merged", "");

    let tmp = m.str("/tmp");
    for directory in [tmp, root, mnt, upper, work, merged] {
        assert_eq!(ensure_dir(m, directory), 0);
    }

    // Each of the functions gets the memory after this point, as a frame.
    let busybox = m.str(BUSYBOX);
    let share = m.str("hostshare");
    let virtiofs = m.str("virtiofs");
    let frame = *m;
    assert_repeated_busybox_exec(frame, busybox, "ls", 1);
    assert_repeated_busybox_exec(frame, busybox, "uname", 1);

    let result = syscall(MOUNT, &[share, mnt, virtiofs, 0, 0]);
    if result != 0 {
        cleanup_tree(frame, pid);
        // The test is skipped: there is no such share.
        assert!(
            should_skip_missing_virtiofs(result),
            "mount virtiofs: {result}"
        );
        skip("there is no virtiofs device");
        return;
    }

    assert_directory_probe_loop(frame, pid, "/mnt", 3, true);
    assert_virtiofs_write_fsync_read_ioctl(frame, pid, "/mnt");
    let path = in_root(m, pid, "/mnt", "/hello.txt");
    assert_file_contains_prefix(*m, path, b"virtiofs-host-file");

    let path = in_root(m, pid, "/mnt", "/busybox");
    assert_mmap_matches_pread(*m, path);
    let local_copy = in_root(m, pid, "", "/local_busybox");
    let frame = *m;
    assert_copy_file(frame, path, local_copy);
    assert_repeated_busybox_exec(frame, local_copy, "ls", 1);
    assert_repeated_busybox_exec(frame, local_copy, "uname", 1);
    assert_repeated_busybox_exec(frame, path, "ls", 2);
    assert_repeated_busybox_exec(frame, path, "uname", 3);

    assert_eq!(syscall(UMOUNT2, &[mnt, 0]), 0);
    assert_eq!(syscall(MOUNT, &[share, mnt, virtiofs, 0, 0]), 0);
    assert_directory_probe_loop(frame, pid, "/mnt", 2, true);
    assert_virtiofs_write_fsync_read_ioctl(frame, pid, "/mnt");

    let options = m.room::<u8>(512);
    let len = put_text(
        options,
        format_args!(
            "lowerdir=/tmp/virtiofs_smoke_{pid}/mnt,\
             upperdir=/tmp/virtiofs_smoke_{pid}/upper,\
             workdir=/tmp/virtiofs_smoke_{pid}/work"
        ),
    );
    options.at(len).store(0);
    let overlay = m.str("overlay");
    assert_eq!(syscall(MOUNT, &[overlay, merged, overlay, 0, options.0]), 0);

    let frame = *m;
    assert_directory_probe_loop(frame, pid, "/merged", 3, false);
    let path = in_root(m, pid, "/merged", "/busybox");
    let frame = *m;
    assert_mmap_matches_pread(frame, path);
    assert_repeated_busybox_exec(frame, path, "ls", 2);
    assert_repeated_busybox_exec(frame, path, "uname", 3);

    cleanup_tree(frame, pid);
}

pub fn main() {
    let mut m = User::new(0x20000);
    mount_read_exec_and_overlay_lower(&mut m);
    exit_group(0)
}
