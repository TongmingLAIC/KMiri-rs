//! DragonOS, `mmap_truncate_cow.cc`: what a private file mapping does when
//! its file is truncated: a truncate to zero invalidates the private COW page,
//! a partial truncate keeps its containing page and invalidates the next one,
//! and the child that reads the invalidated page dies by `SIGBUS`. Also the
//! anonymous COW page that survives its parent's unmap, a sparse protection
//! split that keeps its resident pages, `MADV_DONTNEED` across page tables and
//! the batch boundary, a child's anonymous COW page that does not inherit
//! `mlock`, three shared mappings of one file with `mlock`, a fork and
//! `mremap MREMAP_DONTUNMAP`, and a `MAP_FIXED` replacement that retires more
//! than four VMAs. From `mmap_truncate_cow.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const PREAD64: usize = 17;
const MREMAP: usize = 25;
const MADVISE: usize = 28;
const WAIT4: usize = 61;
const KILL: usize = 62;
const FTRUNCATE: usize = 77;
const UNLINK: usize = 87;
const SETPGID: usize = 109;
const MLOCK: usize = 149;
const MUNLOCK: usize = 150;
const CLOCK_GETTIME: usize = 228;
const CLOCK_NANOSLEEP: usize = 230;
const OPENAT: usize = 257;
const PIPE2: usize = 293;

// Signals.
const SIGBUS: i32 = 7;
const SIGKILL: usize = 9;

// `mmap`, `open`, `wait`, and errors.
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_SHARED: usize = 1;
const MAP_PRIVATE: usize = 2;
const MAP_FIXED: usize = 0x10;
const MAP_ANONYMOUS: usize = 0x20;
const MADV_DONTNEED: usize = 4;
const MREMAP_MAYMOVE: usize = 1;
const MREMAP_FIXED: usize = 2;
const MREMAP_DONTUNMAP: usize = 4;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const AT_FDCWD: isize = -100;
const WNOHANG: usize = 1;
const EINTR: isize = 4;
const ECHILD: isize = 10;
const EACCES: isize = 13;
const ESRCH: isize = 3;
const CLOCK_REALTIME: usize = 0;
const CLOCK_MONOTONIC: usize = 1;
const PAGE: usize = 4096;

/// The `g_mapping` of the C program: a global at a constant address, which the
/// child reads after the fork.
const GLOBALS: usize = 0x1000_0000;
const G_MAPPING: UPtr<usize> = UPtr::new(GLOBALS);

/// What `ReapWithin` reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoundedReap {
    Exited,
    Deadline,
    LostChild,
    Error,
}

fn wifexited(status: i32) -> bool {
    status & 0x7f == 0
}

fn wexitstatus(status: i32) -> i32 {
    (status >> 8) & 0xff
}

fn wifsignaled(status: i32) -> bool {
    (((status & 0x7f) + 1) as i8) >> 1 > 0
}

fn wtermsig(status: i32) -> i32 {
    status & 0x7f
}

/// The C `TempFile`: `mkstemp` with the fixed name `AAAAAA`, closed and
/// unlinked when it goes out of scope.
struct TempFile {
    fd: isize,
    path: Option<UPtr<u8>>,
}

impl TempFile {
    fn new(m: &mut User) -> Self {
        let path = m.str("/tmp/dunitest_mmap_truncate_cow_AAAAAA");
        let fd = syscall(
            OPENAT,
            &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_EXCL, 0o600],
        );
        TempFile {
            fd,
            path: if fd >= 0 { Some(UPtr::new(path)) } else { None },
        }
    }

    fn valid(&self) -> bool {
        self.fd >= 0
    }

    fn fd(&self) -> usize {
        self.fd as usize
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if self.fd >= 0 {
            syscall(CLOSE, &[self.fd as usize]);
        }
        if let Some(path) = self.path {
            syscall(UNLINK, &[path.0]);
        }
    }
}

/// `ReapWithin`: polls `waitpid(pid, status, WNOHANG)` until the child has
/// ended or `CLOCK_MONOTONIC` reaches the deadline, sleeping 1 ms in between.
fn reap_within(m: &mut User, pid: isize, status: UPtr<i32>, duration_ns: i64) -> BoundedReap {
    let now = m.value([0i64; 2]);
    if syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, now.0]) != 0 {
        return BoundedReap::Error;
    }
    let [sec, nsec] = now.load();
    let deadline = sec * 1_000_000_000 + nsec + duration_ns;
    let pause = m.value([0i64, 1_000_000i64]);
    loop {
        let result = syscall(WAIT4, &[pid as usize, status.0, WNOHANG, 0]);
        if result == pid {
            return BoundedReap::Exited;
        }
        if result < 0 && result != -EINTR {
            return if result == -ECHILD {
                BoundedReap::LostChild
            } else {
                BoundedReap::Error
            };
        }
        if syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, now.0]) != 0 {
            return BoundedReap::Error;
        }
        let [sec, nsec] = now.load();
        if sec * 1_000_000_000 + nsec >= deadline {
            return BoundedReap::Deadline;
        }
        syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, pause.0, 0]);
    }
}

/// `ReadMappedByte`: reads the first byte of `g_mapping`; after the truncate
/// this must raise `SIGBUS`.
fn read_mapped_byte() {
    let mapping = G_MAPPING.load();
    core::hint::black_box(UPtr::<u8>::new(mapping).load());
}

/// `ExpectChildDiesBySignal`: the child runs `body`; the parent waits for it
/// and checks that it died by `signal`.
fn expect_child_dies_by_signal(m: &mut User, signal: i32, body: fn()) {
    let tid = m.room::<u32>(1);
    let child = fork_tid(tid, move || {
        body();
        0
    });
    assert!(child >= 0);
    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
    let status = status.load();
    assert!(wifsignaled(status));
    assert_eq!(wtermsig(status), signal);
}

/// `PrivateCowPageIsInvalidatedAfterTruncateToZero`.
fn private_cow_page_is_invalidated_after_truncate_to_zero(m: &mut User) {
    let file = TempFile::new(m);
    assert!(file.valid());
    assert_eq!(syscall(FTRUNCATE, &[file.fd(), PAGE]), 0);

    let mapping = ok(syscall(
        MMAP,
        &[0, PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE, file.fd(), 0],
    ));
    for i in 0..PAGE {
        UPtr::<u8>::new(mapping + i).store(b'a');
    }
    assert_eq!(syscall(FTRUNCATE, &[file.fd(), 0]), 0);

    G_MAPPING.store(mapping);
    expect_child_dies_by_signal(m, SIGBUS, read_mapped_byte);

    assert_eq!(syscall(MUNMAP, &[mapping, PAGE]), 0);
    G_MAPPING.store(0);
}

/// `PartialPageTruncateKeepsContainingPageAndInvalidatesFollowingCowPage`.
fn partial_page_truncate_keeps_containing_page_and_invalidates_following_cow_page(m: &mut User) {
    let file = TempFile::new(m);
    assert!(file.valid());
    assert_eq!(syscall(FTRUNCATE, &[file.fd(), 2 * PAGE]), 0);

    let mapping = ok(syscall(
        MMAP,
        &[
            0,
            2 * PAGE,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE,
            file.fd(),
            0,
        ],
    ));
    for i in 0..2 * PAGE {
        UPtr::<u8>::new(mapping + i).store(b'b');
    }
    assert_eq!(syscall(FTRUNCATE, &[file.fd(), PAGE / 2]), 0);

    assert_eq!(UPtr::<u8>::new(mapping).load(), b'b');

    G_MAPPING.store(mapping + PAGE);
    expect_child_dies_by_signal(m, SIGBUS, read_mapped_byte);

    assert_eq!(syscall(MUNMAP, &[mapping, 2 * PAGE]), 0);
    G_MAPPING.store(0);
}

/// `LastPrivateFileCowMappingSurvivesParentUnmap`.
fn last_private_file_cow_mapping_survives_parent_unmap(m: &mut User) {
    let length = PAGE * 256;
    let file = TempFile::new(m);
    assert!(file.valid());
    assert_eq!(syscall(FTRUNCATE, &[file.fd(), length]), 0);
    let bytes = ok(syscall(
        MMAP,
        &[0, length, PROT_READ | PROT_WRITE, MAP_PRIVATE, file.fd(), 0],
    ));
    let mut offset = 0;
    while offset < length {
        UPtr::<u8>::new(bytes + offset).store(b'a');
        offset += PAGE;
    }
    let ready = m.room::<i32>(2);
    assert_eq!(syscall(PIPE2, &[ready.0, 0]), 0);
    let read_end = ready.at(0).load() as usize;
    let write_end = ready.at(1).load() as usize;
    let tid = m.room::<u32>(1);
    let child_memory = *m;
    let child = fork_tid(tid, move || {
        let mut m = child_memory;
        syscall(CLOSE, &[write_end]);
        let token = m.room::<u8>(1);
        if syscall(READ, &[read_end, token.0, 1]) != 1 {
            return 91;
        }
        syscall(CLOSE, &[read_end]);
        let mut offset = 0;
        while offset < length {
            if UPtr::<u8>::new(bytes + offset).load() != b'a' {
                return 92;
            }
            UPtr::<u8>::new(bytes + offset).store(b'b');
            if UPtr::<u8>::new(bytes + offset).load() != b'b' {
                return 93;
            }
            offset += PAGE;
        }
        if syscall(MUNMAP, &[bytes, length]) != 0 {
            return 94;
        }
        0
    });
    assert!(child >= 0);
    syscall(CLOSE, &[read_end]);
    assert_eq!(syscall(MUNMAP, &[bytes, length]), 0);
    let token = m.value(b'x');
    assert_eq!(syscall(WRITE, &[write_end, token.0, 1]), 1);
    syscall(CLOSE, &[write_end]);
    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
    let status = status.load();
    assert!(wifexited(status));
    assert_eq!(wexitstatus(status), 0);
    let byte = m.value(1u8);
    assert_eq!(syscall(PREAD64, &[file.fd(), byte.0, 1, 0]), 1);
    assert_eq!(byte.load(), 0);
}

/// `SparseProtectionSplitKeepsResidentSidePages`.
fn sparse_protection_split_keeps_resident_side_pages(_m: &mut User) {
    let stride = 3 * 1024 * 1024;
    let length = 2 * stride + PAGE;
    let mapping = ok(syscall(
        MMAP,
        &[
            0,
            length,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    let bytes = UPtr::<u8>::new(mapping);
    bytes.store(b'L');
    bytes.at(2 * stride).store(b'R');
    assert_eq!(syscall(MPROTECT, &[mapping, length, PROT_NONE]), 0);
    assert_eq!(
        syscall(MPROTECT, &[mapping + stride, PAGE, PROT_READ | PROT_WRITE]),
        0
    );
    bytes.at(stride).store(b'M');

    assert_eq!(syscall(MPROTECT, &[mapping, PAGE, PROT_READ]), 0);
    assert_eq!(
        syscall(MPROTECT, &[mapping + 2 * stride, PAGE, PROT_READ]),
        0
    );
    assert_eq!(bytes.load(), b'L');
    assert_eq!(bytes.at(stride).load(), b'M');
    assert_eq!(bytes.at(2 * stride).load(), b'R');
    syscall(MUNMAP, &[mapping, length]);
}

/// `DiscardSparsePagesAcrossPageTablesAndBatchBoundary`.
fn discard_sparse_pages_across_page_tables_and_batch_boundary(_m: &mut User) {
    let far = 4 * 1024 * 1024;
    for count in [32usize, 33usize] {
        let length = far + 2 * PAGE;
        let mapping = ok(syscall(
            MMAP,
            &[
                0,
                length,
                PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANONYMOUS,
                usize::MAX,
                0,
            ],
        ));
        let bytes = UPtr::<u8>::new(mapping);
        for i in 0..count - 1 {
            bytes.at(i * PAGE).store(b'a');
        }
        bytes.at(far).store(b'b');
        bytes.at(far + PAGE).store(b'c');
        assert_eq!(syscall(MADVISE, &[mapping, far + PAGE, MADV_DONTNEED]), 0);
        for i in 0..count - 1 {
            assert_eq!(bytes.at(i * PAGE).load(), 0);
        }
        assert_eq!(bytes.at(far).load(), 0);
        assert_eq!(bytes.at(far + PAGE).load(), b'c');
        assert_eq!(syscall(MUNMAP, &[mapping, length]), 0);
    }
}

/// `AnonymousChildCowDoesNotInheritParentMlock`.
fn anonymous_child_cow_does_not_inherit_parent_mlock(m: &mut User) {
    let length = PAGE * 4;
    let bytes = ok(syscall(
        MMAP,
        &[
            0,
            length,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    assert_eq!(syscall(MLOCK, &[bytes, length]), 0);
    UPtr::<u8>::new(bytes).store(b'p');
    let tid = m.room::<u32>(1);
    let child = fork_tid(tid, move || {
        if UPtr::<u8>::new(bytes).load() != b'p' {
            return 95;
        }
        let mut offset = 0;
        while offset < length {
            UPtr::<u8>::new(bytes + offset).store(b'c');
            offset += PAGE;
        }
        if syscall(MUNMAP, &[bytes, length]) != 0 {
            return 96;
        }
        0
    });
    assert!(child >= 0);
    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
    let status = status.load();
    assert!(wifexited(status));
    assert_eq!(wexitstatus(status), 0);
    assert_eq!(UPtr::<u8>::new(bytes).load(), b'p');
    assert_eq!(syscall(MUNLOCK, &[bytes, length]), 0);
    assert_eq!(syscall(MUNMAP, &[bytes, length]), 0);
}

/// The worker of `SharedManyMappingsSplitMlockForkAndDontUnmap`: three shared
/// mappings of one file, `mlock`, `mprotect`, a fork, and `mremap` with
/// `MREMAP_DONTUNMAP`.
fn shared_many_mappings_regression(m: &mut User) -> usize {
    if syscall(SETPGID, &[0, 0]) != 0 {
        return 101;
    }
    let length = 3 * PAGE;
    let file = TempFile::new(m);
    if !file.valid() || syscall(FTRUNCATE, &[file.fd(), length]) != 0 {
        return 102;
    }
    let mut maps = [0usize; 3];
    for mapping in &mut maps {
        let mapped = syscall(
            MMAP,
            &[0, length, PROT_READ | PROT_WRITE, MAP_SHARED, file.fd(), 0],
        );
        if mapped < 0 {
            return 103;
        }
        *mapping = mapped as usize;
    }
    for page in 0..3usize {
        let letter = b'a' + page as u8;
        UPtr::<u8>::new(maps[0] + page * PAGE).store(letter);
        for alias in 1..3usize {
            if UPtr::<u8>::new(maps[alias] + page * PAGE).load() != letter {
                return 104;
            }
        }
    }
    for &mapping in &maps {
        if syscall(MLOCK, &[mapping, length]) != 0 {
            return 105;
        }
    }
    if syscall(MPROTECT, &[maps[0] + PAGE, PAGE, PROT_READ]) != 0 {
        return 106;
    }
    if syscall(MPROTECT, &[maps[1] + PAGE, PAGE, PROT_READ]) != 0 {
        return 107;
    }
    if syscall(MUNLOCK, &[maps[2] + PAGE, PAGE]) != 0 {
        return 108;
    }

    let tid = m.room::<u32>(1);
    let child = fork_tid(tid, move || {
        UPtr::<u8>::new(maps[2] + 2 * PAGE).store(b'f');
        if UPtr::<u8>::new(maps[0] + 2 * PAGE).load() == b'f'
            && UPtr::<u8>::new(maps[1] + 2 * PAGE).load() == b'f'
        {
            0
        } else {
            110
        }
    });
    if child < 0 {
        return 109;
    }
    let status = m.value(0i32);
    let child_result = reap_within(m, child, status, 2_000_000_000);
    if child_result != BoundedReap::Exited {
        if child_result == BoundedReap::LostChild {
            return 111;
        }
        syscall(KILL, &[child as usize, SIGKILL]);
        reap_within(m, child, status, 2_000_000_000);
        return 111;
    }
    if !wifexited(status.load())
        || wexitstatus(status.load()) != 0
        || UPtr::<u8>::new(maps[0] + 2 * PAGE).load() != b'f'
    {
        return 112;
    }

    let moved = syscall(
        MREMAP,
        &[maps[2], PAGE, PAGE, MREMAP_MAYMOVE | MREMAP_DONTUNMAP, 0],
    );
    if moved < 0 || moved as usize == maps[2] || UPtr::<u8>::new(moved as usize).load() != b'a' {
        return 113;
    }
    let moved = moved as usize;
    UPtr::<u8>::new(moved).store(b'z');
    if UPtr::<u8>::new(maps[0]).load() != b'z'
        || UPtr::<u8>::new(maps[1]).load() != b'z'
        || UPtr::<u8>::new(maps[2]).load() != b'z'
    {
        return 114;
    }
    if syscall(MUNMAP, &[moved, PAGE]) != 0 {
        return 115;
    }
    for &mapping in &maps {
        if syscall(MUNLOCK, &[mapping, length]) != 0 || syscall(MUNMAP, &[mapping, length]) != 0 {
            return 116;
        }
    }
    0
}

/// `SharedManyMappingsSplitMlockForkAndDontUnmap`.
fn shared_many_mappings_split_mlock_fork_and_dont_unmap(m: &mut User) {
    let tid = m.room::<u32>(1);
    let worker_memory = *m;
    let worker = fork_tid(tid, move || {
        let mut m = worker_memory;
        shared_many_mappings_regression(&mut m)
    });
    assert!(worker >= 0);
    let group_result = syscall(SETPGID, &[worker as usize, worker as usize]);
    let group_ready = group_result == 0 || group_result == -EACCES || group_result == -ESRCH;
    let start = m.value([0i64; 2]);
    let have_clock = syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, start.0]) == 0;
    let [sec, nsec] = start.load();
    let deadline = sec * 1_000_000_000 + nsec + 8_000_000_000;
    let status = m.value(0i32);
    let mut reaped = false;
    let mut lost_child = false;
    let mut timed_out = !have_clock || !group_ready;
    let now = m.value([0i64; 2]);
    let pause = m.value([0i64, 1_000_000i64]);
    while !timed_out {
        let result = syscall(WAIT4, &[worker as usize, status.0, WNOHANG, 0]);
        if result == worker {
            reaped = true;
            break;
        }
        if result < 0 && result != -EINTR {
            lost_child = result == -ECHILD;
            timed_out = true;
            break;
        }
        if syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, now.0]) != 0 {
            timed_out = true;
            break;
        }
        let [sec, nsec] = now.load();
        if sec * 1_000_000_000 + nsec >= deadline {
            timed_out = true;
            break;
        }
        syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, pause.0, 0]);
    }
    if !reaped && !lost_child {
        if group_ready {
            syscall(KILL, &[(-worker) as usize, SIGKILL]);
        }
        syscall(KILL, &[worker as usize, SIGKILL]);
        reaped = reap_within(m, worker, status, 2_000_000_000) == BoundedReap::Exited;
    }
    assert!(have_clock);
    assert!(group_ready);
    assert!(!timed_out);
    assert!(reaped);
    let status = status.load();
    assert!(wifexited(status));
    assert_eq!(wexitstatus(status), 0);
}

/// The worker of `FixedReplacementRetiresMoreThanFourVmas`.
fn fixed_replacement_regression(m: &mut User) -> usize {
    let file = TempFile::new(m);
    if !file.valid() {
        return 1;
    }
    let page = PAGE;
    const COUNT: usize = 12;
    if syscall(FTRUNCATE, &[file.fd(), page * COUNT]) != 0 {
        return 2;
    }
    let target = syscall(
        MMAP,
        &[
            0,
            page * COUNT,
            PROT_NONE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    );
    if target < 0 {
        return 3;
    }
    let target = target as usize;
    for operation in 0..2 {
        for index in 0..COUNT {
            let protection = if index & 1 != 0 {
                PROT_READ | PROT_WRITE
            } else {
                PROT_READ
            };
            let mapped = syscall(
                MMAP,
                &[
                    target + page * index,
                    page,
                    protection,
                    MAP_SHARED | MAP_FIXED,
                    file.fd(),
                    page * index,
                ],
            );
            if mapped != (target + page * index) as isize {
                return 4;
            }
            core::hint::black_box(UPtr::<u8>::new(mapped as usize).load());
        }
        if operation == 0 {
            let replaced = syscall(
                MMAP,
                &[
                    target,
                    page * COUNT,
                    PROT_READ | PROT_WRITE,
                    MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED,
                    usize::MAX,
                    0,
                ],
            );
            if replaced != target as isize {
                return 5;
            }
        } else {
            let source = syscall(
                MMAP,
                &[
                    0,
                    page,
                    PROT_READ | PROT_WRITE,
                    MAP_PRIVATE | MAP_ANONYMOUS,
                    usize::MAX,
                    0,
                ],
            );
            if source < 0 {
                return 6;
            }
            UPtr::<u8>::new(source as usize).store(b'R');
            let moved = syscall(
                MREMAP,
                &[
                    source as usize,
                    page,
                    page * COUNT,
                    MREMAP_MAYMOVE | MREMAP_FIXED,
                    target,
                ],
            );
            if moved != target as isize {
                return 7;
            }
            if UPtr::<u8>::new(target).load() != b'R' {
                return 8;
            }
        }
        UPtr::<u8>::new(target + page * COUNT - 1).store(b'T');
        if UPtr::<u8>::new(target + page * COUNT - 1).load() != b'T' {
            return 9;
        }
    }
    if syscall(MUNMAP, &[target, page * COUNT]) == 0 {
        0
    } else {
        10
    }
}

/// `FixedReplacementRetiresMoreThanFourVmas`.
fn fixed_replacement_retires_more_than_four_vmas(m: &mut User) {
    let tid = m.room::<u32>(1);
    let worker_memory = *m;
    let worker = fork_tid(tid, move || {
        let mut m = worker_memory;
        fixed_replacement_regression(&mut m)
    });
    assert!(worker >= 0);
    let status = m.value(0i32);
    let result = reap_within(m, worker, status, 8_000_000_000);
    if result != BoundedReap::Exited && result != BoundedReap::LostChild {
        syscall(KILL, &[worker as usize, SIGKILL]);
        assert_eq!(
            reap_within(m, worker, status, 2_000_000_000),
            BoundedReap::Exited
        );
    }
    assert_eq!(result, BoundedReap::Exited);
    let status = status.load();
    assert!(wifexited(status));
    assert_eq!(wexitstatus(status), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    User::fixed(GLOBALS, 0x1000);

    // PrivateCowPageIsInvalidatedAfterTruncateToZero
    private_cow_page_is_invalidated_after_truncate_to_zero(&mut m);
    // PartialPageTruncateKeepsContainingPageAndInvalidatesFollowingCowPage
    partial_page_truncate_keeps_containing_page_and_invalidates_following_cow_page(&mut m);
    // LastPrivateFileCowMappingSurvivesParentUnmap
    last_private_file_cow_mapping_survives_parent_unmap(&mut m);
    // SparseProtectionSplitKeepsResidentSidePages
    sparse_protection_split_keeps_resident_side_pages(&mut m);
    // DiscardSparsePagesAcrossPageTablesAndBatchBoundary
    discard_sparse_pages_across_page_tables_and_batch_boundary(&mut m);
    // AnonymousChildCowDoesNotInheritParentMlock
    anonymous_child_cow_does_not_inherit_parent_mlock(&mut m);
    // SharedManyMappingsSplitMlockForkAndDontUnmap
    shared_many_mappings_split_mlock_fork_and_dont_unmap(&mut m);
    // FixedReplacementRetiresMoreThanFourVmas
    fixed_replacement_retires_more_than_four_vmas(&mut m);

    exit_group(0)
}
