//! DragonOS, `pipe_metadata.cc`: the metadata of pipes. A `pipe2` that cannot
//! write its pair installs no descriptor; an anonymous pipe has one inode for
//! both ends, whose owner, mode and times change as those of a file do, with the
//! same permission checks, also in a user namespace; a named fifo keeps them in
//! its inode; and the capacity of a pipe is not its size.
//! From `pipe_metadata.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const ALARM: usize = 37;
const WAIT4: usize = 61;
const FCNTL: usize = 72;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const FCHMOD: usize = 91;
const CHOWN: usize = 92;
const FCHOWN: usize = 93;
const SETUID: usize = 105;
const SETGID: usize = 106;
const GETEUID: usize = 107;
const GETEGID: usize = 108;
const SETRESUID: usize = 117;
const CAPGET: usize = 125;
const CAPSET: usize = 126;
const PRCTL: usize = 157;
const OPENAT: usize = 257;
const MKNODAT: usize = 259;
const NEWFSTATAT: usize = 262;
const UNSHARE: usize = 272;
const UTIMENSAT: usize = 280;
const PIPE2: usize = 293;

// Errors.
const EPERM: isize = 1;
const EBADF: isize = 9;
const EACCES: isize = 13;
const EFAULT: isize = 14;
const EINVAL: isize = 22;

// The arguments of the calls.
const AT_FDCWD: isize = -100;
const O_WRONLY: usize = 1;
const O_RDWR: usize = 2;
const O_APPEND: usize = 0x400;
const O_NONBLOCK: usize = 0x800;
const O_CLOEXEC: usize = 0x8_0000;
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 2;
const MAP_ANONYMOUS: usize = 0x20;
const F_SETPIPE_SZ: usize = 1031;
const F_GETPIPE_SZ: usize = 1032;
const PR_GET_DUMPABLE: usize = 3;
const PR_SET_DUMPABLE: usize = 4;
const CLONE_NEWUSER: usize = 0x1000_0000;
const UTIME_OMIT: i64 = (1 << 30) - 2;
const LINUX_CAPABILITY_VERSION_3: u32 = 0x2008_0522;
const CAP_CHOWN: u32 = 0;
const CAP_FSETID: u32 = 4;

/// `-1` as a `uid_t`, a `gid_t` or a descriptor: "no change", or none.
const NONE: usize = usize::MAX;

// The mode bits.
const S_IFMT: u32 = 0o170_000;
const S_IFIFO: u32 = 0o10_000;
const S_ISUID: u32 = 0o4000;
const S_ISGID: u32 = 0o2000;

/// `struct stat` of the x86-64 ABI, and the offsets of the fields that are read.
const STAT_SIZE: usize = 144;
const ST_DEV: usize = 0;
const ST_INO: usize = 8;
const ST_MODE: usize = 24;
const ST_UID: usize = 28;
const ST_GID: usize = 32;
const ST_SIZE: usize = 48;
const ST_ATIME: usize = 72;
const ST_MTIME: usize = 88;
const ST_CTIME: usize = 104;

const PAGE_SIZE: usize = 0x1000;

/// The times that the tests set, as `timespec`s: seconds and nanoseconds.
const TIMES: [i64; 4] = [1_700_000_000, 0, 1_700_000_001, 0];

/// The directory of `TempFifo`, `mkdtemp("/tmp/pipe-metadata-XXXXXX")` with
/// `AAAAAA` for `XXXXXX`, and the fifo in it.
const FIFO_DIR: &str = "/tmp/pipe-metadata-AAAAAA";
const FIFO_PATH: &str = "/tmp/pipe-metadata-AAAAAA/fifo";

fn close(fd: usize) -> isize {
    syscall(CLOSE, &[fd])
}

fn geteuid() -> u32 {
    syscall(GETEUID, &[]) as u32
}

fn fstat(fd: usize, st: UPtr<u8>) -> isize {
    syscall(FSTAT, &[fd, st.0])
}

fn stat(path: usize, st: UPtr<u8>) -> isize {
    syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, st.0, 0])
}

fn fchown(fd: usize, uid: usize, gid: usize) -> isize {
    syscall(FCHOWN, &[fd, uid, gid])
}

fn fchmod(fd: usize, mode: usize) -> isize {
    syscall(FCHMOD, &[fd, mode])
}

/// `futimens(fd, times)`.
fn futimens(fd: usize, times: UPtr<[i64; 4]>) -> isize {
    syscall(UTIMENSAT, &[fd, 0, times.0, 0])
}

fn u32_at(st: UPtr<u8>, offset: usize) -> u32 {
    st.field::<u32>(offset).load()
}

fn i64_at(st: UPtr<u8>, offset: usize) -> i64 {
    st.field::<i64>(offset).load()
}

/// `PipeFds`: a pipe whose two ends are closed at the end of its test.
#[derive(Clone, Copy)]
struct PipeFds {
    read: usize,
    write: usize,
}

impl PipeFds {
    /// `Open`.
    #[track_caller]
    fn open(m: &mut User) -> Self {
        let fds = m.value([-1i32; 2]);
        assert_eq!(syscall(PIPE2, &[fds.0, O_CLOEXEC]), 0);
        let [read, write] = fds.load();
        PipeFds {
            read: read as usize,
            write: write as usize,
        }
    }

    /// The destructor.
    fn close(self) {
        close(self.read);
        close(self.write);
    }
}

/// `TempFifo`: a fifo in a directory of its own.
#[derive(Clone, Copy)]
struct TempFifo {
    dir: usize,
    path: usize,
}

impl TempFifo {
    /// `Create`.
    #[track_caller]
    fn create(m: &mut User) -> Self {
        let dir = m.str(FIFO_DIR);
        assert_eq!(syscall(MKDIR, &[dir, 0o700]), 0);
        let path = m.str(FIFO_PATH);
        assert_eq!(
            syscall(
                MKNODAT,
                &[AT_FDCWD as usize, path, (S_IFIFO | 0o600) as usize, 0]
            ),
            0
        );
        TempFifo { dir, path }
    }

    /// The destructor.
    fn remove(self) {
        syscall(UNLINK, &[self.path]);
        syscall(RMDIR, &[self.dir]);
    }

    /// `open(path, O_RDWR | O_NONBLOCK)`.
    #[track_caller]
    fn open(self) -> usize {
        ok(syscall(
            OPENAT,
            &[AT_FDCWD as usize, self.path, O_RDWR | O_NONBLOCK, 0],
        ))
    }
}

#[track_caller]
fn expect_same_identity_and_attributes(by_fd: UPtr<u8>, by_path: UPtr<u8>) {
    assert_eq!(i64_at(by_fd, ST_DEV), i64_at(by_path, ST_DEV));
    assert_eq!(i64_at(by_fd, ST_INO), i64_at(by_path, ST_INO));
    assert_eq!(u32_at(by_fd, ST_UID), u32_at(by_path, ST_UID));
    assert_eq!(u32_at(by_fd, ST_GID), u32_at(by_path, ST_GID));
    assert_eq!(u32_at(by_fd, ST_MODE), u32_at(by_path, ST_MODE));
    assert_eq!(i64_at(by_fd, ST_ATIME), i64_at(by_path, ST_ATIME));
    assert_eq!(i64_at(by_fd, ST_MTIME), i64_at(by_path, ST_MTIME));
}

/// `waitpid` for `child`, which must have exited with 0.
#[track_caller]
fn wait_for_success(m: &mut User, child: isize) {
    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
    let status = status.load();
    // WIFEXITED, WEXITSTATUS.
    assert_eq!(status & 0x7f, 0);
    assert_eq!((status >> 8) & 0xff, 0);
}

/// `DropEffectiveCapability`: `capget`, then `capset` without `cap`.
#[track_caller]
fn drop_effective_capability(m: &mut User, cap: u32) {
    let header = m.value([LINUX_CAPABILITY_VERSION_3, 0]);
    // Two of effective, permitted and inheritable.
    let data = m.value([0u32; 6]);
    assert_eq!(syscall(CAPGET, &[header.0, data.0]), 0);
    let effective = data.field::<u32>(12 * (cap / 32) as usize);
    effective.store(effective.load() & !(1 << (cap % 32)));
    assert_eq!(syscall(CAPSET, &[header.0, data.0]), 0);
}

/// `EnterMappedUserNamespace`: a new user namespace, in which 0 is
/// `parent_uid` outside; `map_line` is `"0 <parent_uid> 1\n"`.
#[track_caller]
fn enter_mapped_user_namespace(m: &mut User, map_line: &[u8]) {
    syscall(ALARM, &[10]);
    assert_eq!(syscall(UNSHARE, &[CLONE_NEWUSER]), 0);
    let path = m.str("/proc/self/uid_map");
    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, path, O_WRONLY, 0]));
    let map = m.room::<u8>(64);
    map.put(map_line);
    let written = syscall(WRITE, &[fd, map.0, map_line.len()]);
    close(fd);
    assert_eq!(written, map_line.len() as isize);
}

/// `FaultingDescriptorPairDoesNotPublishOrLeakDescriptors`.
fn faulting_descriptor_pair_does_not_publish_or_leak_descriptors(m: &mut User) {
    // `TwoPageOutput`: two pages of which the second is protected, and a pair
    // that starts with the last `int` of the first.
    let mapping = ok(syscall(
        MMAP,
        &[
            0,
            2 * PAGE_SIZE,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            NONE,
            0,
        ],
    ));
    assert_eq!(
        syscall(MPROTECT, &[mapping + PAGE_SIZE, PAGE_SIZE, PROT_NONE]),
        0
    );
    let pair = mapping + PAGE_SIZE - 4;
    let baseline = m.room::<[i32; 2]>(1);
    assert_eq!(syscall(PIPE2, &[baseline.0, O_CLOEXEC]), 0);
    let [baseline_read, baseline_write] = baseline.load();
    assert_eq!(close(baseline_read as usize), 0);
    assert_eq!(close(baseline_write as usize), 0);

    // The first int is writable, but the second lies on a protected page.
    // No partially copied number is closed: the failed pair was not installed.
    for _attempt in 0..16 {
        assert_eq!(syscall(PIPE2, &[pair, O_CLOEXEC | O_NONBLOCK]), -EFAULT);
    }
    // Flags are rejected before attempting user output.
    assert_eq!(syscall(PIPE2, &[pair, O_APPEND]), -EINVAL);

    let final_pair = PipeFds::open(m);
    assert_eq!(baseline_read as usize, final_pair.read);
    assert_eq!(baseline_write as usize, final_pair.write);
    let byte = m.value(b'p');
    assert_eq!(syscall(WRITE, &[final_pair.write, byte.0, 1]), 1);
    let received = m.value(0u8);
    assert_eq!(syscall(READ, &[final_pair.read, received.0, 1]), 1);
    assert_eq!(byte.load(), received.load());
    final_pair.close();
    syscall(MUNMAP, &[mapping, 2 * PAGE_SIZE]);
}

/// `AnonymousPipeInitialAttributesAndSharedChown`.
fn anonymous_pipe_initial_attributes_and_shared_chown(m: &mut User) {
    let pipe = PipeFds::open(m);
    let read_stat = m.room::<u8>(STAT_SIZE);
    let write_stat = m.room::<u8>(STAT_SIZE);
    assert_eq!(fstat(pipe.read, read_stat), 0);
    assert_eq!(fstat(pipe.write, write_stat), 0);
    assert_eq!(u32_at(read_stat, ST_MODE) & S_IFMT, S_IFIFO);
    assert_eq!(u32_at(read_stat, ST_MODE) & 0o7777, 0o600);
    assert_eq!(i64_at(read_stat, ST_SIZE), 0);
    assert_eq!(geteuid(), u32_at(read_stat, ST_UID));
    assert_eq!(syscall(GETEGID, &[]) as u32, u32_at(read_stat, ST_GID));
    assert!(i64_at(read_stat, ST_CTIME) > 0);
    assert_eq!(i64_at(read_stat, ST_INO), i64_at(write_stat, ST_INO));

    // The change of ownership needs root.
    if geteuid() != 0 {
        pipe.close();
        skip("the ownership change needs root");
        return;
    }
    assert_eq!(fchown(pipe.read, 1234, 5678), 0);
    assert_eq!(fstat(pipe.write, write_stat), 0);
    assert_eq!(u32_at(write_stat, ST_UID), 1234);
    assert_eq!(u32_at(write_stat, ST_GID), 5678);
    assert_eq!(fchown(pipe.write, NONE, NONE), 0);
    assert_eq!(fstat(pipe.read, read_stat), 0);
    assert_eq!(u32_at(read_stat, ST_UID), 1234);
    assert_eq!(u32_at(read_stat, ST_GID), 5678);
    assert_eq!(fchmod(pipe.read, 0o640), 0);
    assert_eq!(fstat(pipe.write, write_stat), 0);
    assert_eq!(u32_at(write_stat, ST_MODE) & S_IFMT, S_IFIFO);
    assert_eq!(u32_at(write_stat, ST_MODE) & 0o7777, 0o640);
    assert_eq!(fchown(NONE, 0, 0), -EBADF);
    pipe.close();
}

/// `CapacityDoesNotBecomeFileSize`.
fn capacity_does_not_become_file_size(m: &mut User) {
    let pipe = PipeFds::open(m);
    let capacity = syscall(FCNTL, &[pipe.read, F_GETPIPE_SZ]);
    assert!(capacity > 0);
    let before = m.room::<u8>(STAT_SIZE);
    assert_eq!(fstat(pipe.read, before), 0);
    assert_eq!(i64_at(before, ST_SIZE), 0);

    let resized = syscall(FCNTL, &[pipe.read, F_SETPIPE_SZ, 4096]);
    assert!(resized > 0);
    assert_eq!(resized, syscall(FCNTL, &[pipe.write, F_GETPIPE_SZ]));
    let after = m.room::<u8>(STAT_SIZE);
    assert_eq!(fstat(pipe.write, after), 0);
    assert_eq!(i64_at(after, ST_SIZE), 0);
    pipe.close();
}

/// `"/proc/self/fd/<fd>"`, as a C string.
fn proc_fd_path(m: &mut User, fd: usize) -> usize {
    let path = m.room::<u8>(64);
    put_text(path, format_args!("/proc/self/fd/{fd}"));
    path.0
}

/// `ProcFdUtimesUpdatesAnonymousPipe`.
fn proc_fd_utimes_updates_anonymous_pipe(m: &mut User) {
    let pipe = PipeFds::open(m);
    let proc_path = proc_fd_path(m, pipe.read);
    let times = m.value(TIMES);
    // `utimes` of the C library.
    assert_eq!(
        syscall(UTIMENSAT, &[AT_FDCWD as usize, proc_path, times.0, 0]),
        0
    );
    let st = m.room::<u8>(STAT_SIZE);
    assert_eq!(fstat(pipe.write, st), 0);
    assert_eq!(TIMES[0], i64_at(st, ST_ATIME));
    assert_eq!(TIMES[2], i64_at(st, ST_MTIME));
    pipe.close();
}

/// `NamedFifoFdAttributesUsePersistentInode`.
fn named_fifo_fd_attributes_use_persistent_inode(m: &mut User) {
    if geteuid() != 0 {
        skip("the ownership change needs root");
        return;
    }
    let fifo = TempFifo::create(m);
    let fd = fifo.open();

    let by_fd = m.room::<u8>(STAT_SIZE);
    let by_path = m.room::<u8>(STAT_SIZE);
    assert_eq!(fstat(fd, by_fd), 0);
    assert_eq!(stat(fifo.path, by_path), 0);
    expect_same_identity_and_attributes(by_fd, by_path);

    assert_eq!(fchown(fd, 1234, 5678), 0);
    assert_eq!(fchmod(fd, 0o640), 0);
    let times = m.value(TIMES);
    assert_eq!(futimens(fd, times), 0);
    assert_eq!(fstat(fd, by_fd), 0);
    assert_eq!(stat(fifo.path, by_path), 0);
    expect_same_identity_and_attributes(by_fd, by_path);
    assert_eq!(u32_at(by_fd, ST_MODE) & S_IFMT, S_IFIFO);
    assert_eq!(u32_at(by_fd, ST_UID), 1234);
    assert_eq!(u32_at(by_fd, ST_GID), 5678);
    assert_eq!(u32_at(by_fd, ST_MODE) & 0o7777, 0o640);
    assert_eq!(TIMES[0], i64_at(by_fd, ST_ATIME));
    assert_eq!(TIMES[2], i64_at(by_fd, ST_MTIME));

    assert_eq!(close(fd), 0);
    let fd = fifo.open();
    assert_eq!(fstat(fd, by_fd), 0);
    assert_eq!(stat(fifo.path, by_path), 0);
    expect_same_identity_and_attributes(by_fd, by_path);
    assert_eq!(u32_at(by_fd, ST_UID), 1234);
    assert_eq!(u32_at(by_fd, ST_GID), 5678);
    assert_eq!(u32_at(by_fd, ST_MODE) & 0o7777, 0o640);
    close(fd);
    fifo.remove();
}

/// `UnprivilegedProcessCannotTakeAnotherOwnersPipe`.
fn unprivileged_process_cannot_take_another_owners_pipe(m: &mut User) {
    if geteuid() != 0 {
        skip("dropping privileges needs root");
        return;
    }
    let pipe = PipeFds::open(m);
    let child = fork_tid(m.room(1), move || {
        assert_eq!(syscall(SETGID, &[65534]), 0);
        assert_eq!(syscall(SETUID, &[65534]), 0);
        assert_eq!(fchown(pipe.read, NONE, NONE), 0);
        assert_eq!(fchown(pipe.read, 65534, 65534), -EPERM);
        0
    });
    assert!(child >= 0);
    wait_for_success(m, child);
    pipe.close();
}

/// `FsuidNotRealUidControlsPipeOwnership`.
fn fsuid_not_real_uid_controls_pipe_ownership(m: &mut User) {
    if geteuid() != 0 {
        skip("changing credentials needs root");
        return;
    }
    let tid = m.room(1);
    let mut own = *m;
    let child = fork_tid(tid, move || {
        assert_eq!(syscall(SETRESUID, &[1234, 0, 0]), 0);
        let fds = own.value([-1i32; 2]);
        assert_eq!(syscall(PIPE2, &[fds.0, O_CLOEXEC]), 0);
        let fd = fds.load()[0] as usize;
        let st = own.room::<u8>(STAT_SIZE);
        assert_eq!(fstat(fd, st), 0);
        assert_eq!(u32_at(st, ST_UID), 0);
        assert_eq!(fchown(fd, NONE, NONE), 0);
        0
    });
    assert!(child >= 0);
    wait_for_success(m, child);
}

/// `NonOwnerCannotClearSetuidViaNoopChown`.
fn non_owner_cannot_clear_setuid_via_noop_chown(m: &mut User) {
    if geteuid() != 0 {
        skip("dropping privileges needs root");
        return;
    }
    let pipe = PipeFds::open(m);
    assert_eq!(fchmod(pipe.read, 0o4600), 0);
    let child = fork_tid(m.room(1), move || {
        assert_eq!(syscall(SETGID, &[65534]), 0);
        assert_eq!(syscall(SETUID, &[65534]), 0);
        assert_eq!(fchown(pipe.read, NONE, NONE), -EPERM);
        0
    });
    assert!(child >= 0);
    wait_for_success(m, child);
    pipe.close();
}

/// `ChmodClearsSetgidOutsideOwningGroup`.
fn chmod_clears_setgid_outside_owning_group(m: &mut User) {
    if geteuid() != 0 {
        skip("dropping privileges needs root");
        return;
    }
    let pipe = PipeFds::open(m);
    assert_eq!(fchown(pipe.read, 1234, 5678), 0);
    let tid = m.room(1);
    let mut own = *m;
    let child = fork_tid(tid, move || {
        assert_eq!(syscall(SETGID, &[1234]), 0);
        assert_eq!(syscall(SETUID, &[1234]), 0);
        assert_eq!(fchmod(pipe.read, 0o2770), 0);
        let st = own.room::<u8>(STAT_SIZE);
        assert_eq!(fstat(pipe.write, st), 0);
        assert_eq!(u32_at(st, ST_MODE) & S_ISGID, 0);
        0
    });
    assert!(child >= 0);
    wait_for_success(m, child);
    pipe.close();
}

/// `RootWithoutCapChownCannotTakePipeOwnership`.
fn root_without_cap_chown_cannot_take_pipe_ownership(m: &mut User) {
    if geteuid() != 0 {
        skip("dropping a capability needs root");
        return;
    }
    let pipe = PipeFds::open(m);
    let tid = m.room(1);
    let mut own = *m;
    let child = fork_tid(tid, move || {
        drop_effective_capability(&mut own, CAP_CHOWN);
        assert_eq!(fchown(pipe.read, 1234, 5678), -EPERM);
        0
    });
    assert!(child >= 0);
    wait_for_success(m, child);
    pipe.close();
}

/// `ChownModeUpdateChecksRequestedGroupForSetgid`.
fn chown_mode_update_checks_requested_group_for_setgid(m: &mut User) {
    if geteuid() != 0 {
        skip("dropping a capability needs root");
        return;
    }
    let pipe = PipeFds::open(m);
    assert_eq!(fchmod(pipe.read, 0o6660), 0);
    let tid = m.room(1);
    let mut own = *m;
    let child = fork_tid(tid, move || {
        drop_effective_capability(&mut own, CAP_FSETID);
        assert_eq!(fchown(pipe.read, NONE, 5678), 0);
        let st = own.room::<u8>(STAT_SIZE);
        assert_eq!(fstat(pipe.write, st), 0);
        assert_eq!(u32_at(st, ST_MODE) & (S_ISUID | S_ISGID), 0);
        0
    });
    assert!(child >= 0);
    wait_for_success(m, child);
    pipe.close();
}

/// `NonOwnerCannotSetExplicitTimes`.
fn non_owner_cannot_set_explicit_times(m: &mut User) {
    if geteuid() != 0 {
        skip("dropping privileges needs root");
        return;
    }
    let pipe = PipeFds::open(m);
    let tid = m.room(1);
    let mut own = *m;
    let child = fork_tid(tid, move || {
        assert_eq!(syscall(SETGID, &[65534]), 0);
        assert_eq!(syscall(SETUID, &[65534]), 0);
        let omitted = own.value([0, UTIME_OMIT, 0, UTIME_OMIT]);
        assert_eq!(futimens(pipe.read, omitted), 0);
        let times = own.value(TIMES);
        assert_eq!(futimens(pipe.read, times), -EPERM);
        0
    });
    assert!(child >= 0);
    wait_for_success(m, child);
    pipe.close();
}

/// `OwnershipTransferRevokesFdAttributeWrites`.
fn ownership_transfer_revokes_fd_attribute_writes(m: &mut User) {
    if geteuid() != 0 {
        skip("transferring ownership needs root");
        return;
    }
    let target = PipeFds::open(m);
    assert_eq!(fchown(target.read, 1234, 1234), 0);
    let ready = m.value([-1i32; 2]);
    let proceed = m.value([-1i32; 2]);
    assert_eq!(syscall(PIPE2, &[ready.0, 0]), 0);
    assert_eq!(syscall(PIPE2, &[proceed.0, 0]), 0);
    let [ready_read, ready_write] = ready.load().map(|fd| fd as usize);
    let [proceed_read, proceed_write] = proceed.load().map(|fd| fd as usize);
    let tid = m.room(1);
    let mut own = *m;
    let child = fork_tid(tid, move || {
        close(ready_read);
        close(proceed_write);
        assert_eq!(syscall(SETGID, &[1234]), 0);
        assert_eq!(syscall(SETUID, &[1234]), 0);
        let marker = own.value(b'x');
        assert_eq!(syscall(WRITE, &[ready_write, marker.0, 1]), 1);
        assert_eq!(syscall(READ, &[proceed_read, marker.0, 1]), 1);
        assert_eq!(fchmod(target.read, 0o644), -EPERM);
        let times = own.value(TIMES);
        assert_eq!(futimens(target.read, times), -EPERM);
        let proc_path = proc_fd_path(&mut own, target.read);
        let tv = own.value(TIMES);
        let result = syscall(UTIMENSAT, &[AT_FDCWD as usize, proc_path, tv.0, 0]);
        // Path lookup may reject the procfd earlier with EACCES; either error
        // must leave the inherited pipe's attributes unchanged.
        assert!(
            result == -EPERM || result == -EACCES,
            "utimes(procfd) result={result}"
        );
        0
    });
    assert!(child >= 0);
    close(ready_write);
    close(proceed_read);
    let marker = m.value(0u8);
    assert_eq!(syscall(READ, &[ready_read, marker.0, 1]), 1);
    assert_eq!(fchown(target.write, 5678, 5678), 0);
    assert_eq!(syscall(WRITE, &[proceed_write, marker.0, 1]), 1);
    close(ready_read);
    close(proceed_write);
    wait_for_success(m, child);
    let st = m.room::<u8>(STAT_SIZE);
    assert_eq!(fstat(target.read, st), 0);
    assert_eq!(u32_at(st, ST_UID), 5678);
    assert_eq!(u32_at(st, ST_MODE) & 0o7777, 0o600);
    target.close();
}

/// `UnmappedInodeCannotBeChangedWithUsernsCapabilities`.
fn unmapped_inode_cannot_be_changed_with_userns_capabilities(m: &mut User) {
    if geteuid() != 0 {
        skip("there is no root for user namespaces");
        return;
    }
    let pipe = PipeFds::open(m);
    assert_eq!(fchown(pipe.read, 1234, 1234), 0);
    let fifo = TempFifo::create(m);
    assert_eq!(syscall(CHOWN, &[fifo.path, 1234, 1234]), 0);
    let fifo_fd = fifo.open();

    let tid = m.room(1);
    let mut own = *m;
    let child = fork_tid(tid, move || {
        enter_mapped_user_namespace(&mut own, b"0 0 1\n");
        let times = own.value(TIMES);
        for fd in [pipe.read, fifo_fd] {
            assert_eq!(fchown(fd, 0, NONE), -EPERM);
            assert_eq!(fchmod(fd, 0o644), -EPERM);
            assert_eq!(futimens(fd, times), -EPERM);
        }
        0
    });
    assert!(child >= 0);
    wait_for_success(m, child);
    close(fifo_fd);
    fifo.remove();
    pipe.close();
}

/// `UserNamespaceChownTargetUsesMappedGlobalId`.
fn user_namespace_chown_target_uses_mapped_global_id(m: &mut User) {
    if geteuid() != 0 {
        skip("there is no root for user namespaces");
        return;
    }
    let pipe = PipeFds::open(m);
    assert_eq!(fchown(pipe.read, 1000, 1000), 0);
    let fifo = TempFifo::create(m);
    assert_eq!(syscall(CHOWN, &[fifo.path, 1000, 1000]), 0);
    let fifo_fd = fifo.open();

    let tid = m.room(1);
    let mut own = *m;
    let child = fork_tid(tid, move || {
        syscall(ALARM, &[10]);
        assert_eq!(syscall(SETGID, &[1000]), 0);
        assert_eq!(syscall(SETUID, &[1000]), 0);
        // Credential changes can make the task non-dumpable. Its ordinary proc
        // control files are then root-owned, and a map cannot be written.
        assert!(syscall(PRCTL, &[PR_GET_DUMPABLE]) >= 0);
        // The system-wide suid_dumpable policy can be 0, 1 or 2: the
        // non-dumpable control is established explicitly.
        assert_eq!(syscall(PRCTL, &[PR_SET_DUMPABLE, 0]), 0);
        let path = own.str("/proc/self/uid_map");
        let map_fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_WRONLY, 0]);
        if map_fd >= 0 {
            close(map_fd as usize);
        }
        // A non-dumpable uid_map must reject the write open.
        assert_eq!(map_fd, -EACCES);
        // Opt in only in this child, without bypassing the proc DAC rules.
        assert_eq!(syscall(PRCTL, &[PR_SET_DUMPABLE, 1]), 0);
        enter_mapped_user_namespace(&mut own, b"0 1000 1\n");
        for fd in [pipe.read, fifo_fd] {
            // Namespace UID 0 denotes global UID 1000, not global UID 0.
            assert_eq!(fchown(fd, 0, NONE), 0);
            assert_eq!(fchown(fd, 1, NONE), -EINVAL);
        }
        0
    });
    assert!(child >= 0);
    wait_for_success(m, child);
    let pipe_stat = m.room::<u8>(STAT_SIZE);
    let fifo_stat = m.room::<u8>(STAT_SIZE);
    assert_eq!(fstat(pipe.read, pipe_stat), 0);
    assert_eq!(stat(fifo.path, fifo_stat), 0);
    assert_eq!(u32_at(pipe_stat, ST_UID), 1000);
    assert_eq!(u32_at(fifo_stat, ST_UID), 1000);
    close(fifo_fd);
    fifo.remove();
    pipe.close();
}

pub fn main() {
    let mut m = User::new(0x10000);
    faulting_descriptor_pair_does_not_publish_or_leak_descriptors(&mut m);
    anonymous_pipe_initial_attributes_and_shared_chown(&mut m);
    capacity_does_not_become_file_size(&mut m);
    proc_fd_utimes_updates_anonymous_pipe(&mut m);
    named_fifo_fd_attributes_use_persistent_inode(&mut m);
    unprivileged_process_cannot_take_another_owners_pipe(&mut m);
    fsuid_not_real_uid_controls_pipe_ownership(&mut m);
    non_owner_cannot_clear_setuid_via_noop_chown(&mut m);
    chmod_clears_setgid_outside_owning_group(&mut m);
    root_without_cap_chown_cannot_take_pipe_ownership(&mut m);
    chown_mode_update_checks_requested_group_for_setgid(&mut m);
    non_owner_cannot_set_explicit_times(&mut m);
    ownership_transfer_revokes_fd_attribute_writes(&mut m);
    unmapped_inode_cannot_be_changed_with_userns_capabilities(&mut m);
    user_namespace_chown_target_uses_mapped_global_id(&mut m);
    exit_group(0)
}
