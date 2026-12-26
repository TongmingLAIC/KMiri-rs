//! What `proc_mem_offset.cc` tests: the offsets of `/proc/pid/mem` are address
//! bit patterns, not signed file lengths. A seek to a negative bit pattern
//! stores that position, and a relative seek wraps through the signed and the
//! unsigned boundaries; a position that the C library reports as an error is
//! still stored, which a relative seek proves; an unsupported `whence` is
//! `EINVAL` and keeps the position; a read or a write of an unsigned address
//! that no mapping covers is `EIO`; the unsigned zero boundary is `EOVERFLOW`
//! for a count of two and `EIO` for one; the total count of a vector is checked
//! before its payload; `preadv2` and `pwritev2` at `-1` use the current
//! position; a zero-length operation at any position is 0; an explicit negative
//! position is `EINVAL`, and an explicit positive one crosses the signed
//! boundary; a dup shares the position; and an ordinary file keeps signed
//! positions.
//! From `proc_mem_offset.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const PREAD64: usize = 17;
const PWRITE64: usize = 18;
const READV: usize = 19;
const WRITEV: usize = 20;
const DUP: usize = 32;
const UNLINK: usize = 87;
const OPENAT: usize = 257;
const PREADV: usize = 295;
const PWRITEV: usize = 296;
const PREADV2: usize = 327;
const PWRITEV2: usize = 328;

// Errors.
const EIO: isize = 5;
const EINVAL: isize = 22;
const EOVERFLOW: isize = 75;

// The flags of the calls (`fcntl.h`, `unistd.h`).
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_CLOEXEC: usize = 0x80000;
const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;
const SEEK_END: usize = 2;
const SEEK_DATA: usize = 3;
const SEEK_HOLE: usize = 4;

/// `off_t` is 64 bits on both ABIs.
const INT64_MIN: isize = isize::MIN;
const INT64_MAX: isize = isize::MAX;

/// What the C library makes of a system call result: a value in the error
/// range `[-4095, -1]` is reported as `-1`, with `errno` set to its negation.
/// A position of `/proc/self/mem` can lie in that range without being an error;
/// the test keeps the two apart.
fn c_library(result: isize) -> (isize, isize) {
    if (-4095..=-1).contains(&result) {
        (-1, -result)
    } else {
        (result, 0)
    }
}

/// `SetUp`: `/proc/self/mem`, open for reading and writing. `TearDown` is the
/// `close` at the end of each test.
fn open_proc_mem(m: &mut User) -> usize {
    ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/proc/self/mem"),
            O_RDWR | O_CLOEXEC,
            0,
        ],
    ))
}

/// `Seek`: the call returns `offset`, and `errno` stays 0.
fn seek(fd: usize, offset: isize) {
    let (result, errno) = c_library(syscall(LSEEK, &[fd, offset as usize, SEEK_SET]));
    assert_eq!(offset, result);
    assert_eq!(0, errno);
}

/// `ExpectPosition`.
fn expect_position(fd: usize, offset: isize) {
    let (result, errno) = c_library(syscall(LSEEK, &[fd, 0, SEEK_CUR]));
    assert_eq!(offset, result);
    assert_eq!(0, errno);
}

/// `ExpectIoError`: `read`, `write`, `readv` and `writev` at `offset` fail with
/// `error`, and the position stays at `offset`.
fn expect_io_error(m: &mut User, fd: usize, offset: isize, count: usize, error: isize) {
    seek(fd, offset);
    let bytes = m.value([0u8; 2]);
    let vector = m.value([bytes.0, count]);
    for call in [READ, WRITE] {
        let (result, errno) = c_library(syscall(call, &[fd, bytes.0, count]));
        assert_eq!(-1, result);
        assert_eq!(error, errno);
        expect_position(fd, offset);
    }
    for call in [READV, WRITEV] {
        let (result, errno) = c_library(syscall(call, &[fd, vector.0, 1]));
        assert_eq!(-1, result);
        assert_eq!(error, errno);
        expect_position(fd, offset);
    }
}

/// `NegativeBitPatternsRemainPositions`.
fn negative_bit_patterns_remain_positions(m: &mut User) {
    let fd = open_proc_mem(m);
    for offset in [-4096, -8192, INT64_MIN] {
        seek(fd, offset);
        expect_position(fd, offset);
        // Repeated unsigned positions remain valid; adding INT64_MIN to itself
        // wraps through zero instead of failing a signed-overflow check.
        let expected = if offset == INT64_MIN { 0 } else { offset * 2 };
        let (result, _) = c_library(syscall(LSEEK, &[fd, offset as usize, SEEK_CUR]));
        assert_eq!(expected, result);
        expect_position(fd, expected);
    }
    syscall(CLOSE, &[fd]);
}

/// `RelativeSeekWrapsSignedAndUnsignedBoundaries`.
fn relative_seek_wraps_signed_and_unsigned_boundaries(m: &mut User) {
    let fd = open_proc_mem(m);
    seek(fd, INT64_MAX);
    let (result, _) = c_library(syscall(LSEEK, &[fd, 1, SEEK_CUR]));
    assert_eq!(INT64_MIN, result);
    expect_position(fd, INT64_MIN);
    let (result, _) = c_library(syscall(LSEEK, &[fd, -1isize as usize, SEEK_CUR]));
    assert_eq!(INT64_MAX, result);
    seek(fd, -4096);
    let (result, _) = c_library(syscall(LSEEK, &[fd, 4096, SEEK_CUR]));
    assert_eq!(0, result);
    let (result, _) = c_library(syscall(LSEEK, &[fd, -4096isize as usize, SEEK_CUR]));
    assert_eq!(-4096, result);
    syscall(CLOSE, &[fd]);
}

/// `LibcErrorRangeDoesNotUndoSuccessfulSeek`.
fn libc_error_range_does_not_undo_successful_seek(m: &mut User) {
    let fd = open_proc_mem(m);
    for magnitude in [1isize, 5, 4095] {
        let (result, errno) = c_library(syscall(LSEEK, &[fd, (-magnitude) as usize, SEEK_SET]));
        assert_eq!(-1, result);
        assert_eq!(magnitude, errno);
        let (result, errno) = c_library(syscall(LSEEK, &[fd, 0, SEEK_CUR]));
        assert_eq!(-1, result);
        assert_eq!(magnitude, errno);
        let (result, errno) = c_library(syscall(LSEEK, &[fd, 4096, SEEK_CUR]));
        assert_eq!(4096 - magnitude, result);
        assert_eq!(0, errno);
        expect_position(fd, 4096 - magnitude);
    }
    syscall(CLOSE, &[fd]);
}

/// `UnsupportedWhencePreservesPosition`.
fn unsupported_whence_preserves_position(m: &mut User) {
    let fd = open_proc_mem(m);
    seek(fd, -8192);
    for whence in [SEEK_END, SEEK_DATA, SEEK_HOLE, usize::MAX, 6] {
        let (result, errno) = c_library(syscall(LSEEK, &[fd, 123, whence]));
        assert_eq!(-1, result);
        assert_eq!(EINVAL, errno);
        expect_position(fd, -8192);
    }
    syscall(CLOSE, &[fd]);
}

/// `InaccessibleUnsignedAddressesReachMemoryHandler`.
fn inaccessible_unsigned_addresses_reach_memory_handler(m: &mut User) {
    let fd = open_proc_mem(m);
    expect_io_error(m, fd, -8192, 1, EIO);
    expect_io_error(m, fd, INT64_MIN, 1, EIO);
    expect_io_error(m, fd, INT64_MAX, 2, EIO);
    syscall(CLOSE, &[fd]);
}

/// `UnsignedZeroBoundaryIsOverflow`.
fn unsigned_zero_boundary_is_overflow(m: &mut User) {
    let fd = open_proc_mem(m);
    for count in [1usize, 2] {
        let bytes = m.value([0u8; 2]);
        let vector = m.value([bytes.0, count]);
        for operation in 0..4 {
            let (result, errno) = c_library(syscall(LSEEK, &[fd, (-2isize) as usize, SEEK_SET]));
            assert_eq!(-1, result);
            assert_eq!(2, errno);
            let raw = match operation {
                0 => syscall(READ, &[fd, bytes.0, count]),
                1 => syscall(WRITE, &[fd, bytes.0, count]),
                2 => syscall(READV, &[fd, vector.0, 1]),
                _ => syscall(WRITEV, &[fd, vector.0, 1]),
            };
            let (result, errno) = c_library(raw);
            assert_eq!(-1, result);
            assert_eq!(if count == 1 { EIO } else { EOVERFLOW }, errno);
            let (result, _) = c_library(syscall(LSEEK, &[fd, 2, SEEK_CUR]));
            assert_eq!(0, result);
        }
    }
    syscall(CLOSE, &[fd]);
}

/// `VectorTotalCountChecksUnsignedBoundary`.
fn vector_total_count_checks_unsigned_boundary(m: &mut User) {
    let fd = open_proc_mem(m);
    let bytes = m.value([0u8; 2]);
    let vectors = m.value([[bytes.0, 1], [bytes.0 + 1, 1]]);
    for write_operation in [false, true] {
        let (result, errno) = c_library(syscall(LSEEK, &[fd, (-2isize) as usize, SEEK_SET]));
        assert_eq!(-1, result);
        assert_eq!(2, errno);
        let call = if write_operation { WRITEV } else { READV };
        let (result, errno) = c_library(syscall(call, &[fd, vectors.0, 2]));
        assert_eq!(-1, result);
        assert_eq!(EOVERFLOW, errno);
        let (result, _) = c_library(syscall(LSEEK, &[fd, 2, SEEK_CUR]));
        assert_eq!(0, result);
    }
    syscall(CLOSE, &[fd]);
}

/// `VectoredV2CurrentPositionUsesUnsignedRules`.
fn vectored_v2_current_position_uses_unsigned_rules(m: &mut User) {
    let fd = open_proc_mem(m);
    let byte = m.value(0u8);
    let vector = m.value([byte.0, 1]);
    for write_operation in [false, true] {
        for position in [-1isize, -8192] {
            // Position -1 is ambiguous to the C library but must still be
            // stored.
            let (result, errno) = c_library(syscall(LSEEK, &[fd, position as usize, SEEK_SET]));
            assert_eq!(position, result);
            assert_eq!(if position == -1 { 1 } else { 0 }, errno);
            let call = if write_operation { PWRITEV2 } else { PREADV2 };
            let (result, errno) = c_library(syscall(call, &[fd, vector.0, 1, usize::MAX, 0]));
            assert_eq!(-1, result);
            assert_eq!(if position == -1 { EOVERFLOW } else { EIO }, errno);
            let (result, _) = c_library(syscall(LSEEK, &[fd, (-position) as usize, SEEK_CUR]));
            assert_eq!(0, result);
        }
    }
    syscall(CLOSE, &[fd]);
}

/// `ZeroLengthIoAtUnsignedPosition`.
fn zero_length_io_at_unsigned_position(m: &mut User) {
    let fd = open_proc_mem(m);
    let (result, errno) = c_library(syscall(LSEEK, &[fd, usize::MAX, SEEK_SET]));
    assert_eq!(-1, result);
    assert_eq!(1, errno);
    assert_eq!(0, syscall(READ, &[fd, 0, 0]));
    assert_eq!(0, syscall(WRITE, &[fd, 0, 0]));
    let vector = m.value([0usize, 0]);
    assert_eq!(0, syscall(READV, &[fd, vector.0, 1]));
    assert_eq!(0, syscall(WRITEV, &[fd, vector.0, 1]));
    assert_eq!(0, syscall(READV, &[fd, 0, 0]));
    assert_eq!(0, syscall(WRITEV, &[fd, 0, 0]));
    let (result, _) = c_library(syscall(LSEEK, &[fd, 1, SEEK_CUR]));
    assert_eq!(0, result);
    syscall(CLOSE, &[fd]);
}

/// `ExplicitNegativePositionsStayInvalid`.
fn explicit_negative_positions_stay_invalid(m: &mut User) {
    let fd = open_proc_mem(m);
    let byte = m.value(0u8);
    let vector = m.value([byte.0, 1]);
    seek(fd, 123);
    for offset in [-1isize, -4096, INT64_MIN] {
        for call in [PREAD64, PWRITE64] {
            let (result, errno) = c_library(syscall(call, &[fd, byte.0, 1, offset as usize]));
            assert_eq!(-1, result);
            assert_eq!(EINVAL, errno);
        }
        for call in [PREADV, PWRITEV] {
            let (result, errno) = c_library(syscall(call, &[fd, vector.0, 1, offset as usize]));
            assert_eq!(-1, result);
            assert_eq!(EINVAL, errno);
        }
        expect_position(fd, 123);
    }
    syscall(CLOSE, &[fd]);
}

/// `ExplicitPositivePositionsCanCrossSignedBoundary`.
fn explicit_positive_positions_can_cross_signed_boundary(m: &mut User) {
    let fd = open_proc_mem(m);
    let bytes = m.value([0u8; 2]);
    let vector = m.value([bytes.0, 2]);
    let offset = INT64_MAX;
    seek(fd, 123);
    for call in [PREAD64, PWRITE64] {
        let (result, errno) = c_library(syscall(call, &[fd, bytes.0, 2, offset as usize]));
        assert_eq!(-1, result);
        assert_eq!(EIO, errno);
    }
    for call in [PREADV, PWRITEV] {
        let (result, errno) = c_library(syscall(call, &[fd, vector.0, 1, offset as usize]));
        assert_eq!(-1, result);
        assert_eq!(EIO, errno);
    }
    expect_position(fd, 123);
    syscall(CLOSE, &[fd]);
}

/// `MappedMemoryAndDupShareOrdinaryPosition`.
fn mapped_memory_and_dup_share_ordinary_position(m: &mut User) {
    let fd = open_proc_mem(m);
    let memory = m.bytes(b"abcdef\0");
    let output = m.bytes(&[0u8; 3]);
    let address = memory.0 as isize;
    seek(fd, address);
    let duplicate = ok(syscall(DUP, &[fd]));
    assert_eq!(2, syscall(READ, &[duplicate, output.0, 2]));
    assert_eq!(b'a', output.at(0).load());
    assert_eq!(b'b', output.at(1).load());
    expect_position(fd, address + 2);
    let xy = m.value(*b"XY");
    assert_eq!(2, syscall(WRITE, &[fd, xy.0, 2]));
    assert_eq!(b'X', memory.at(2).load());
    assert_eq!(b'Y', memory.at(3).load());
    let (result, _) = c_library(syscall(LSEEK, &[duplicate, 0, SEEK_CUR]));
    assert_eq!(address + 4, result);
    assert_eq!(1, syscall(PREAD64, &[fd, output.0, 1, address as usize]));
    assert_eq!(b'a', output.at(0).load());
    let z = m.value(b'Z');
    assert_eq!(1, syscall(PWRITE64, &[fd, z.0, 1, address as usize]));
    assert_eq!(b'Z', memory.at(0).load());
    expect_position(fd, address + 4);
    syscall(CLOSE, &[duplicate]);
    syscall(CLOSE, &[fd]);
}

/// `OrdinaryFilesKeepSignedPositions`.
fn ordinary_files_keep_signed_positions(m: &mut User) {
    let fd = open_proc_mem(m);
    let path = m.str("/tmp/dunitest_proc_mem_offset_AAAAAA");
    let regular = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_EXCL, 0o600],
    ));
    syscall(UNLINK, &[path]);
    let (result, _) = c_library(syscall(LSEEK, &[regular, 7, SEEK_SET]));
    assert_eq!(7, result);
    let (result, errno) = c_library(syscall(LSEEK, &[regular, (-4096isize) as usize, SEEK_SET]));
    assert_eq!(-1, result);
    assert_eq!(EINVAL, errno);
    let (result, _) = c_library(syscall(LSEEK, &[regular, 0, SEEK_CUR]));
    assert_eq!(7, result);
    let bytes = m.value([0u8; 2]);
    for call in [PREAD64, PWRITE64] {
        let (result, errno) = c_library(syscall(call, &[regular, bytes.0, 2, INT64_MAX as usize]));
        assert_eq!(-1, result);
        assert_eq!(EINVAL, errno);
    }
    syscall(CLOSE, &[regular]);
    syscall(CLOSE, &[fd]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    negative_bit_patterns_remain_positions(&mut m);
    relative_seek_wraps_signed_and_unsigned_boundaries(&mut m);
    libc_error_range_does_not_undo_successful_seek(&mut m);
    unsupported_whence_preserves_position(&mut m);
    inaccessible_unsigned_addresses_reach_memory_handler(&mut m);
    unsigned_zero_boundary_is_overflow(&mut m);
    vector_total_count_checks_unsigned_boundary(&mut m);
    vectored_v2_current_position_uses_unsigned_rules(&mut m);
    zero_length_io_at_unsigned_position(&mut m);
    explicit_negative_positions_stay_invalid(&mut m);
    explicit_positive_positions_can_cross_signed_boundary(&mut m);
    mapped_memory_and_dup_share_ordinary_position(&mut m);
    ordinary_files_keep_signed_positions(&mut m);
    exit_group(0)
}
