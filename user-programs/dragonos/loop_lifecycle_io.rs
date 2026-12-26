//! DragonOS: the lifecycle of a loop device as a block device. An unbound one
//! answers EOF through `read`, `pread`, `readv` and `preadv`, with a `NULL` or
//! `PROT_NONE` payload and at any offset, before it looks at the payload or at
//! alignment; a clear that has to wait for another opener sets `AUTOCLEAR` and
//! keeps the mapping until the last description closes; a rebind of the same
//! description publishes the new capacity and data; an `O_DIRECT` description
//! gets EOF before its alignment checks; a bound device whose size limit of 1
//! byte leaves a capacity of zero is EOF without becoming unbound; and the
//! writes and syncs of an unbound device keep their own boundaries.
//! From `loop_lifecycle_io.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// The system calls of the test, by number.
const OPENAT: usize = 257;
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const READ: usize = 0;
const WRITE: usize = 1;
const MMAP: usize = 9;
const MUNMAP: usize = 11;
const PREAD64: usize = 17;
const PWRITE64: usize = 18;
const READV: usize = 19;
const WRITEV: usize = 20;
const CLOCK_NANOSLEEP: usize = 230;
const FSYNC: usize = 74;
const FDATASYNC: usize = 75;
const FTRUNCATE: usize = 77;
const UNLINK: usize = 87;
const PREADV: usize = 295;
const PWRITEV: usize = 296;
const IOCTL: usize = 16;

// The flags of `open`, `mmap` and `lseek`, and the errors of the test.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_DIRECT: usize = 0x4000;
const O_CLOEXEC: usize = 0x80000;
const MODE_0600: usize = 0o600;
const PROT_NONE: usize = 0;
const MAP_PRIVATE: usize = 2;
const MAP_ANONYMOUS: usize = 0x20;
const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;
const ENXIO: isize = 6;
const EINVAL: isize = 22;
const ENOSPC: isize = 28;

// The ioctls of the loop driver and of a block device.
const LOOP_SET_FD: usize = 0x4C00;
const LOOP_CLR_FD: usize = 0x4C01;
const LOOP_SET_STATUS64: usize = 0x4C04;
const LOOP_GET_STATUS64: usize = 0x4C05;
const LOOP_CTL_GET_FREE: usize = 0x4C82;
const BLKGETSIZE64: usize = 0x8008_1272;

// `struct loop_info64`: its size, and the offsets of the fields that the test
// writes and reads.
const INFO_SIZE: usize = 232;
const INFO_SIZELIMIT: usize = 32;
const INFO_FLAGS: usize = 52;

/// `LO_FLAGS_AUTOCLEAR`.
const LO_FLAGS_AUTOCLEAR: usize = 4;

/// `kCapacity` of the fixture.
const CAPACITY: usize = 4096;

/// `sysconf(_SC_PAGESIZE)`, the length of every `Mapping`.
const PAGE: usize = 4096;

/// The backing file of `SetUp`, with the fixed name `AAAAAA`.
const TMP: &str = "/tmp/loop_lifecycle_AAAAAA";

/// `Entry`: the four ways in which the test reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Read,
    Pread,
    Readv,
    Preadv,
}

/// `/dev/loop` with the minor that `LOOP_CTL_GET_FREE` gave.
fn loop_path(m: &mut User, minor: usize) -> UPtr<u8> {
    let path = m.room::<u8>(32);
    let len = put_text(path, format_args!("/dev/loop{minor}"));
    path.at(len).store(0);
    path
}

/// A zeroed `loop_info64`, as `loop_info64 status {}` makes one.
fn zeroed_info(m: &mut User) -> UPtr<u8> {
    let status = m.room::<u8>(INFO_SIZE);
    status.put(&[0u8; INFO_SIZE]);
    status
}

/// `usleep(microseconds)`, which the C library makes with `clock_nanosleep`
/// (on `CLOCK_REALTIME`, 0); `request` is room for its `timespec`.
fn usleep(request: UPtr<[i64; 2]>, microseconds: usize) {
    request.store([0, (microseconds * 1000) as i64]);
    syscall(CLOCK_NANOSLEEP, &[0, 0, request.0, 0]);
}

/// A buffer of `len` bytes, aligned to `align`, in user memory.
fn aligned(m: &mut User, len: usize, align: usize) -> UPtr<u8> {
    let raw = m.room::<u8>(len + align);
    UPtr::new(raw.0.next_multiple_of(align))
}

/// `Receive`: one read through `entry`, of `size` bytes at `address`, with the
/// two-vector array that `readv` and `preadv` always have accessible.
fn receive(
    vectors: UPtr<[usize; 4]>,
    fd: usize,
    entry: Entry,
    address: usize,
    size: usize,
    offset: usize,
) -> isize {
    vectors.store([0, 0, address, size]);
    match entry {
        Entry::Read => syscall(READ, &[fd, address, size]),
        Entry::Pread => syscall(PREAD64, &[fd, address, size, offset]),
        Entry::Readv => syscall(READV, &[fd, vectors.0, 2]),
        Entry::Preadv => syscall(PREADV, &[fd, vectors.0, 2, offset]),
    }
}

/// `ExpectByte`: one byte at `offset`, read with `pread`.
fn expect_byte(m: &mut User, fd: usize, offset: usize, expected: u8) {
    let byte = m.value(b'!');
    let result = syscall(PREAD64, &[fd, byte.0, 1, offset]);
    assert_eq!(result, 1, "errno={}", -result);
    assert_eq!(byte.load(), expected);
}

/// `EofMatrix`: every entry, size, payload and offset reads EOF, and leaves the
/// payload and the file position as they were.
fn eof_matrix(m: &mut User, fd: usize) {
    let unavailable = ok(syscall(
        MMAP,
        &[
            0,
            PAGE,
            PROT_NONE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    let output = m.room::<u8>(CAPACITY);
    let vectors = m.room::<[usize; 4]>(1);
    for entry in [Entry::Read, Entry::Pread, Entry::Readv, Entry::Preadv] {
        for size in [0usize, 1, CAPACITY] {
            for address in [output.0, 0, unavailable] {
                for offset in [0usize, 137, 2 * CAPACITY] {
                    let sequential = entry == Entry::Read || entry == Entry::Readv;
                    if sequential && offset != 0 {
                        continue;
                    }
                    output.put(&[b'!'; CAPACITY]);
                    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_SET]), 0);
                    let result = receive(vectors, fd, entry, address, size, offset);
                    assert_eq!(result, 0, "errno={}", -result);
                    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), 0);
                    assert_eq!(output.at(0).load(), b'!');
                    assert_eq!(output.at(CAPACITY - 1).load(), b'!');
                }
            }
        }
    }
    syscall(MUNMAP, &[unavailable, PAGE]);
}

/// `SetUp` and `TearDown` of `LoopLifecycleIo`: the backing file, the loop
/// device and its path. `device` is -1 while the device is closed, as `Fd`.
struct Fixture {
    backing: usize,
    backing_path: UPtr<u8>,
    path: UPtr<u8>,
    device: isize,
}

impl Fixture {
    /// `SetUp`.
    fn new(m: &mut User) -> Self {
        let backing_path = UPtr::<u8>::new(m.str(TMP));
        let backing = ok(syscall(
            OPENAT,
            &[
                AT_FDCWD as usize,
                backing_path.0,
                O_RDWR | O_CREAT | O_EXCL,
                MODE_0600,
            ],
        ));
        let result = syscall(FTRUNCATE, &[backing, CAPACITY]);
        assert_eq!(result, 0, "errno={}", -result);
        let data = m.room::<u8>(CAPACITY);
        for i in 0..CAPACITY {
            data.at(i).store(b'a');
        }
        let result = syscall(PWRITE64, &[backing, data.0, CAPACITY, 0]);
        assert_eq!(result, CAPACITY as isize, "errno={}", -result);
        let result = syscall(FSYNC, &[backing]);
        assert_eq!(result, 0, "errno={}", -result);
        let control = ok(syscall(
            OPENAT,
            &[
                AT_FDCWD as usize,
                m.str("/dev/loop-control"),
                O_RDWR | O_CLOEXEC,
                0,
            ],
        ));
        let minor = syscall(IOCTL, &[control, LOOP_CTL_GET_FREE, 0]);
        assert!(minor >= 0, "errno={}", -minor);
        let path = loop_path(m, minor as usize);
        let device = ok(syscall(
            OPENAT,
            &[AT_FDCWD as usize, path.0, O_RDWR | O_CLOEXEC, 0],
        ));
        syscall(CLOSE, &[control]);
        Fixture {
            backing,
            backing_path,
            path,
            device: device as isize,
        }
    }

    /// `Bind`.
    fn bind(&self) {
        let result = syscall(IOCTL, &[self.device as usize, LOOP_SET_FD, self.backing]);
        assert_eq!(result, 0, "errno={}", -result);
    }

    /// `Capacity`.
    fn capacity(&self, m: &mut User, expected: u64) {
        let bytes = m.value(u64::MAX);
        let result = syscall(IOCTL, &[self.device as usize, BLKGETSIZE64, bytes.0]);
        assert_eq!(result, 0, "errno={}", -result);
        assert_eq!(bytes.load(), expected);
    }

    /// `ExpectUnbound`.
    fn expect_unbound(&self, m: &mut User) {
        self.capacity(m, 0);
        let status = zeroed_info(m);
        let result = syscall(IOCTL, &[self.device as usize, LOOP_GET_STATUS64, status.0]);
        assert_eq!(result, -ENXIO, "errno={}", -result);
    }

    /// `ClearAndWait`.
    fn clear_and_wait(&self, m: &mut User) {
        // Every round uses the same memory: the rounds are many.
        let status = m.room::<u8>(INFO_SIZE);
        let request = m.room::<[i64; 2]>(1);
        for _attempt in 0..2000 {
            let cleared = syscall(IOCTL, &[self.device as usize, LOOP_CLR_FD, 0]);
            assert!(cleared == 0 || cleared == -ENXIO, "errno={}", -cleared);
            status.put(&[0u8; INFO_SIZE]);
            let result = syscall(IOCTL, &[self.device as usize, LOOP_GET_STATUS64, status.0]);
            if result == -ENXIO {
                return;
            }
            assert_eq!(result, 0, "errno={}", -result);
            assert_ne!(
                status.field::<u32>(INFO_FLAGS).load() & LO_FLAGS_AUTOCLEAR as u32,
                0
            );
            usleep(request, 1000);
        }
        panic!("explicit clear did not finish after transient openers left");
    }

    /// `ReopenAfterLastClose`.
    fn reopen_after_last_close(&mut self, m: &mut User) {
        // Every round uses the same memory: the rounds are many.
        let status = m.room::<u8>(INFO_SIZE);
        let request = m.room::<[i64; 2]>(1);
        for _attempt in 0..2000 {
            let opened = syscall(
                OPENAT,
                &[AT_FDCWD as usize, self.path.0, O_RDWR | O_CLOEXEC, 0],
            );
            if self.device >= 0 {
                syscall(CLOSE, &[self.device as usize]);
            }
            self.device = opened;
            assert!(self.device >= 0, "errno={}", -self.device);
            status.put(&[0u8; INFO_SIZE]);
            let result = syscall(IOCTL, &[self.device as usize, LOOP_GET_STATUS64, status.0]);
            if result == -ENXIO {
                return;
            }
            assert_eq!(result, 0, "errno={}", -result);
            syscall(CLOSE, &[self.device as usize]);
            self.device = -1;
            usleep(request, 1000);
        }
        panic!("AUTOCLEAR did not complete after the last opener closed");
    }
}

impl Drop for Fixture {
    /// `TearDown`.
    fn drop(&mut self) {
        if self.device >= 0 {
            let result = syscall(IOCTL, &[self.device as usize, LOOP_CLR_FD, 0]);
            assert!(result == 0 || result == -ENXIO, "errno={}", -result);
            syscall(CLOSE, &[self.device as usize]);
        }
        syscall(CLOSE, &[self.backing]);
        let result = syscall(UNLINK, &[self.backing_path.0]);
        assert_eq!(result, 0, "errno={}", -result);
    }
}

/// `LoopLifecycleIo.NeverBoundReadsAreEofAcrossAllEntriesAndPayloads`.
fn never_bound_reads_are_eof_across_all_entries_and_payloads(m: &mut User) {
    let f = Fixture::new(m);
    f.expect_unbound(m);
    eof_matrix(m, f.device as usize);
}

/// `LoopLifecycleIo.ExplicitClearMakesExistingDescriptionReadEof`.
fn explicit_clear_makes_existing_description_read_eof(m: &mut User) {
    let f = Fixture::new(m);
    f.bind();
    f.capacity(m, CAPACITY as u64);
    expect_byte(m, f.device as usize, 0, b'a');
    f.clear_and_wait(m);
    f.expect_unbound(m);
    eof_matrix(m, f.device as usize);
}

/// `LoopLifecycleIo.BusyClearRetainsMappingUntilTheLastOpenerCloses`.
fn busy_clear_retains_mapping_until_the_last_opener_closes(m: &mut User) {
    let mut f = Fixture::new(m);
    f.bind();
    let second = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, f.path.0, O_RDWR | O_CLOEXEC, 0],
    ));
    let result = syscall(IOCTL, &[f.device as usize, LOOP_CLR_FD, 0]);
    assert_eq!(result, 0, "errno={}", -result);
    let status = zeroed_info(m);
    let result = syscall(IOCTL, &[f.device as usize, LOOP_GET_STATUS64, status.0]);
    assert_eq!(result, 0, "errno={}", -result);
    assert_ne!(
        status.field::<u32>(INFO_FLAGS).load() & LO_FLAGS_AUTOCLEAR as u32,
        0
    );
    f.capacity(m, CAPACITY as u64);
    expect_byte(m, second, 0, b'a');
    syscall(CLOSE, &[second]);
    expect_byte(m, f.device as usize, 0, b'a');
    syscall(CLOSE, &[f.device as usize]);
    f.device = -1;
    f.reopen_after_last_close(m);
    f.expect_unbound(m);
    eof_matrix(m, f.device as usize);
}

/// `LoopLifecycleIo.ExplicitAutoclearAlsoWaitsForLastOpenDescription`.
fn explicit_autoclear_also_waits_for_last_open_description(m: &mut User) {
    let mut f = Fixture::new(m);
    f.bind();
    let second = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, f.path.0, O_RDWR | O_CLOEXEC, 0],
    ));
    let status = zeroed_info(m);
    status
        .field::<u32>(INFO_FLAGS)
        .store(LO_FLAGS_AUTOCLEAR as u32);
    let result = syscall(IOCTL, &[f.device as usize, LOOP_SET_STATUS64, status.0]);
    assert_eq!(result, 0, "errno={}", -result);
    syscall(CLOSE, &[f.device as usize]);
    f.device = -1;
    expect_byte(m, second, 0, b'a');
    syscall(CLOSE, &[second]);
    f.reopen_after_last_close(m);
    f.expect_unbound(m);
    eof_matrix(m, f.device as usize);
}

/// `LoopLifecycleIo.RebindingTheSameDescriptionPublishesTheNewCapacityAndData`.
fn rebinding_the_same_description_publishes_the_new_capacity_and_data(m: &mut User) {
    let f = Fixture::new(m);
    f.bind();
    f.clear_and_wait(m);
    f.expect_unbound(m);
    let result = syscall(FTRUNCATE, &[f.backing, 2 * CAPACITY]);
    assert_eq!(result, 0, "errno={}", -result);
    let byte = m.value(b'b');
    let result = syscall(PWRITE64, &[f.backing, byte.0, 1, CAPACITY]);
    assert_eq!(result, 1, "errno={}", -result);
    let result = syscall(FSYNC, &[f.backing]);
    assert_eq!(result, 0, "errno={}", -result);
    f.bind();
    f.capacity(m, (2 * CAPACITY) as u64);
    expect_byte(m, f.device as usize, 0, b'a');
    expect_byte(m, f.device as usize, CAPACITY, b'b');
    let vectors = m.room::<[usize; 4]>(1);
    for entry in [Entry::Read, Entry::Pread, Entry::Readv, Entry::Preadv] {
        let actual = m.value(b'!');
        let result = syscall(LSEEK, &[f.device as usize, CAPACITY, SEEK_SET]);
        assert_eq!(result, CAPACITY as isize);
        let result = receive(vectors, f.device as usize, entry, actual.0, 1, CAPACITY);
        assert_eq!(result, 1, "errno={}", -result);
        assert_eq!(actual.load(), b'b');
    }
}

/// `LoopLifecycleIo.DirectEofPrecedesPayloadAndAlignmentChecks`.
fn direct_eof_precedes_payload_and_alignment_checks(m: &mut User) {
    let f = Fixture::new(m);
    let direct = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            f.path.0,
            O_RDWR | O_DIRECT | O_CLOEXEC,
            0,
        ],
    ));
    eof_matrix(m, direct);
    f.bind();
    let aligned = aligned(m, 512, 512);
    assert_eq!(aligned.0 % 512, 0);
    let count = syscall(PREAD64, &[direct, aligned.0, 512, 0]);
    assert_eq!(count, 512, "errno={}", -count);
    if count == 512 {
        assert_eq!(aligned.at(0).load(), b'a');
    }
    let byte = m.value(0u8);
    let result = syscall(PREAD64, &[direct, byte.0, 1, 0]);
    assert_eq!(result, -EINVAL, "errno={}", -result);
    assert_eq!(syscall(PREAD64, &[direct, 0, 1, CAPACITY]), 0);
    syscall(CLOSE, &[direct]);
}

/// `LoopLifecycleIo.BoundZeroCapacityIsEofWithoutBecomingUnbound`.
fn bound_zero_capacity_is_eof_without_becoming_unbound(m: &mut User) {
    let f = Fixture::new(m);
    f.bind();
    let status = zeroed_info(m);
    status.field::<u64>(INFO_SIZELIMIT).store(1);
    let result = syscall(IOCTL, &[f.device as usize, LOOP_SET_STATUS64, status.0]);
    assert_eq!(result, 0, "errno={}", -result);
    f.capacity(m, 0);
    let result = syscall(IOCTL, &[f.device as usize, LOOP_GET_STATUS64, status.0]);
    assert_eq!(result, 0, "errno={}", -result);
    eof_matrix(m, f.device as usize);
}

/// `LoopLifecycleIo.UnboundWriteAndSyncKeepTheirOwnLinuxBoundaries`.
fn unbound_write_and_sync_keep_their_own_linux_boundaries(m: &mut User) {
    let f = Fixture::new(m);
    let unavailable = ok(syscall(
        MMAP,
        &[
            0,
            PAGE,
            PROT_NONE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    let byte = m.value(b'x');
    let vector = m.room::<[usize; 2]>(1);
    for address in [byte.0, 0, unavailable] {
        vector.store([address, 1]);
        for entry in 0..4 {
            let count = match entry {
                0 => syscall(WRITE, &[f.device as usize, address, 1]),
                1 => syscall(PWRITE64, &[f.device as usize, address, 1, 0]),
                2 => syscall(WRITEV, &[f.device as usize, vector.0, 1]),
                _ => syscall(PWRITEV, &[f.device as usize, vector.0, 1, 0]),
            };
            assert_eq!(count, -ENOSPC, "errno={}", -count);
        }
        assert_eq!(syscall(WRITE, &[f.device as usize, address, 0]), 0);
        assert_eq!(syscall(PWRITE64, &[f.device as usize, address, 0, 0]), 0);
    }
    let result = syscall(FDATASYNC, &[f.device as usize]);
    assert_eq!(result, 0, "errno={}", -result);
    let result = syscall(FSYNC, &[f.device as usize]);
    assert_eq!(result, 0, "errno={}", -result);
    syscall(MUNMAP, &[unavailable, PAGE]);
}

pub fn main() {
    let mut m = User::new(0x2_0000);

    // The eight `LoopLifecycleIo` tests, in the order of the trace.
    never_bound_reads_are_eof_across_all_entries_and_payloads(&mut m);
    explicit_clear_makes_existing_description_read_eof(&mut m);
    busy_clear_retains_mapping_until_the_last_opener_closes(&mut m);
    explicit_autoclear_also_waits_for_last_open_description(&mut m);
    rebinding_the_same_description_publishes_the_new_capacity_and_data(&mut m);
    direct_eof_precedes_payload_and_alignment_checks(&mut m);
    bound_zero_capacity_is_eof_without_becoming_unbound(&mut m);
    unbound_write_and_sync_keep_their_own_linux_boundaries(&mut m);

    exit_group(0)
}
