//! What `pread`, `preadv` and `preadv2` decide first when the request is at
//! EOF, when the destination cannot be written, when the descriptor is not
//! readable or not seekable, and what a vector read does with its iovecs: the
//! order of the checks, the prefix that is copied, and the open file position
//! that the explicit offsets leave alone.
//! From `position_read_semantics.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// The system calls of the test, by number.
const OPENAT: usize = 257;
const CLOSE: usize = 3;
const UNLINK: usize = 87;
const LSEEK: usize = 8;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const PIPE2: usize = 293;
const PREAD64: usize = 17;
const PREADV: usize = 295;
const PREADV2: usize = 327;
const WRITE: usize = 1;

// Their flags and their errors.
const AT_FDCWD: isize = -100;
const O_WRONLY: usize = 1;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_CLOEXEC: usize = 0x8_0000;
const O_NONBLOCK: usize = 0x800;
const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;
const EFAULT: isize = 14;
const EBADF: isize = 9;
const ESPIPE: isize = 29;

/// `struct iovec`: the base at 0, the length at 8; 16 bytes.
const IOVEC_BASE: usize = 0;
const IOVEC_LEN: usize = 8;
const IOVEC_SIZE: usize = 16;

const PAGE: usize = 4096;
/// The size of the file that `SetUp` writes: `3 * 65536 + 137`.
const SOURCE_LEN: usize = 3 * 65536 + 137;
/// The largest length of `ChunkBoundariesPreserveDataAndOpenFilePosition`.
const CHUNK_MAX: usize = 131163;
/// The iovec array of `MaximumIovecsAndZeroEntriesRetainTheSnapshot`.
const IOVEC_MAX: usize = 1024;

/// The three ways in which the test reads at an explicit offset.
#[derive(Clone, Copy, PartialEq)]
enum Operation {
    Scalar,
    Vector,
    Vector2,
}

/// One `iovec` at `at`, in user memory.
fn set_iov(at: UPtr<u8>, base: usize, len: usize) {
    at.field::<usize>(IOVEC_BASE).store(base);
    at.field::<usize>(IOVEC_LEN).store(len);
}

/// The bytes that `SetUp` writes into its file.
fn pattern(position: usize) -> u8 {
    (position * 37 + position / 251 + 11) as u8
}

/// `ReadAt`: one scalar read, or one vector with one entry.
fn read_at(
    m: &mut User,
    op: Operation,
    fd: usize,
    output: UPtr<u8>,
    length: usize,
    offset: usize,
) -> isize {
    if op == Operation::Scalar {
        return syscall(PREAD64, &[fd, output.0, length, offset]);
    }
    let vector = m.room::<u8>(IOVEC_SIZE);
    set_iov(vector, output.0, length);
    if op == Operation::Vector {
        syscall(PREADV, &[fd, vector.0, 1, offset])
    } else {
        syscall(PREADV2, &[fd, vector.0, 1, offset, 0, 0])
    }
}

/// `ReadVectors`: the two vector reads of a whole iovec array.
fn read_vectors(op: Operation, fd: usize, vectors: UPtr<u8>, count: usize, offset: usize) -> isize {
    if op == Operation::Vector {
        syscall(PREADV, &[fd, vectors.0, count, offset])
    } else {
        syscall(PREADV2, &[fd, vectors.0, count, offset, 0, 0])
    }
}

/// `CheckPattern`: the bytes that the kernel wrote are those of the file.
fn check_pattern(data: UPtr<u8>, count: usize, offset: usize) {
    for i in 0..count {
        assert_eq!(pattern(offset + i), data.at(i).load(), "byte {i}");
    }
}

/// What `SetUp` makes and `TearDown` takes down: the file with its contents and
/// its open position, and two pages of which the second is `PROT_NONE`.
struct Fixture {
    fd: usize,
    mapping: UPtr<u8>,
}

impl Fixture {
    /// `SetUp`.
    fn new(path: usize, source: UPtr<u8>) -> Self {
        let fd = ok(syscall(
            OPENAT,
            &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_EXCL, 0o600],
        ));
        assert_eq!(syscall(UNLINK, &[path]), 0);
        assert_eq!(
            syscall(WRITE, &[fd, source.0, SOURCE_LEN]),
            SOURCE_LEN as isize
        );
        assert_eq!(syscall(LSEEK, &[fd, 13, SEEK_SET]), 13);
        let mapping = ok(syscall(
            MMAP,
            &[
                0,
                PAGE * 2,
                PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANONYMOUS,
                usize::MAX,
                0,
            ],
        ));
        assert_eq!(syscall(MPROTECT, &[mapping + PAGE, PAGE, PROT_NONE]), 0);
        Self {
            fd,
            mapping: UPtr::new(mapping),
        }
    }
}

impl Drop for Fixture {
    /// `TearDown`.
    fn drop(&mut self) {
        syscall(MUNMAP, &[self.mapping.0, PAGE * 2]);
        syscall(CLOSE, &[self.fd]);
    }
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
        source.field::<[u8; 8]>(at).store(block);
        at += 8;
    }
    while at < SOURCE_LEN {
        source.at(at).store(pattern(at));
        at += 1;
    }
    source
}

/// `PositionRead.EofPrecedesMappedDestinationFault`.
fn eof_precedes_mapped_destination_fault(m: &mut User, f: &Fixture, op: Operation) {
    assert_eq!(read_at(m, op, f.fd, f.mapping.at(PAGE), 17, SOURCE_LEN), 0);
    assert_eq!(syscall(LSEEK, &[f.fd, 0, SEEK_CUR]), 13);
}

/// `PositionRead.EofPrecedesNullDestinationFault`.
fn eof_precedes_null_destination_fault(m: &mut User, f: &Fixture, op: Operation) {
    assert_eq!(read_at(m, op, f.fd, UPtr::new(0), 17, SOURCE_LEN), 0);
    assert_eq!(syscall(LSEEK, &[f.fd, 0, SEEK_CUR]), 13);
}

/// `PositionRead.ShortFileReadDoesNotTouchFaultingTail`.
fn short_file_read_does_not_touch_faulting_tail(m: &mut User, f: &Fixture, op: Operation) {
    let output = f.mapping.at(PAGE - 7);
    assert_eq!(read_at(m, op, f.fd, output, 64, SOURCE_LEN - 7), 7);
    check_pattern(output, 7, SOURCE_LEN - 7);
    assert_eq!(syscall(LSEEK, &[f.fd, 0, SEEK_CUR]), 13);
}

/// `PositionRead.PartialDestinationFaultReturnsCopiedPrefix`.
fn partial_destination_fault_returns_copied_prefix(m: &mut User, f: &Fixture, op: Operation) {
    let output = f.mapping.at(PAGE - 64);
    assert_eq!(read_at(m, op, f.fd, output, 128, 19), 64);
    check_pattern(output, 64, 19);
    assert_eq!(syscall(LSEEK, &[f.fd, 0, SEEK_CUR]), 13);
}

/// `PositionRead.InitialFaultPreservesTheOpenFilePosition`.
fn initial_fault_preserves_the_open_file_position(m: &mut User, f: &Fixture, op: Operation) {
    assert_eq!(read_at(m, op, f.fd, f.mapping.at(PAGE), 32, 19), -EFAULT);
    assert_eq!(syscall(LSEEK, &[f.fd, 0, SEEK_CUR]), 13);
}

/// `PositionRead.ChunkBoundariesPreserveDataAndOpenFilePosition`.
fn chunk_boundaries_preserve_data_and_open_file_position(
    m: &mut User,
    f: &Fixture,
    op: Operation,
    chunk: UPtr<u8>,
) {
    for length in [2049, 4097, 65536, CHUNK_MAX] {
        // The C makes a new zeroed vector for every read.
        let mut cleared = 0;
        while cleared < length {
            let n = (length - cleared).min(PAGE);
            chunk.at(cleared).put(&[0; PAGE][..n]);
            cleared += n;
        }
        assert_eq!(read_at(m, op, f.fd, chunk, length, 29), length as isize);
        check_pattern(chunk, length, 29);
        assert_eq!(syscall(LSEEK, &[f.fd, 0, SEEK_CUR]), 13);
    }
}

/// `PositionRead.EmptyRequestDoesNotTouchDestination`.
fn empty_request_does_not_touch_destination(m: &mut User, f: &Fixture, op: Operation) {
    assert_eq!(read_at(m, op, f.fd, f.mapping.at(PAGE), 0, 19), 0);
    assert_eq!(syscall(LSEEK, &[f.fd, 0, SEEK_CUR]), 13);
}

/// `PositionRead.ReadModePrecedesMappedDestinationFault`.
fn read_mode_precedes_mapped_destination_fault(m: &mut User, f: &Fixture, op: Operation) {
    let path = m.room::<u8>(64);
    let n = put_text(path, format_args!("/proc/self/fd/{}", f.fd));
    path.at(n).store(0);
    let write_only = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, path.0, O_WRONLY | O_CLOEXEC, 0],
    ));
    assert_eq!(read_at(m, op, write_only, f.mapping.at(PAGE), 1, 0), -EBADF);
    syscall(CLOSE, &[write_only]);
}

/// `PositionRead.NonseekableCapabilityPrecedesDestinationFault`.
fn nonseekable_capability_precedes_destination_fault(m: &mut User, f: &Fixture, op: Operation) {
    let descriptors = m.room::<u32>(2);
    assert_eq!(syscall(PIPE2, &[descriptors.0, O_NONBLOCK | O_CLOEXEC]), 0);
    let read_end = descriptors.at(0).load() as usize;
    let write_end = descriptors.at(1).load() as usize;
    assert_eq!(read_at(m, op, read_end, f.mapping.at(PAGE), 1, 0), -ESPIPE);
    syscall(CLOSE, &[read_end]);
    syscall(CLOSE, &[write_end]);
}

/// `PositionRead.ProcReadKeepsItsExplicitOffsetAndEofPriority`.
fn proc_read_keeps_its_explicit_offset_and_eof_priority(m: &mut User, f: &Fixture, op: Operation) {
    let proc = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/proc/self/oom_score_adj"),
            O_CLOEXEC,
            0,
        ],
    ));
    let expected = m.room::<[u8; 32]>(1);
    let count = syscall(PREAD64, &[proc, expected.0, 32, 0]);
    assert!(count > 1);
    assert_eq!(syscall(LSEEK, &[proc, 3, SEEK_SET]), 3);
    let output = m.room::<u8>(32);
    assert_eq!(read_at(m, op, proc, output, 32, 1), count - 1);
    let expected = expected.load();
    assert!(output.holds(&expected[1..count as usize]));
    assert_eq!(
        read_at(m, op, proc, f.mapping.at(PAGE), 32, count as usize),
        0
    );
    assert_eq!(syscall(LSEEK, &[proc, 0, SEEK_CUR]), 3);
    syscall(CLOSE, &[proc]);
}

/// `PositionReadVectors.PartialLaterIovecReturnsTheCompleteSuccessfulPrefix`.
fn partial_later_iovec_returns_the_complete_successful_prefix(
    m: &mut User,
    f: &Fixture,
    op: Operation,
) {
    let first = m.room::<u8>(17);
    for i in 0..17 {
        first.at(i).store(0);
    }
    let tail = f.mapping.at(PAGE - 64);
    let vectors = m.room::<u8>(2 * IOVEC_SIZE);
    set_iov(vectors, first.0, 17);
    set_iov(vectors.at(IOVEC_SIZE), tail.0, 128);
    assert_eq!(read_vectors(op, f.fd, vectors, 2, 19), 81);
    check_pattern(first, 17, 19);
    check_pattern(tail, 64, 36);
    assert_eq!(syscall(LSEEK, &[f.fd, 0, SEEK_CUR]), 13);
}

/// `PositionReadVectors.OverlappingIovecsAreWrittenInOrder`.
fn overlapping_iovecs_are_written_in_order(m: &mut User, f: &Fixture, op: Operation) {
    let output = m.room::<u8>(16);
    for i in 0..16 {
        output.at(i).store(0);
    }
    let vectors = m.room::<u8>(2 * IOVEC_SIZE);
    set_iov(vectors, output.0, 16);
    set_iov(vectors.at(IOVEC_SIZE), output.0 + 4, 8);
    assert_eq!(read_vectors(op, f.fd, vectors, 2, 19), 24);
    check_pattern(output, 4, 19);
    check_pattern(output.at(4), 8, 35);
    check_pattern(output.at(12), 4, 31);
    assert_eq!(syscall(LSEEK, &[f.fd, 0, SEEK_CUR]), 13);
}

/// `PositionReadVectors.MaximumIovecsAndZeroEntriesRetainTheSnapshot`.
fn maximum_iovecs_and_zero_entries_retain_the_snapshot(m: &mut User, f: &Fixture, op: Operation) {
    let output = m.room::<u8>(IOVEC_MAX);
    for i in 0..IOVEC_MAX {
        output.at(i).store(0);
    }
    let vectors = m.room::<u8>(IOVEC_MAX * IOVEC_SIZE);
    let mut nonempty = 0;
    for i in 0..IOVEC_MAX {
        let empty = i % 3 == 0;
        let base = if empty {
            f.mapping.0 + PAGE
        } else {
            output.0 + nonempty
        };
        let len = if empty { 0 } else { 1 };
        set_iov(vectors.at(i * IOVEC_SIZE), base, len);
        if !empty {
            nonempty += 1;
        }
    }
    assert_eq!(
        read_vectors(op, f.fd, vectors, IOVEC_MAX, 29),
        nonempty as isize
    );
    check_pattern(output, nonempty, 29);
    assert_eq!(syscall(LSEEK, &[f.fd, 0, SEEK_CUR]), 13);
}

/// `PositionReadVectors.DescriptorLookupPrecedesMetadataFault`.
fn descriptor_lookup_precedes_metadata_fault(f: &Fixture, op: Operation) {
    assert_eq!(
        read_vectors(op, usize::MAX, f.mapping.at(PAGE), 1, 0),
        -EBADF
    );
}

/// `PositionReadVectors.LegacyProcReaderAdvancesPastASuccessfulEmptyIovec`.
fn legacy_proc_reader_advances_past_a_successful_empty_iovec(
    m: &mut User,
    f: &Fixture,
    op: Operation,
) {
    let proc = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/proc/self/oom_score_adj"),
            O_CLOEXEC,
            0,
        ],
    ));
    let output = m.room::<u8>(32);
    for i in 0..32 {
        output.at(i).store(0);
    }
    let vectors = m.room::<u8>(2 * IOVEC_SIZE);
    set_iov(vectors, f.mapping.at(PAGE).0, 0);
    set_iov(vectors.at(IOVEC_SIZE), output.0, 32);
    let expected = m.room::<[u8; 32]>(1);
    let length = syscall(PREAD64, &[proc, expected.0, 32, 0]);
    assert!(length > 0);
    assert_eq!(read_vectors(op, proc, vectors, 2, 0), length);
    let expected = expected.load();
    assert!(output.holds(&expected[..length as usize]));
    syscall(CLOSE, &[proc]);
}

/// `PositionReadOwner.ProcMemUsesTheExplicitSourceAddress`.
fn proc_mem_uses_the_explicit_source_address(m: &mut User) {
    let proc = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/proc/self/mem"), O_CLOEXEC, 0],
    ));
    let source = m.bytes(b"addressed-memory\0");
    let output = m.room::<u8>(17);
    assert_eq!(syscall(LSEEK, &[proc, 3, SEEK_SET]), 3);
    for op in [Operation::Scalar, Operation::Vector, Operation::Vector2] {
        for i in 0..17 {
            output.at(i).store(0);
        }
        assert_eq!(read_at(m, op, proc, output, 17, source.0), 17);
        assert!(output.holds(b"addressed-memory\0"));
        assert_eq!(syscall(LSEEK, &[proc, 0, SEEK_CUR]), 3);
    }
    syscall(CLOSE, &[proc]);
}

pub fn main() {
    let mut m = User::new(0x80000);

    // The file of every fixture has the same bytes, so `SetUp`'s vector is
    // filled once; the largest destination of the chunk-boundary test is
    // shared by its three instances and cleared before each read.
    let source = fill_source(&mut m);
    let chunk = m.room::<u8>(CHUNK_MAX);
    let path = m.str("/tmp/position-read-AAAAAA");

    // `PositionReadOwner.ProcMemUsesTheExplicitSourceAddress`.
    proc_mem_uses_the_explicit_source_address(&mut m);

    for op in [Operation::Scalar, Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        eof_precedes_mapped_destination_fault(&mut m, &f, op);
    }
    for op in [Operation::Scalar, Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        eof_precedes_null_destination_fault(&mut m, &f, op);
    }
    for op in [Operation::Scalar, Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        short_file_read_does_not_touch_faulting_tail(&mut m, &f, op);
    }
    for op in [Operation::Scalar, Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        partial_destination_fault_returns_copied_prefix(&mut m, &f, op);
    }
    for op in [Operation::Scalar, Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        initial_fault_preserves_the_open_file_position(&mut m, &f, op);
    }
    for op in [Operation::Scalar, Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        chunk_boundaries_preserve_data_and_open_file_position(&mut m, &f, op, chunk);
    }
    for op in [Operation::Scalar, Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        empty_request_does_not_touch_destination(&mut m, &f, op);
    }
    for op in [Operation::Scalar, Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        read_mode_precedes_mapped_destination_fault(&mut m, &f, op);
    }
    for op in [Operation::Scalar, Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        nonseekable_capability_precedes_destination_fault(&mut m, &f, op);
    }
    for op in [Operation::Scalar, Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        proc_read_keeps_its_explicit_offset_and_eof_priority(&mut m, &f, op);
    }
    for op in [Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        partial_later_iovec_returns_the_complete_successful_prefix(&mut m, &f, op);
    }
    for op in [Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        overlapping_iovecs_are_written_in_order(&mut m, &f, op);
    }
    for op in [Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        maximum_iovecs_and_zero_entries_retain_the_snapshot(&mut m, &f, op);
    }
    for op in [Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        descriptor_lookup_precedes_metadata_fault(&f, op);
    }
    for op in [Operation::Vector, Operation::Vector2] {
        let f = Fixture::new(path, source);
        legacy_proc_reader_advances_past_a_successful_empty_iovec(&mut m, &f, op);
    }
    exit_group(0)
}
