//! DragonOS, `anon_inode_semantics.cc`: the descriptors of the anonymous
//! inode filesystem (eventfd, timerfd, epoll, inotify, signalfd, pidfd, a BPF
//! map, a BPF program and an fsopen context) are files of that filesystem:
//! `fstat` gives them mode `0600` and no file type, `fstatfs` gives
//! `ANON_INODE_FS_MAGIC`, and `/proc/self/fd/<fd>` is the name of their
//! provider. A socket keeps the file type of a socket.
//! From `anon_inode_semantics.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const GETPID: usize = 39;
const SOCKET: usize = 41;
const READLINK: usize = 89;
const FSTATFS: usize = 138;
const EVENTFD2: usize = 290;
const TIMERFD_CREATE: usize = 283;
const EPOLL_CREATE1: usize = 291;
const INOTIFY_INIT1: usize = 294;
const SIGNALFD4: usize = 289;
const BPF: usize = 321;
const PERF_EVENT_OPEN: usize = 298;
const FSOPEN: usize = 430;
const PIDFD_OPEN: usize = 434;

// Errors.
const EPERM: isize = 1;
const EACCES: isize = 13;

// The flags of the calls that make the descriptors.
const EFD_CLOEXEC: usize = 0x80000;
const TFD_CLOEXEC: usize = 0x80000;
const EPOLL_CLOEXEC: usize = 0x80000;
const IN_CLOEXEC: usize = 0x80000;
const SFD_CLOEXEC: usize = 0x80000;
const FSOPEN_CLOEXEC: usize = 1;

// `CLOCK_MONOTONIC`, `AF_UNIX` and `SOCK_STREAM`.
const CLOCK_MONOTONIC: usize = 1;
const AF_UNIX: usize = 1;
const SOCK_STREAM: usize = 1;

/// `kAnonInodeMagic`.
const ANON_INODE_FS_MAGIC: i64 = 0x0904_1934;

// What `st_mode` holds.
const S_IFMT: u32 = 0o170_000;
const S_IFSOCK: u32 = 0o140_000;
const MODE_MASK: u32 = 0o7777;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at 24.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;

/// `struct statfs` of the x86-64 ABI: 120 bytes, with `f_type` at 0.
const STATFS_SIZE: usize = 120;
const F_TYPE: usize = 0;

/// `char link[64]` and `char target[128]`.
const LINK_CAP: usize = 64;
const TARGET_CAP: usize = 128;

/// `union bpf_attr`: 168 bytes, with the fields of `BPF_MAP_CREATE` and of
/// `BPF_PROG_LOAD` at the start.
const BPF_ATTR_SIZE: usize = 168;
const MAP_TYPE: usize = 0;
const KEY_SIZE: usize = 4;
const VALUE_SIZE: usize = 8;
const MAX_ENTRIES: usize = 12;
const PROG_TYPE: usize = 0;
const INSN_CNT: usize = 4;
const INSNS: usize = 8;
const LICENSE: usize = 16;

/// The commands of `bpf`, and the types that the test asks for.
const BPF_MAP_CREATE: usize = 0;
const BPF_PROG_LOAD: usize = 5;
const BPF_MAP_TYPE_ARRAY: u32 = 2;
const BPF_PROG_TYPE_CGROUP_DEVICE: u32 = 15;

/// `struct bpf_insn`: `code` at 0, the registers at 1, `off` at 2, `imm` at 4.
const BPF_INSN_SIZE: usize = 8;
const BPF_MOV_K: u8 = 0xb4;
const BPF_EXIT: u8 = 0x95;

/// `struct perf_event_attr`: 144 bytes, with `type` at 0, `size` at 4,
/// `config` at 8 and `sample_type` at 24.
const PERF_ATTR_SIZE: usize = 144;
const PERF_TYPE: usize = 0;
const PERF_SIZE: usize = 4;
const PERF_CONFIG: usize = 8;
const PERF_SAMPLE_TYPE: usize = 24;
const PERF_TYPE_SOFTWARE: u32 = 1;
const PERF_COUNT_SW_BPF_OUTPUT: u64 = 10;
const PERF_SAMPLE_RAW: u64 = 0x400;

/// `snprintf(link, sizeof(link), "/proc/self/fd/%d", fd)`.
fn put_fd_path(link: UPtr<u8>, fd: usize) {
    const PREFIX: &[u8] = b"/proc/self/fd/";
    for (i, &byte) in PREFIX.iter().enumerate() {
        link.at(i).store(byte);
    }
    let mut digits = [0u8; 20];
    let mut count = 0;
    let mut value = fd;
    loop {
        digits[count] = b'0' + (value % 10) as u8;
        count += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    let mut at = PREFIX.len();
    while count > 0 {
        count -= 1;
        link.at(at).store(digits[count]);
        at += 1;
    }
    link.at(at).store(0);
}

/// `CheckAnonFd`: `fd` is a file of the anonymous inode filesystem, and
/// `/proc/self/fd/<fd>` is `expected_path`.
fn check_anon_fd(m: &mut User, fd: isize, expected_path: &[u8]) {
    assert!(fd >= 0, "the descriptor is {fd}");

    let st = m.room::<u8>(STAT_SIZE);
    let rc = syscall(FSTAT, &[fd as usize, st.0]);
    assert_eq!(rc, 0, "fstat failed: errno={}", -rc);
    let mode = st.field::<u32>(ST_MODE).load();
    assert_eq!(mode & MODE_MASK, 0o600);
    assert_eq!(mode & S_IFMT, 0);

    let fs = m.room::<u8>(STATFS_SIZE);
    let rc = syscall(FSTATFS, &[fd as usize, fs.0]);
    assert_eq!(rc, 0, "fstatfs failed: errno={}", -rc);
    assert_eq!(fs.field::<i64>(F_TYPE).load(), ANON_INODE_FS_MAGIC);

    let link = m.room::<u8>(LINK_CAP);
    put_fd_path(link, fd as usize);
    let target = m.room::<u8>(TARGET_CAP);
    let n = syscall(READLINK, &[link.0, target.0, TARGET_CAP - 1]);
    assert!(n > 0, "readlink failed: errno={}", -n);
    let n = n as usize;
    let mut got = [0u8; TARGET_CAP];
    target.get(&mut got);
    assert_eq!(&got[..n], expected_path);

    assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
}

/// `AnonInodeSemantics.ExistingProvidersUseCommonFilesystem`.
fn existing_providers_use_common_filesystem(m: &mut User) {
    let fd = syscall(EVENTFD2, &[0, EFD_CLOEXEC]);
    check_anon_fd(m, fd, b"anon_inode:[eventfd]");

    let fd = syscall(TIMERFD_CREATE, &[CLOCK_MONOTONIC, TFD_CLOEXEC]);
    check_anon_fd(m, fd, b"anon_inode:[timerfd]");

    let fd = syscall(EPOLL_CREATE1, &[EPOLL_CLOEXEC]);
    check_anon_fd(m, fd, b"anon_inode:[eventpoll]");

    let fd = syscall(INOTIFY_INIT1, &[IN_CLOEXEC]);
    check_anon_fd(m, fd, b"anon_inode:inotify");

    // `sigemptyset(&mask)`: eight bytes of the set, all zero.
    let mask = m.value(0u64);
    let fd = syscall(SIGNALFD4, &[usize::MAX, mask.0, 8, SFD_CLOEXEC]);
    check_anon_fd(m, fd, b"anon_inode:[signalfd]");

    let pid = syscall(GETPID, &[]) as usize;
    let fd = syscall(PIDFD_OPEN, &[pid, 0]);
    check_anon_fd(m, fd, b"anon_inode:[pidfd]");
}

/// `AnonInodeSemantics.SocketStatStillUsesSocketMode`.
fn socket_stat_still_uses_socket_mode(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_UNIX, SOCK_STREAM, 0]);
    assert!(fd >= 0, "socket failed: errno={}", -fd);
    let st = m.room::<u8>(STAT_SIZE);
    let rc = syscall(FSTAT, &[fd as usize, st.0]);
    assert_eq!(rc, 0, "fstat failed: errno={}", -rc);
    let mode = st.field::<u32>(ST_MODE).load();
    assert_eq!(mode & S_IFMT, S_IFSOCK);
    assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
}

/// `AnonInodeSemantics.BpfMapUsesCommonFilesystem`.
fn bpf_map_uses_common_filesystem(m: &mut User) {
    let attr = m.room::<u8>(BPF_ATTR_SIZE);
    attr.field::<u32>(MAP_TYPE).store(BPF_MAP_TYPE_ARRAY);
    attr.field::<u32>(KEY_SIZE).store(4);
    attr.field::<u32>(VALUE_SIZE).store(8);
    attr.field::<u32>(MAX_ENTRIES).store(1);

    let fd = syscall(BPF, &[BPF_MAP_CREATE, attr.0, BPF_ATTR_SIZE]);
    if fd == -EPERM || fd == -EACCES {
        // `GTEST_SKIP`: the host denied BPF, so the case is not made.
        skip("the host BPF policy denied map creation");
        return;
    }
    check_anon_fd(m, fd, b"anon_inode:bpf-map");
}

/// `AnonInodeSemantics.BpfProgramUsesCommonFilesystem`.
fn bpf_program_uses_common_filesystem(m: &mut User) {
    // `BPF_ALU | BPF_MOV | BPF_K` with `imm` 1, then `BPF_JMP | BPF_EXIT`.
    let insns = m.room::<u8>(2 * BPF_INSN_SIZE);
    insns.at(0).store(BPF_MOV_K);
    insns.at(4).store(1);
    insns.at(BPF_INSN_SIZE).store(BPF_EXIT);
    let license = m.bytes(b"GPL\0");

    let attr = m.room::<u8>(BPF_ATTR_SIZE);
    attr.field::<u32>(PROG_TYPE)
        .store(BPF_PROG_TYPE_CGROUP_DEVICE);
    attr.field::<u32>(INSN_CNT).store(2);
    attr.field::<usize>(INSNS).store(insns.0);
    attr.field::<usize>(LICENSE).store(license.0);

    let fd = syscall(BPF, &[BPF_PROG_LOAD, attr.0, BPF_ATTR_SIZE]);
    if fd == -EPERM || fd == -EACCES {
        // `GTEST_SKIP`: the host denied BPF, so the case is not made.
        skip("the host BPF policy denied program load");
        return;
    }
    check_anon_fd(m, fd, b"anon_inode:bpf-prog");
}

/// `AnonInodeSemantics.PerfEventRetainsSpecialMmapFilesystem`.
fn perf_event_retains_special_mmap_filesystem(m: &mut User) {
    let attr = m.room::<u8>(PERF_ATTR_SIZE);
    attr.field::<u32>(PERF_TYPE).store(PERF_TYPE_SOFTWARE);
    attr.field::<u32>(PERF_SIZE).store(PERF_ATTR_SIZE as u32);
    attr.field::<u64>(PERF_CONFIG)
        .store(PERF_COUNT_SW_BPF_OUTPUT);
    attr.field::<u64>(PERF_SAMPLE_TYPE).store(PERF_SAMPLE_RAW);

    let fd = syscall(PERF_EVENT_OPEN, &[attr.0, usize::MAX, 0, usize::MAX, 0]);
    if fd == -EPERM || fd == -EACCES {
        // `GTEST_SKIP`: the host denied perf events, so the case is not made.
        skip("the host perf policy denied event creation");
        return;
    }
    check_anon_fd(m, fd, b"anon_inode:[perf_event]");
}

/// `AnonInodeSemantics.FsContextUsesCommonFilesystem`.
fn fs_context_uses_common_filesystem(m: &mut User) {
    let name = m.str("tmpfs");
    let fd = syscall(FSOPEN, &[name, FSOPEN_CLOEXEC]);
    if fd == -EPERM || fd == -EACCES {
        // `GTEST_SKIP`: the host denied fsopen, so the case is not made.
        skip("the host mount policy denied fsopen");
        return;
    }
    check_anon_fd(m, fd, b"anon_inode:[fscontext]");
}

pub fn main() {
    let mut m = User::new(0x8000);
    existing_providers_use_common_filesystem(&mut m);
    socket_stat_still_uses_socket_mode(&mut m);
    bpf_map_uses_common_filesystem(&mut m);
    bpf_program_uses_common_filesystem(&mut m);
    perf_event_retains_special_mmap_filesystem(&mut m);
    fs_context_uses_common_filesystem(&mut m);
    exit_group(0)
}
