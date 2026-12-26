//! DragonOS, `directory_read_admission.cc`: how a directory treats a read whose
//! arguments are admitted before the directory operation runs. A zero-length
//! `read` or `pread64` of a directory is `EISDIR`, also with a null or an
//! unmapped buffer, and it does not move the position; a numerically valid but
//! inaccessible page is not probed, so that read is `EISDIR`, while
//! `UINTPTR_MAX` is `EFAULT`, with a length of 0 too; an empty vector list, or
//! vectors of length 0, complete with 0 without reaching the directory, a base
//! of `UINTPTR_MAX` or a vector array that cannot be read is `EFAULT`, and a
//! vector with bytes is `EISDIR`; a negative explicit position is `EINVAL`
//! before any buffer is looked at. The controls: a bad descriptor and a
//! write-only descriptor are `EBADF` even for a zero-length read, and a
//! zero-length read of a regular file, a pipe or a socket consumes no data.
//! From `directory_read_admission.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const MMAP: usize = 9;
const MUNMAP: usize = 11;
const PREAD64: usize = 17;
const READV: usize = 19;
const SOCKETPAIR: usize = 53;
const UNLINK: usize = 87;
const FSTATFS: usize = 138;
const PIPE2: usize = 293;
const PREADV: usize = 295;
const OPENAT: usize = 257;

// Errors.
const EBADF: isize = 9;
const EFAULT: isize = 14;
const EISDIR: isize = 21;
const EINVAL: isize = 22;
const ESPIPE: isize = 29;

// The flags of the calls (`fcntl.h`, `sys/mman.h`, `sys/socket.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_NONBLOCK: usize = 0x800;
const O_DIRECTORY: usize = 0x10000;
const O_CLOEXEC: usize = 0x80000;
const O_PATH: usize = 0x200000;
const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;
const PROT_NONE: usize = 0;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;
const AF_UNIX: usize = 1;
const SOCK_STREAM: usize = 1;
const SOCK_NONBLOCK: usize = 0x800;
const SOCK_CLOEXEC: usize = 0x80000;

/// `PROC_SUPER_MAGIC`, which `/proc` reports in `f_type`.
const PROC_SUPER_MAGIC: i64 = 0x9fa0;

/// `struct statfs` of the x86-64 ABI: 120 bytes, with `f_type` first.
const STATFS_SIZE: usize = 120;
const F_TYPE: usize = 0;

/// The page that the second test maps.
const PAGE: usize = 4096;

/// `testing::Values("configured", "/tmp", "/proc", "/sys")`. The program is
/// `/init`, without `DIRECTORY_READ_TEST_DIR` in its environment, so the
/// `configured` parameter is `/`.
const PARAMS: [&str; 4] = ["/", "/tmp", "/proc", "/sys"];

/// `Scalar`: one `read`, or one `pread64` at `offset`.
fn scalar(fd: usize, buffer: usize, count: usize, positional: bool, offset: usize) -> isize {
    if positional {
        syscall(PREAD64, &[fd, buffer, count, offset])
    } else {
        syscall(READ, &[fd, buffer, count])
    }
}

/// `Vector`: one `readv`, or one `preadv` at `offset`. The fourth argument is
/// the whole position, which fits in its low word on both ABIs.
fn vector(fd: usize, vectors: usize, count: usize, positional: bool, offset: usize) -> isize {
    if positional {
        syscall(PREADV, &[fd, vectors, count, offset, 0])
    } else {
        syscall(READV, &[fd, vectors, count])
    }
}

/// `ExpectError`: the call failed with `expected`. A failing call returns
/// `-errno`, so this checks both `EXPECT_EQ(-1, result)` and
/// `EXPECT_EQ(expected, errno)`.
#[track_caller]
fn expect_error(result: isize, expected: isize) {
    assert_eq!(result, -expected);
}

/// `SetUp`: the directory of the parameter, open, with its `fstatfs` and, for
/// `/proc`, its magic. `TearDown` is the `close` at the end of each test.
fn open_directory(m: &mut User, path: &str) -> usize {
    let fd = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str(path),
            O_RDONLY | O_DIRECTORY | O_CLOEXEC,
            0,
        ],
    ));
    let info = m.room::<u8>(STATFS_SIZE);
    assert_eq!(0, syscall(FSTATFS, &[fd, info.0]));
    if path == "/proc" {
        assert_eq!(PROC_SUPER_MAGIC, info.field::<i64>(F_TYPE).load());
    }
    fd
}

/// `ScalarZeroStillInvokesDirectoryOperation`.
fn scalar_zero_still_invokes_directory_operation(m: &mut User, path: &str) {
    let fd = open_directory(m, path);
    let byte = m.value(b'x');
    let initial = syscall(LSEEK, &[fd, 0, SEEK_CUR]);
    assert!(initial >= 0);
    for positional in [false, true] {
        for pointer in [byte.0, 0, 1] {
            expect_error(scalar(fd, pointer, 0, positional, 0), EISDIR);
        }
    }
    expect_error(scalar(fd, byte.0, 0, true, 123), EISDIR);
    assert_eq!(initial, syscall(LSEEK, &[fd, 0, SEEK_CUR]));
    assert_eq!(b'x', byte.load());
    syscall(CLOSE, &[fd]);
}

/// `NumericalAddressAdmissionPrecedesDirectoryOperation`.
fn numerical_address_admission_precedes_directory_operation(m: &mut User, path: &str) {
    let fd = open_directory(m, path);
    let inaccessible = ok(syscall(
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
    for positional in [false, true] {
        // A numerically valid pointer is not probed by generic_read_dir.
        expect_error(scalar(fd, inaccessible, 1, positional, 0), EISDIR);
        for count in [0usize, 1] {
            expect_error(scalar(fd, usize::MAX, count, positional, 0), EFAULT);
        }
    }
    assert_eq!(0, syscall(MUNMAP, &[inaccessible, PAGE]));
    syscall(CLOSE, &[fd]);
}

/// `EmptyVectorsKeepTheirDistinctContract`.
fn empty_vectors_keep_their_distinct_contract(m: &mut User, path: &str) {
    let fd = open_directory(m, path);
    let byte = m.value(b'x');
    let zero = m.value([[byte.0, 0usize], [0, 0], [1, 0]]);
    let bad_base = m.value([usize::MAX, 0usize]);
    let nonempty = m.value([byte.0, 1usize]);
    let bad_array = usize::MAX;
    for positional in [false, true] {
        assert_eq!(0, vector(fd, bad_array, 0, positional, 0));
        assert_eq!(0, vector(fd, zero.0, 1, positional, 0));
        assert_eq!(0, vector(fd, zero.0, 3, positional, 0));
        expect_error(vector(fd, bad_base.0, 1, positional, 0), EFAULT);
        expect_error(vector(fd, 1, 1, positional, 0), EFAULT);
        expect_error(vector(fd, nonempty.0, 1, positional, 0), EISDIR);
    }
    assert_eq!(b'x', byte.load());
    syscall(CLOSE, &[fd]);
}

/// `NegativeExplicitPositionPrecedesBufferAdmission`.
fn negative_explicit_position_precedes_buffer_admission(m: &mut User, path: &str) {
    let fd = open_directory(m, path);
    expect_error(scalar(fd, usize::MAX, 0, true, usize::MAX), EINVAL);
    expect_error(vector(fd, 1, 1, true, usize::MAX), EINVAL);
    syscall(CLOSE, &[fd]);
}

/// `ReadAdmissionControls.DescriptorAndModeChecksPrecedeZeroLengthCompletion`.
fn descriptor_and_mode_checks_precede_zero_length_completion(m: &mut User) {
    let bad_array = 1usize;
    let bad_buffer = usize::MAX;
    let path = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/"), O_PATH | O_CLOEXEC, 0],
    ));
    for fd in [usize::MAX, path] {
        expect_error(scalar(fd, bad_buffer, 0, false, 0), EBADF);
        expect_error(scalar(fd, bad_buffer, 0, true, 0), EBADF);
        expect_error(vector(fd, bad_array, 1, false, 0), EBADF);
        expect_error(vector(fd, bad_array, 1, true, 0), EBADF);
        expect_error(scalar(fd, bad_buffer, 0, true, usize::MAX), EINVAL);
        expect_error(vector(fd, bad_array, 1, true, usize::MAX), EINVAL);
    }
    let write_only = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/dev/null"),
            O_WRONLY | O_CLOEXEC,
            0,
        ],
    ));
    let byte = m.value(b'x');
    let empty = m.value([byte.0, 0usize]);
    expect_error(scalar(write_only, byte.0, 0, false, 0), EBADF);
    expect_error(scalar(write_only, byte.0, 0, true, 0), EBADF);
    // Keep the zero-count mode control independent of invalid-vector ordering:
    // Linux 6.6 imports vectors before mode admission, while 6.8 reverses it.
    expect_error(vector(write_only, empty.0, 1, false, 0), EBADF);
    // `~Fd`, in reverse order: `write_only`, then `path`.
    syscall(CLOSE, &[write_only]);
    syscall(CLOSE, &[path]);
}

/// `ReadAdmissionControls.EmptyRegularAndStreamReadsDoNotConsumeData`.
fn empty_regular_and_stream_reads_do_not_consume_data(m: &mut User) {
    // `mkstemp`: the fixed name `AAAAAA`, opened as the C library opens it.
    let name = m.str("/tmp/directory-read-control-AAAAAA");
    let regular = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, name, O_RDWR | O_CREAT | O_EXCL, 0o600],
    ));
    assert_eq!(0, syscall(UNLINK, &[name]));
    let r = m.value(b'r');
    assert_eq!(1, syscall(WRITE, &[regular, r.0, 1]));
    assert_eq!(0, syscall(LSEEK, &[regular, 0, SEEK_SET]));
    let byte = m.value(b'x');
    assert_eq!(0, syscall(READ, &[regular, byte.0, 0]));
    assert_eq!(0, syscall(PREAD64, &[regular, byte.0, 0, 0]));
    assert_eq!(0, syscall(LSEEK, &[regular, 0, SEEK_CUR]));
    assert_eq!(1, syscall(READ, &[regular, byte.0, 1]));
    assert_eq!(b'r', byte.load());

    let pipe_fds = m.room::<i32>(2);
    assert_eq!(0, syscall(PIPE2, &[pipe_fds.0, O_NONBLOCK | O_CLOEXEC]));
    let socket_fds = m.room::<i32>(2);
    assert_eq!(
        0,
        syscall(
            SOCKETPAIR,
            &[
                AF_UNIX,
                SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC,
                0,
                socket_fds.0
            ]
        )
    );
    let s = m.value(b's');
    let pipe = [pipe_fds.at(0).load(), pipe_fds.at(1).load()];
    let socket = [socket_fds.at(0).load(), socket_fds.at(1).load()];
    for pair in [pipe, socket] {
        // Empty streams are nonblocking so a regression fails rather than hangs.
        assert_eq!(0, syscall(READ, &[pair[0] as usize, byte.0, 0]));
        expect_error(scalar(pair[0] as usize, byte.0, 0, true, 0), ESPIPE);
        assert_eq!(1, syscall(WRITE, &[pair[1] as usize, s.0, 1]));
        assert_eq!(0, syscall(READ, &[pair[0] as usize, byte.0, 0]));
        assert_eq!(1, syscall(READ, &[pair[0] as usize, byte.0, 1]));
        assert_eq!(b's', byte.load());
    }
    // The destructors of the test, in reverse order.
    syscall(CLOSE, &[socket[1] as usize]);
    syscall(CLOSE, &[socket[0] as usize]);
    syscall(CLOSE, &[pipe[1] as usize]);
    syscall(CLOSE, &[pipe[0] as usize]);
    syscall(CLOSE, &[regular]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    // The two control tests, then each parameterized test with every
    // parameter, as gtest orders them.
    descriptor_and_mode_checks_precede_zero_length_completion(&mut m);
    empty_regular_and_stream_reads_do_not_consume_data(&mut m);
    for path in PARAMS {
        scalar_zero_still_invokes_directory_operation(&mut m, path);
    }
    for path in PARAMS {
        numerical_address_admission_precedes_directory_operation(&mut m, path);
    }
    for path in PARAMS {
        empty_vectors_keep_their_distinct_contract(&mut m, path);
    }
    for path in PARAMS {
        negative_explicit_position_precedes_buffer_admission(&mut m, path);
    }
    exit_group(0)
}
