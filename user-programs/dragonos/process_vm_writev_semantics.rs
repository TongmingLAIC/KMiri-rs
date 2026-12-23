//! DragonOS, `process_vm_writev_semantics.cc`: `process_vm_readv` and
//! `process_vm_writev`: which of the flags, the two iovec arrays and the pid is
//! checked first, the exact progress that a page hole leaves, the one cursor
//! over 1024 iovecs, and the write into anonymous and file mappings.
#![forbid(unsafe_code)]

use kmiri_user::*;

const PROCESS_VM_READV: usize = 310;
const PROCESS_VM_WRITEV: usize = 311;
const GETPID: usize = 39;
const MMAP: usize = 9;
const MUNMAP: usize = 11;
const MSYNC: usize = 26;
const OPENAT: usize = 257;
const FTRUNCATE: usize = 77;
const PREAD64: usize = 17;
const PWRITE64: usize = 18;
const CLOSE: usize = 3;
const UNLINK: usize = 87;

const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_SHARED: usize = 1;
const MAP_PRIVATE: usize = 2;
const MAP_ANONYMOUS: usize = 0x20;
const MS_SYNC: usize = 4;

const EFAULT: isize = 14;
const EINVAL: isize = 22;

const PAGE: usize = 0x1000;
const IOVEC_BASE: usize = 0;
const IOVEC_LEN: usize = 8;
const IOVEC_SIZE: usize = 16;
const MAX_RW_COUNT: usize = 0x7fff_f000;
const SSIZE_MAX_PLUS_ONE: usize = usize::MAX / 2 + 1;

/// One `iovec` at `at`, in user memory.
fn set_iov(at: UPtr<u8>, base: usize, len: usize) {
    at.field::<usize>(IOVEC_BASE).store(base);
    at.field::<usize>(IOVEC_LEN).store(len);
}

/// `memcmp(a, b, len) == 0`.
fn same_bytes(a: UPtr<u8>, b: UPtr<u8>, len: usize) -> bool {
    (0..len).all(|i| a.at(i).load() == b.at(i).load())
}

/// `write_self`: `process_vm_writev` of `length` bytes from `source` into this
/// process at `destination`.
fn write_self(m: &mut User, destination: usize, source: UPtr<u8>, length: usize) -> isize {
    let local = m.room::<u8>(IOVEC_SIZE);
    set_iov(local, source.0, length);
    let remote = m.room::<u8>(IOVEC_SIZE);
    set_iov(remote, destination, length);
    let pid = syscall(GETPID, &[]) as usize;
    syscall(PROCESS_VM_WRITEV, &[pid, local.0, 1, remote.0, 1, 0])
}

/// `FlagsAreValidatedBeforeIovecPointers`.
fn flags_are_validated_before_iovec_pointers() {
    assert_eq!(syscall(PROCESS_VM_WRITEV, &[0, 1, 1, 1, 1, 1]), -EINVAL);
}

/// `InvalidLocalIovecPrecedesDeadPid`.
fn invalid_local_iovec_precedes_dead_pid(m: &mut User) {
    let byte = m.room::<u8>(1);
    let remote = m.room::<u8>(IOVEC_SIZE);
    set_iov(remote, byte.0, 1);
    assert_eq!(
        syscall(PROCESS_VM_READV, &[0, 1, 1, remote.0, 1, 0]),
        -EFAULT
    );
}

/// `IovecLengthMustFitSsizeBeforeAnyTransfer`.
fn iovec_length_must_fit_ssize_before_any_transfer(m: &mut User) {
    let byte = m.room::<u8>(1);
    let valid = m.room::<u8>(IOVEC_SIZE);
    set_iov(valid, byte.0, 1);
    let oversized = m.room::<u8>(IOVEC_SIZE);
    set_iov(oversized, byte.0, SSIZE_MAX_PLUS_ONE);

    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(PROCESS_VM_READV, &[pid, oversized.0, 1, valid.0, 1, 0]),
        -EINVAL
    );
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(PROCESS_VM_READV, &[pid, valid.0, 1, oversized.0, 1, 0]),
        -EINVAL
    );
}

/// `TruncatedLocalTailIsStillRangeValidated`.
fn truncated_local_tail_is_still_range_validated(m: &mut User) {
    let local = m.room::<u8>(2 * IOVEC_SIZE);
    set_iov(local, 0x10000, MAX_RW_COUNT);
    set_iov(local.at(IOVEC_SIZE), usize::MAX - 1, 2);
    let byte = m.room::<u8>(1);
    let remote = m.room::<u8>(IOVEC_SIZE);
    set_iov(remote, byte.0, 1);
    assert_eq!(
        syscall(PROCESS_VM_READV, &[0, local.0, 2, remote.0, 1, 0]),
        -EFAULT
    );
}

/// `EmptyLocalIteratorSkipsRemoteValidationAndPidLookup`.
fn empty_local_iterator_skips_remote_validation_and_pid_lookup(m: &mut User) {
    let byte = m.room::<u8>(1);
    let local = m.room::<u8>(IOVEC_SIZE);
    set_iov(local, byte.0, 0);
    assert_eq!(syscall(PROCESS_VM_WRITEV, &[0, local.0, 1, 1, 1025, 0]), 0);
}

/// `InvalidRemoteIovecPrecedesDeadPid`.
fn invalid_remote_iovec_precedes_dead_pid(m: &mut User) {
    let byte = m.room::<u8>(1);
    let local = m.room::<u8>(IOVEC_SIZE);
    set_iov(local, byte.0, 1);
    assert_eq!(
        syscall(PROCESS_VM_WRITEV, &[0, local.0, 1, 1, 1, 0]),
        -EFAULT
    );
}

/// `EmptyRemoteIteratorSkipsPidLookup`.
fn empty_remote_iterator_skips_pid_lookup(m: &mut User) {
    let byte = m.room::<u8>(1);
    let local = m.room::<u8>(IOVEC_SIZE);
    set_iov(local, byte.0, 1);
    let remote = m.room::<u8>(IOVEC_SIZE);
    set_iov(remote, 1, 0);
    assert_eq!(
        syscall(PROCESS_VM_READV, &[0, local.0, 1, remote.0, 1, 0]),
        0
    );
}

/// `ReadvUsesTheSharedIovecCursor`.
fn readv_uses_the_shared_iovec_cursor(m: &mut User) {
    let source = m.bytes(&[0x11, 0x22, 0x33, 0x44]);
    let first = m.room::<u8>(1);
    let second = m.room::<u8>(3);
    let local = m.room::<u8>(3 * IOVEC_SIZE);
    set_iov(local, first.0, 1);
    set_iov(local.at(IOVEC_SIZE), first.0, 0);
    set_iov(local.at(2 * IOVEC_SIZE), second.0, 3);
    let remote = m.room::<u8>(2 * IOVEC_SIZE);
    set_iov(remote, source.0, 2);
    set_iov(remote.at(IOVEC_SIZE), source.0 + 2, 2);

    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(PROCESS_VM_READV, &[pid, local.0, 3, remote.0, 2, 0]),
        4
    );
    assert_eq!(first.at(0).load(), source.at(0).load());
    assert!(same_bytes(second, source.at(1), 3));
}

/// `LocalAndRemotePageHolesReturnExactProgress`.
fn local_and_remote_page_holes_return_exact_progress(m: &mut User) {
    const OFFSET: usize = 37;
    const EXPECTED: usize = PAGE - OFFSET;

    let guarded = ok(syscall(
        MMAP,
        &[
            0,
            3 * PAGE,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    assert_eq!(syscall(MUNMAP, &[guarded + PAGE, PAGE]), 0);
    for i in 0..PAGE {
        UPtr::<u8>::new(guarded).at(i).store(0x4d);
    }

    let valid_source = m.room::<u8>(PAGE);
    for i in 0..PAGE {
        valid_source.at(i).store(0xa6);
    }
    let valid_target = m.room::<u8>(PAGE);
    let local = m.room::<u8>(IOVEC_SIZE);
    let remote = m.room::<u8>(IOVEC_SIZE);

    // A remote hole is consumed page-by-page by access_remote_vm().
    set_iov(local, valid_target.0, PAGE);
    set_iov(remote, guarded + OFFSET, PAGE);
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(PROCESS_VM_READV, &[pid, local.0, 1, remote.0, 1, 0]),
        EXPECTED as isize
    );
    assert!(same_bytes(
        valid_target,
        UPtr::<u8>::new(guarded + OFFSET),
        EXPECTED
    ));

    set_iov(local, valid_source.0, PAGE);
    set_iov(remote, guarded + OFFSET, PAGE);
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(PROCESS_VM_WRITEV, &[pid, local.0, 1, remote.0, 1, 0]),
        EXPECTED as isize
    );
    assert!(same_bytes(
        UPtr::<u8>::new(guarded + OFFSET),
        valid_source,
        EXPECTED
    ));

    // The local user-copy side must retain the bytes completed before the
    // following page faults, matching Linux iov_iter progress semantics.
    for i in 0..PAGE {
        UPtr::<u8>::new(guarded).at(i).store(0);
    }
    set_iov(local, guarded + OFFSET, PAGE);
    set_iov(remote, valid_source.0, PAGE);
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(PROCESS_VM_READV, &[pid, local.0, 1, remote.0, 1, 0]),
        EXPECTED as isize
    );
    assert!(same_bytes(
        UPtr::<u8>::new(guarded + OFFSET),
        valid_source,
        EXPECTED
    ));

    for i in 0..PAGE {
        UPtr::<u8>::new(guarded).at(i).store(0x7c);
    }
    for i in 0..PAGE {
        valid_target.at(i).store(0);
    }
    set_iov(local, guarded + OFFSET, PAGE);
    set_iov(remote, valid_target.0, PAGE);
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(PROCESS_VM_WRITEV, &[pid, local.0, 1, remote.0, 1, 0]),
        EXPECTED as isize
    );
    assert!(same_bytes(
        valid_target,
        UPtr::<u8>::new(guarded + OFFSET),
        EXPECTED
    ));

    // With no progress at all, either side's first-byte hole is EFAULT.
    let byte = m.room::<u8>(1);
    set_iov(local, byte.0, 1);
    set_iov(remote, guarded + PAGE, 1);
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(PROCESS_VM_READV, &[pid, local.0, 1, remote.0, 1, 0]),
        -EFAULT
    );
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(PROCESS_VM_WRITEV, &[pid, local.0, 1, remote.0, 1, 0]),
        -EFAULT
    );

    set_iov(local, guarded + PAGE, 1);
    set_iov(remote, byte.0, 1);
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(PROCESS_VM_READV, &[pid, local.0, 1, remote.0, 1, 0]),
        -EFAULT
    );
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(PROCESS_VM_WRITEV, &[pid, local.0, 1, remote.0, 1, 0]),
        -EFAULT
    );

    assert_eq!(syscall(MUNMAP, &[guarded, PAGE]), 0);
    assert_eq!(syscall(MUNMAP, &[guarded + 2 * PAGE, PAGE]), 0);
}

/// `MaximumIovecCountKeepsOneMonotonicCursor`.
fn maximum_iovec_count_keeps_one_monotonic_cursor(m: &mut User) {
    const IOV_COUNT: usize = 1024;
    const PAYLOAD: usize = IOV_COUNT / 2;

    let source = m.room::<u8>(PAYLOAD);
    let destination = m.room::<u8>(PAYLOAD);
    let local = m.room::<u8>(IOV_COUNT * IOVEC_SIZE);
    let remote = m.room::<u8>(IOV_COUNT * IOVEC_SIZE);

    for index in 0..PAYLOAD {
        source.at(index).store(((index * 37 + 11) & 0xff) as u8);
        set_iov(local.at(2 * index * IOVEC_SIZE), destination.0 + index, 1);
        set_iov(remote.at(2 * index * IOVEC_SIZE), source.0 + index, 1);
        // Invalid bases on empty elements prove the cursor skips them without
        // touching the described range.
        set_iov(local.at((2 * index + 1) * IOVEC_SIZE), 1, 0);
        set_iov(remote.at((2 * index + 1) * IOVEC_SIZE), 1, 0);
    }

    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(
            PROCESS_VM_READV,
            &[pid, local.0, IOV_COUNT, remote.0, IOV_COUNT, 0]
        ),
        PAYLOAD as isize
    );
    assert!(same_bytes(destination, source, PAYLOAD));

    for index in 0..PAYLOAD {
        destination.at(index).store(0);
    }
    for index in 0..PAYLOAD {
        set_iov(local.at(2 * index * IOVEC_SIZE), source.0 + index, 1);
        set_iov(remote.at(2 * index * IOVEC_SIZE), destination.0 + index, 1);
    }
    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(
            PROCESS_VM_WRITEV,
            &[pid, local.0, IOV_COUNT, remote.0, IOV_COUNT, 0]
        ),
        PAYLOAD as isize
    );
    assert!(same_bytes(destination, source, PAYLOAD));
}

/// `WritableAnonymousMappingIsUpdated`.
fn writable_anonymous_mapping_is_updated(m: &mut User) {
    let mapping = ok(syscall(
        MMAP,
        &[
            0,
            PAGE,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    let value = m.bytes(b"dragon\0");
    assert_eq!(write_self(m, mapping, value, 7), 7);
    assert!(same_bytes(UPtr::<u8>::new(mapping), value, 7));
    syscall(MUNMAP, &[mapping, PAGE]);
}

/// `ReadOnlyMappingReturnsEfault`.
fn read_only_mapping_returns_efault(m: &mut User) {
    let mapping = ok(syscall(
        MMAP,
        &[
            0,
            PAGE,
            PROT_READ,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    let value = m.value(0x5au8);
    assert_eq!(write_self(m, mapping, value, 1), -EFAULT);
    syscall(MUNMAP, &[mapping, PAGE]);
}

/// `PrivateFileWriteUsesCow`.
fn private_file_write_uses_cow(m: &mut User) {
    let path = m.str("/tmp/process_vm_cow_AAAAAA");
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_EXCL, 0o600],
    ));
    assert_eq!(syscall(FTRUNCATE, &[fd, PAGE]), 0);
    let original = m.value(0x31u8);
    assert_eq!(syscall(PWRITE64, &[fd, original.0, 1, 0]), 1);

    let mapping = ok(syscall(
        MMAP,
        &[0, PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, 0],
    ));
    let replacement = m.value(0x7bu8);
    assert_eq!(write_self(m, mapping, replacement, 1), 1);
    assert_eq!(UPtr::<u8>::new(mapping).load(), replacement.load());

    let backing = m.value(0u8);
    assert_eq!(syscall(PREAD64, &[fd, backing.0, 1, 0]), 1);
    assert_eq!(backing.load(), original.load());

    syscall(MUNMAP, &[mapping, PAGE]);
    syscall(CLOSE, &[fd]);
    syscall(UNLINK, &[path]);
}

/// `SharedFileWriteIsDirtyAndPartialCountIsExact`.
fn shared_file_write_is_dirty_and_partial_count_is_exact(m: &mut User) {
    let path = m.str("/tmp/process_vm_shared_AAAAAA");
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_EXCL, 0o600],
    ));
    assert_eq!(syscall(FTRUNCATE, &[fd, PAGE]), 0);

    let mapping = ok(syscall(
        MMAP,
        &[0, PAGE, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0],
    ));
    let values = m.bytes(&[0x41, 0x42]);
    let local = m.room::<u8>(IOVEC_SIZE);
    set_iov(local, values.0, 2);
    let remote = m.room::<u8>(2 * IOVEC_SIZE);
    set_iov(remote, mapping, 1);
    set_iov(remote.at(IOVEC_SIZE), 1, 1);

    let pid = syscall(GETPID, &[]) as usize;
    assert_eq!(
        syscall(PROCESS_VM_WRITEV, &[pid, local.0, 1, remote.0, 2, 0]),
        1
    );
    assert_eq!(syscall(MSYNC, &[mapping, PAGE, MS_SYNC]), 0);
    let backing = m.value(0u8);
    assert_eq!(syscall(PREAD64, &[fd, backing.0, 1, 0]), 1);
    assert_eq!(backing.load(), values.at(0).load());

    syscall(MUNMAP, &[mapping, PAGE]);
    syscall(CLOSE, &[fd]);
    syscall(UNLINK, &[path]);
}

pub fn main() {
    let mut m = User::new(0x10000);

    flags_are_validated_before_iovec_pointers();
    invalid_local_iovec_precedes_dead_pid(&mut m);
    iovec_length_must_fit_ssize_before_any_transfer(&mut m);
    truncated_local_tail_is_still_range_validated(&mut m);
    empty_local_iterator_skips_remote_validation_and_pid_lookup(&mut m);
    invalid_remote_iovec_precedes_dead_pid(&mut m);
    empty_remote_iterator_skips_pid_lookup(&mut m);
    readv_uses_the_shared_iovec_cursor(&mut m);
    local_and_remote_page_holes_return_exact_progress(&mut m);
    maximum_iovec_count_keeps_one_monotonic_cursor(&mut m);
    writable_anonymous_mapping_is_updated(&mut m);
    read_only_mapping_returns_efault(&mut m);
    private_file_write_uses_cow(&mut m);
    shared_file_write_is_dirty_and_partial_count_is_exact(&mut m);

    exit_group(0)
}
