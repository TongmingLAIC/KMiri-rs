//! What `read`, `readv` and `preadv2` do with the destination buffer: that a
//! short read stops at the end of the file before a later iovec that would
//! fault, that a destination which faults after some bytes were copied returns
//! those bytes and advances the file position, that an empty request still
//! checks the descriptor and its read mode, that the original numeric range of
//! a request is checked before it is clipped, and that the bytes that were
//! copied are the prefix of the file at the right offset.
//! From `read_buffer_semantics.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// The system calls of the test, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const READV: usize = 19;
const UNLINK: usize = 87;
const OPENAT: usize = 257;
const PREADV2: usize = 327;

// Their flags and their errors.
const AT_FDCWD: isize = -100;
const O_WRONLY: usize = 1;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_CLOEXEC: usize = 0x8_0000;
const O_PATH: usize = 0x20_0000;
const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;
const SEEK_END: usize = 2;
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;
const EINTR: isize = 4;
const EBADF: isize = 9;
const EFAULT: isize = 14;
const EINVAL: isize = 22;

/// `struct iovec`: the base at 0, the length at 8; 16 bytes.
const IOVEC_BASE: usize = 0;
const IOVEC_LEN: usize = 8;
const IOVEC_SIZE: usize = 16;

const PAGE: usize = 4096;
const CHUNK: usize = 64 * 1024;
/// The size of the file that `SetUp` writes: `3 * kChunk + 137`.
const SOURCE_LEN: usize = 3 * CHUNK + 137;
/// `kChunk * 2 + 91`: the largest length of the scalar-boundary test.
const CHUNK_MAX: usize = CHUNK * 2 + 91;
/// The largest destination of the tests: `kChunk * 2 + 91 + 17`.
const OUTPUT_LEN: usize = CHUNK_MAX + 17;
const CANARY: u8 = 0xcd;

/// The bytes that `SetUp` writes into its file.
fn pattern(offset: usize) -> u8 {
    (offset
        .wrapping_mul(37)
        .wrapping_add(offset / 251)
        .wrapping_add(11)) as u8
}

/// `ExpectPattern`.
fn expect_pattern(bytes: UPtr<u8>, length: usize, offset: usize) {
    for i in 0..length {
        assert_eq!(
            pattern(offset + i),
            bytes.at(i).load(),
            "byte {i}, offset {offset}"
        );
    }
}

/// `ExpectCanary`.
fn expect_canary(bytes: UPtr<u8>, length: usize) {
    for i in 0..length {
        assert_eq!(CANARY, bytes.at(i).load(), "byte {i}");
    }
}

/// One `iovec` at `at`, in user memory.
fn set_iov(at: UPtr<u8>, base: usize, len: usize) {
    at.field::<usize>(IOVEC_BASE).store(base);
    at.field::<usize>(IOVEC_LEN).store(len);
}

/// The source of every fixture, filled with the pattern of `SetUp`: eight
/// bytes at a time, and the last one alone.
fn fill_source(m: &mut User) -> UPtr<u8> {
    let source = m.room::<u8>(SOURCE_LEN);
    let mut block = [0u8; 8];
    let mut at = 0;
    while at + 8 <= SOURCE_LEN {
        for (i, byte) in block.iter_mut().enumerate() {
            *byte = pattern(at + i);
        }
        source.at(at).put(&block);
        at += 8;
    }
    while at < SOURCE_LEN {
        source.at(at).store(pattern(at));
        at += 1;
    }
    source
}

/// `SetUp` and `TearDown`: the file with its contents and its open position.
struct Fixture {
    fd: usize,
}

impl Fixture {
    /// `SetUp`.
    fn new(path: usize, source: UPtr<u8>) -> Self {
        let fd = ok(syscall(
            OPENAT,
            &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_EXCL, 0o600],
        ));
        assert_eq!(syscall(UNLINK, &[path]), 0);
        let mut written = 0;
        while written < SOURCE_LEN {
            let count = syscall(WRITE, &[fd, source.0 + written, SOURCE_LEN - written]);
            if count == -EINTR {
                continue;
            }
            assert!(count > 0);
            written += count as usize;
        }
        assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_SET]), 0);
        Self { fd }
    }
}

impl Drop for Fixture {
    /// `TearDown`.
    fn drop(&mut self) {
        syscall(CLOSE, &[self.fd]);
    }
}

/// A `Mapping`: an anonymous private mapping, and its `munmap`.
struct Mapping {
    bytes: UPtr<u8>,
    length: usize,
}

impl Mapping {
    fn new(length: usize) -> Self {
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
        Self {
            bytes: UPtr::new(bytes),
            length,
        }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        syscall(MUNMAP, &[self.bytes.0, self.length]);
    }
}

/// `ReadBufferSemantics.ScalarChunkBoundariesPreserveDataAndOffset`.
fn scalar_chunk_boundaries_preserve_data_and_offset(fd: usize, output: UPtr<u8>) {
    for length in [1usize, 2048, 2049, 4096, 4097, CHUNK, CHUNK + 1, CHUNK_MAX] {
        assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_SET]), 0);
        // The C makes a fresh vector of `length + 17` canaries.
        for i in 0..length + 17 {
            output.at(i).store(CANARY);
        }
        assert_eq!(syscall(READ, &[fd, output.0, length]), length as isize);
        expect_pattern(output, length, 0);
        expect_canary(output.at(length), 17);
        assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), length as isize);
    }
}

/// `ReadBufferSemantics.VectoredGrowthAndCurrentOffsetPreserveData`.
fn vectored_growth_and_current_offset_preserve_data(m: &mut User, fd: usize) {
    let first = m.room::<u8>(33);
    for i in 0..33 {
        first.at(i).store(CANARY);
    }
    let second = m.room::<u8>(CHUNK + 17 + 19);
    for i in 0..CHUNK + 17 + 19 {
        second.at(i).store(CANARY);
    }
    let third = m.room::<u8>(4097 + 19);
    for i in 0..4097 + 19 {
        third.at(i).store(CANARY);
    }
    let iovs = m.room::<u8>(5 * IOVEC_SIZE);
    set_iov(iovs.at(0), 0, 0);
    set_iov(iovs.at(IOVEC_SIZE), first.0, 17);
    set_iov(iovs.at(2 * IOVEC_SIZE), second.0, CHUNK + 17);
    set_iov(iovs.at(3 * IOVEC_SIZE), 0, 0);
    set_iov(iovs.at(4 * IOVEC_SIZE), third.0, 4097);
    const TOTAL: usize = 17 + CHUNK + 17 + 4097;
    assert_eq!(syscall(READV, &[fd, iovs.0, 5]), TOTAL as isize);
    expect_pattern(first, 17, 0);
    expect_canary(first.at(17), 16);
    expect_pattern(second, CHUNK + 17, 17);
    expect_canary(second.at(CHUNK + 17), 19);
    expect_pattern(third, 4097, 17 + CHUNK + 17);
    expect_canary(third.at(4097), 19);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), TOTAL as isize);

    // Linux preadv2(-1) uses and advances the shared file position.
    let next = m.room::<u8>(71);
    for i in 0..71 {
        next.at(i).store(0);
    }
    let current = m.room::<u8>(2 * IOVEC_SIZE);
    set_iov(current.at(0), next.0, 23);
    set_iov(current.at(IOVEC_SIZE), next.0 + 23, 48);
    assert_eq!(
        syscall(PREADV2, &[fd, current.0, 2, usize::MAX, usize::MAX, 0]),
        71
    );
    expect_pattern(next, 71, TOTAL);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), (TOTAL + 71) as isize);
}

/// `ReadBufferSemantics.OverlappingIovecsAreProcessedInOrder`.
fn overlapping_iovecs_are_processed_in_order(m: &mut User, fd: usize) {
    let output = m.room::<u8>(64);
    for i in 0..64 {
        output.at(i).store(CANARY);
    }
    let iovs = m.room::<u8>(2 * IOVEC_SIZE);
    set_iov(iovs.at(0), output.0, 32);
    set_iov(iovs.at(IOVEC_SIZE), output.0 + 16, 32);
    assert_eq!(syscall(READV, &[fd, iovs.0, 2]), 64);
    expect_pattern(output, 16, 0);
    expect_pattern(output.at(16), 32, 32);
    expect_canary(output.at(48), 16);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), 64);
}

/// `ReadBufferSemantics.ShortReadStopsBeforeFaultingLaterIovec`.
fn short_read_stops_before_faulting_later_iovec(m: &mut User, fd: usize) {
    let mapping = Mapping::new(PAGE * 2);
    for i in 0..PAGE {
        mapping.bytes.at(i).store(CANARY);
    }
    assert_eq!(
        syscall(MPROTECT, &[mapping.bytes.0 + PAGE, PAGE, PROT_NONE]),
        0
    );
    const REMAINING: usize = 123;
    let start = SOURCE_LEN - REMAINING;
    assert_eq!(syscall(LSEEK, &[fd, start, SEEK_SET]), start as isize);
    let iovs = m.room::<u8>(2 * IOVEC_SIZE);
    set_iov(iovs.at(0), mapping.bytes.0, PAGE);
    set_iov(iovs.at(IOVEC_SIZE), mapping.bytes.0 + PAGE, PAGE);
    assert_eq!(syscall(READV, &[fd, iovs.0, 2]), REMAINING as isize);
    expect_pattern(mapping.bytes, REMAINING, start);
    expect_canary(mapping.bytes.at(REMAINING), PAGE - REMAINING);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), SOURCE_LEN as isize);
    assert_eq!(syscall(READ, &[fd, mapping.bytes.0, PAGE]), 0);
    assert_eq!(syscall(READV, &[fd, iovs.0, 2]), 0);

    assert_eq!(syscall(LSEEK, &[fd, start, SEEK_SET]), start as isize);
    for i in 0..PAGE {
        mapping.bytes.at(i).store(CANARY);
    }
    assert_eq!(
        syscall(READ, &[fd, mapping.bytes.0, PAGE * 2]),
        REMAINING as isize
    );
    expect_pattern(mapping.bytes, REMAINING, start);
    expect_canary(mapping.bytes.at(REMAINING), PAGE - REMAINING);
}

/// `ReadBufferSemantics.PartialFaultReturnsCommittedPrefixAndAdvancesOffset`.
fn partial_fault_returns_committed_prefix_and_advances_offset(m: &mut User, fd: usize) {
    let accessible = CHUNK + PAGE;
    let mapping = Mapping::new(accessible + PAGE);
    assert_eq!(
        syscall(MPROTECT, &[mapping.bytes.0 + accessible, PAGE, PROT_NONE]),
        0
    );
    assert_eq!(
        syscall(READ, &[fd, mapping.bytes.0, accessible + PAGE]),
        accessible as isize
    );
    expect_pattern(mapping.bytes, accessible, 0);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), accessible as isize);

    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_SET]), 0);
    let first = m.room::<u8>(17);
    for i in 0..17 {
        first.at(i).store(0);
    }
    let iovs = m.room::<u8>(2 * IOVEC_SIZE);
    set_iov(iovs.at(0), first.0, 17);
    set_iov(iovs.at(IOVEC_SIZE), mapping.bytes.0, accessible + PAGE);
    assert_eq!(syscall(READV, &[fd, iovs.0, 2]), (17 + accessible) as isize);
    expect_pattern(first, 17, 0);
    expect_pattern(mapping.bytes, accessible, 17);
    assert_eq!(
        syscall(LSEEK, &[fd, 0, SEEK_CUR]),
        (17 + accessible) as isize
    );
}

/// `ReadBufferSemantics.InitialFaultDoesNotConsumeFileData`.
fn initial_fault_does_not_consume_file_data(m: &mut User, fd: usize) {
    let mapping = Mapping::new(PAGE);
    assert_eq!(syscall(MPROTECT, &[mapping.bytes.0, PAGE, PROT_NONE]), 0);
    assert_eq!(syscall(READ, &[fd, mapping.bytes.0, PAGE]), -EFAULT);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), 0);
    let invalid = m.room::<u8>(IOVEC_SIZE);
    set_iov(invalid, mapping.bytes.0, PAGE);
    assert_eq!(syscall(READV, &[fd, invalid.0, 1]), -EFAULT);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), 0);
    assert_eq!(
        syscall(MPROTECT, &[mapping.bytes.0, PAGE, PROT_READ | PROT_WRITE]),
        0
    );
    assert_eq!(syscall(READ, &[fd, mapping.bytes.0, PAGE]), PAGE as isize);
    expect_pattern(mapping.bytes, PAGE, 0);
}

/// `ReadBufferSemantics.EmptyRequestsStillValidateDescriptor`.
fn empty_requests_still_validate_descriptor(m: &mut User, fd: usize) {
    let output = m.value(CANARY);
    let empty = m.room::<u8>(IOVEC_SIZE);
    set_iov(empty, 0, 0);
    assert_eq!(syscall(READ, &[fd, 0, 0]), 0);
    assert_eq!(syscall(READV, &[fd, 0, 0]), 0);
    assert_eq!(syscall(READV, &[fd, empty.0, 1]), 0);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), 0);
    assert_eq!(CANARY, output.load());
    assert_eq!(syscall(READ, &[usize::MAX, output.0, 0]), -EBADF);
    assert_eq!(syscall(READV, &[usize::MAX, 0, 0]), -EBADF);

    let path_fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/tmp"), O_CLOEXEC | O_PATH, 0],
    ));
    assert_eq!(syscall(READ, &[path_fd, output.0, 0]), -EBADF);
    assert_eq!(syscall(READV, &[path_fd, 0, 0]), -EBADF);
    let positive = m.room::<u8>(IOVEC_SIZE);
    set_iov(positive, output.0, 1);
    assert_eq!(syscall(READ, &[path_fd, output.0, 1]), -EBADF);
    assert_eq!(syscall(READV, &[path_fd, positive.0, 1]), -EBADF);
    syscall(CLOSE, &[path_fd]);

    let write_only = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/dev/null"),
            O_WRONLY | O_CLOEXEC,
            0,
        ],
    ));
    for length in [0usize, 1] {
        set_iov(positive, output.0, length);
        assert_eq!(syscall(READ, &[write_only, output.0, length]), -EBADF);
        assert_eq!(syscall(READV, &[write_only, positive.0, 1]), -EBADF);
    }
    syscall(CLOSE, &[write_only]);
}

/// `ReadBufferSemantics.EofDoesNotTouchInaccessibleDestination`.
fn eof_does_not_touch_inaccessible_destination(m: &mut User, fd: usize) {
    let mapping = Mapping::new(PAGE);
    assert_eq!(syscall(MPROTECT, &[mapping.bytes.0, PAGE, PROT_NONE]), 0);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_END]), SOURCE_LEN as isize);
    let iov = m.room::<u8>(IOVEC_SIZE);
    set_iov(iov, mapping.bytes.0, PAGE);
    assert_eq!(syscall(READ, &[fd, mapping.bytes.0, PAGE]), 0);
    assert_eq!(syscall(READV, &[fd, iov.0, 1]), 0);
    assert_eq!(
        syscall(PREADV2, &[fd, iov.0, 1, usize::MAX, usize::MAX, 0]),
        0
    );
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), SOURCE_LEN as isize);
}

/// `ReadBufferSemantics.ReadModePrecedesDestinationFault`.
fn read_mode_precedes_destination_fault(m: &mut User) {
    let mapping = Mapping::new(PAGE);
    assert_eq!(syscall(MPROTECT, &[mapping.bytes.0, PAGE, PROT_NONE]), 0);
    let iov = m.room::<u8>(IOVEC_SIZE);
    set_iov(iov, mapping.bytes.0, PAGE);
    for flags in [O_WRONLY, O_PATH] {
        let unreadable = ok(syscall(
            OPENAT,
            &[AT_FDCWD as usize, m.str("/dev/null"), flags | O_CLOEXEC, 0],
        ));
        assert_eq!(syscall(READ, &[unreadable, mapping.bytes.0, PAGE]), -EBADF);
        assert_eq!(syscall(READV, &[unreadable, iov.0, 1]), -EBADF);
        assert_eq!(syscall(CLOSE, &[unreadable]), 0);
    }
}

/// `ReadBufferSemantics.InvalidDescriptorPrecedesBadVectorForCurrentOffsetRead`.
fn invalid_descriptor_precedes_bad_vector_for_current_offset_read(m: &mut User) {
    let path_fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/dev/null"), O_CLOEXEC | O_PATH, 0],
    ));
    for unreadable in [usize::MAX, path_fd] {
        assert_eq!(syscall(READV, &[unreadable, 1, 1]), -EBADF);
        assert_eq!(
            syscall(PREADV2, &[unreadable, 1, 1, usize::MAX, usize::MAX, 0]),
            -EBADF
        );
    }
    assert_eq!(syscall(CLOSE, &[path_fd]), 0);
}

/// `ReadBufferSemantics.SignedIovecLengthsPrecedeLaterMetadataAndDataRanges`.
fn signed_iovec_lengths_precede_later_metadata_and_data_ranges(m: &mut User, fd: usize) {
    let mapping = Mapping::new(PAGE * 2);
    let first = mapping.bytes.at(PAGE - IOVEC_SIZE);
    set_iov(first, mapping.bytes.0, usize::MAX);
    assert_eq!(
        syscall(MPROTECT, &[mapping.bytes.0 + PAGE, PAGE, PROT_NONE]),
        0
    );
    // Linux validates each imported descriptor's signed length before moving
    // to the next descriptor, whose metadata is inaccessible here.
    assert_eq!(syscall(READV, &[fd, first.0, 2]), -EINVAL);
    assert_eq!(
        syscall(PREADV2, &[fd, first.0, 2, usize::MAX, usize::MAX, 0]),
        -EINVAL
    );
    first.field::<usize>(IOVEC_LEN).store(1);
    assert_eq!(syscall(READV, &[fd, first.0, 2]), -EFAULT);

    // Signed lengths of all successfully imported descriptors are validated
    // before any descriptor's data address range is examined.
    let ranges = m.room::<u8>(2 * IOVEC_SIZE);
    set_iov(ranges.at(0), usize::MAX, 1);
    set_iov(ranges.at(IOVEC_SIZE), mapping.bytes.0, usize::MAX);
    assert_eq!(syscall(READV, &[fd, ranges.0, 2]), -EINVAL);
    assert_eq!(
        syscall(PREADV2, &[fd, ranges.0, 2, usize::MAX, usize::MAX, 0]),
        -EINVAL
    );
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), 0);
}

/// `ReadBufferSemantics.PartialFaultWithinChunkCommitsOnlyCopiedBytes`.
fn partial_fault_within_chunk_commits_only_copied_bytes(m: &mut User, fd: usize) {
    let mapping = Mapping::new(PAGE * 2);
    assert_eq!(
        syscall(MPROTECT, &[mapping.bytes.0 + PAGE, PAGE, PROT_NONE]),
        0
    );
    let output = mapping.bytes.at(PAGE - 64);
    for variant in 0..3 {
        assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_SET]), 0);
        for i in 0..64 {
            output.at(i).store(CANARY);
        }
        let first = m.room::<u8>(17);
        for i in 0..17 {
            first.at(i).store(0);
        }
        let iovs = m.room::<u8>(2 * IOVEC_SIZE);
        set_iov(iovs.at(0), first.0, 17);
        set_iov(iovs.at(IOVEC_SIZE), output.0, 128);
        let result = match variant {
            0 => syscall(READ, &[fd, output.0, 128]),
            1 => syscall(READV, &[fd, iovs.0 + IOVEC_SIZE, 1]),
            _ => syscall(READV, &[fd, iovs.0, 2]),
        };
        let prefix = if variant == 2 { 17 } else { 0 };
        assert_eq!(result, (prefix + 64) as isize);
        if prefix != 0 {
            expect_pattern(first, prefix, 0);
        }
        expect_pattern(output, 64, prefix);
        assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), (prefix + 64) as isize);
        let next = m.value(0u8);
        assert_eq!(syscall(READ, &[fd, next.0, 1]), 1);
        assert_eq!(pattern(prefix + 64), next.load());
    }
}

/// `ReadBufferSemantics.OriginalNumericRangeIsCheckedBeforeClipping`.
fn original_numeric_range_is_checked_before_clipping(m: &mut User) {
    let byte = m.value(CANARY);
    let null_fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/dev/null"), O_CLOEXEC, 0],
    ));
    assert_eq!(syscall(READ, &[null_fd, byte.0, usize::MAX]), -EFAULT);
    assert_eq!(CANARY, byte.load());
    assert_eq!(syscall(CLOSE, &[null_fd]), 0);
}

/// `ReadBufferSemantics.SingleIovecClipsBeforeRangeCheckWhileMultipleDoNot`.
fn single_iovec_clips_before_range_check_while_multiple_do_not(m: &mut User) {
    let null_fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/dev/null"), O_CLOEXEC, 0],
    ));
    const MAXIMUM: usize = 0x7fff_ffff & !(PAGE - 1);
    let mut low: usize = 0;
    let mut high: usize = usize::MAX;
    // A zero-byte scalar read checks only the numerical user range. Discover
    // its boundary without assuming the host/guest virtual address width or
    // mapping any of this range. This takes at most one syscall per address bit.
    while low != high {
        let distance = high - low;
        let middle = low + distance / 2 + distance % 2;
        let result = syscall(READ, &[null_fd, middle, 0]);
        if result == 0 {
            low = middle;
        } else {
            assert_eq!(result, -EFAULT);
            high = middle - 1;
        }
    }
    assert!(low > MAXIMUM + PAGE * 2);
    if low > MAXIMUM + PAGE * 2 {
        let base = low - MAXIMUM - PAGE;
        let count = MAXIMUM + PAGE * 2;
        assert_eq!(syscall(READ, &[null_fd, base, count]), -EFAULT);
        let iovs = m.room::<u8>(2 * IOVEC_SIZE);
        set_iov(iovs.at(0), base, count);
        set_iov(iovs.at(IOVEC_SIZE), 0, 0);
        // Linux 6.6's one-segment import_ubuf clips first; multi-segment
        // import_iovec validates each original data range before clipping.
        assert_eq!(syscall(READV, &[null_fd, iovs.0, 1]), 0);
        assert_eq!(syscall(READV, &[null_fd, iovs.0, 2]), -EFAULT);
    }
    assert_eq!(syscall(CLOSE, &[null_fd]), 0);
}

/// `ReadBufferSemantics.CpuOnlyDevicesPreserveZeroAndEofResults`.
fn cpu_only_devices_preserve_zero_and_eof_results(m: &mut User, output: UPtr<u8>) {
    const SIZE: usize = CHUNK * 2 + 73;
    for i in 0..SIZE + 11 {
        output.at(i).store(CANARY);
    }
    let zero = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/dev/zero"), O_CLOEXEC, 0],
    ));
    assert_eq!(syscall(READ, &[zero, output.0, SIZE]), SIZE as isize);
    for i in 0..SIZE {
        assert_eq!(output.at(i).load(), 0);
    }
    expect_canary(output.at(SIZE), 11);
    for i in 0..SIZE + 11 {
        output.at(i).store(CANARY);
    }
    let iovs = m.room::<u8>(2 * IOVEC_SIZE);
    set_iov(iovs.at(0), output.0, 17);
    set_iov(iovs.at(IOVEC_SIZE), output.0 + 17, SIZE - 17);
    assert_eq!(syscall(READV, &[zero, iovs.0, 2]), SIZE as isize);
    for i in 0..SIZE {
        assert_eq!(output.at(i).load(), 0);
    }
    expect_canary(output.at(SIZE), 11);
    syscall(CLOSE, &[zero]);

    let null_fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/dev/null"), O_CLOEXEC, 0],
    ));
    for i in 0..SIZE + 11 {
        output.at(i).store(CANARY);
    }
    assert_eq!(syscall(READ, &[null_fd, output.0, SIZE]), 0);
    assert_eq!(syscall(READV, &[null_fd, iovs.0, 2]), 0);
    expect_canary(output, SIZE + 11);
    syscall(CLOSE, &[null_fd]);
}

pub fn main() {
    let mut m = User::new(0x80000);

    // The file of every fixture has the same bytes, so `SetUp`'s vector is
    // filled once; the largest destination of the scalar test is shared by its
    // eight instances and by the last test.
    let source = fill_source(&mut m);
    let output = m.room::<u8>(OUTPUT_LEN);
    let path = m.str("/tmp/dunitest_read_buffer_AAAAAA");

    {
        let f = Fixture::new(path, source);
        scalar_chunk_boundaries_preserve_data_and_offset(f.fd, output);
    }
    {
        let f = Fixture::new(path, source);
        vectored_growth_and_current_offset_preserve_data(&mut m, f.fd);
    }
    {
        let f = Fixture::new(path, source);
        overlapping_iovecs_are_processed_in_order(&mut m, f.fd);
    }
    {
        let f = Fixture::new(path, source);
        short_read_stops_before_faulting_later_iovec(&mut m, f.fd);
    }
    {
        let f = Fixture::new(path, source);
        partial_fault_returns_committed_prefix_and_advances_offset(&mut m, f.fd);
    }
    {
        let f = Fixture::new(path, source);
        initial_fault_does_not_consume_file_data(&mut m, f.fd);
    }
    {
        let f = Fixture::new(path, source);
        empty_requests_still_validate_descriptor(&mut m, f.fd);
    }
    {
        let f = Fixture::new(path, source);
        eof_does_not_touch_inaccessible_destination(&mut m, f.fd);
    }
    {
        let _f = Fixture::new(path, source);
        read_mode_precedes_destination_fault(&mut m);
    }
    {
        let _f = Fixture::new(path, source);
        invalid_descriptor_precedes_bad_vector_for_current_offset_read(&mut m);
    }
    {
        let f = Fixture::new(path, source);
        signed_iovec_lengths_precede_later_metadata_and_data_ranges(&mut m, f.fd);
    }
    {
        let f = Fixture::new(path, source);
        partial_fault_within_chunk_commits_only_copied_bytes(&mut m, f.fd);
    }
    {
        let _f = Fixture::new(path, source);
        original_numeric_range_is_checked_before_clipping(&mut m);
    }
    {
        let _f = Fixture::new(path, source);
        single_iovec_clips_before_range_check_while_multiple_do_not(&mut m);
    }
    {
        let _f = Fixture::new(path, source);
        cpu_only_devices_preserve_zero_and_eof_results(&mut m, output);
    }
    exit_group(0)
}
