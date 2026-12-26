//! DragonOS, `proc_write_admission.cc`: a `/proc` file that has no write method
//! refuses a write with `EIO` before it looks at the payload, and the checks of
//! the arguments come first: a buffer address outside the user range, or a
//! vector descriptor that cannot be read, is `EFAULT`, a vector count over 1024
//! is `EINVAL`, an unknown `RWF` flag is `EOPNOTSUPP`, and a positional write
//! is `ESPIPE`; an empty vector completes with 0 without calling the write
//! method, a read-only descriptor is `EBADF`, `/proc/self/stat` answers
//! `EINVAL`, and `/proc/self/oom_score_adj` keeps the payload and position
//! contract of its legacy write callback.
//! From `proc_write_admission.cc`.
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
const PWRITE64: usize = 18;
const WRITEV: usize = 20;
const OPENAT: usize = 257;
const PWRITEV: usize = 296;
const PWRITEV2: usize = 328;

// Errors.
const EIO: isize = 5;
const EBADF: isize = 9;
const EFAULT: isize = 14;
const EINVAL: isize = 22;
const ESPIPE: isize = 29;
const EOPNOTSUPP: isize = 95;

// The flags of the calls (`fcntl.h`, `sys/mman.h`, `unistd.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_RDWR: usize = 2;
const O_CLOEXEC: usize = 0x80000;
const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;
const PROT_NONE: usize = 0;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;

/// `0x80000000`, which no `RWF_` flag is: the legacy write callback accepts
/// `HIPRI` but no other flag.
const UNKNOWN_RWF: usize = 0x8000_0000;
/// `0xffffffff`: the flags of the empty vector, which the write method never sees.
const ALL_RWF: usize = 0xffff_ffff;

/// `sysconf(_SC_PAGESIZE)`: the page size of the system.
const PAGE: usize = 4096;
/// `char value[32]` of the control test.
const VALUE_CAP: usize = 32;

/// `testing::Values("/proc/version", "/proc/meminfo")`.
const PARAMS: [&str; 2] = ["/proc/version", "/proc/meminfo"];

/// `Error`: the call failed with `expected`, as `syscall` reports it.
#[track_caller]
fn error(result: isize, expected: isize) {
    assert_eq!(result, -expected);
}

/// `SetUp` and `TearDown`: a page that the process may not read, and the `/proc`
/// file of the parameter, open for writing.
fn with_proc_file(m: &mut User, path: &str, test: impl FnOnce(&mut User, usize, usize, &str)) {
    let page_size = PAGE;
    assert!(page_size > 0);
    let protected = ok(syscall(
        MMAP,
        &[
            0,
            page_size,
            PROT_NONE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str(path), O_WRONLY | O_CLOEXEC, 0],
    ));
    test(m, fd, protected, path);
    syscall(CLOSE, &[fd]);
    syscall(MUNMAP, &[protected, page_size]);
}

/// `ScalarMissingCallbackRejectsBeforePayloadAccess`.
fn scalar_missing_callback_rejects_before_payload_access(m: &mut User, path: &str) {
    with_proc_file(m, path, |m, fd, protected, _| {
        let byte = m.value(b'x');
        for input in [byte.0, 0, protected] {
            error(syscall(WRITE, &[fd, input, 1]), EIO);
        }
        error(syscall(WRITE, &[fd, 0, 0]), EIO);
        assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), 0);
    });
}

/// `NumericalRangeChecksStillPrecedeMissingCallback`.
fn numerical_range_checks_still_precede_missing_callback(m: &mut User, path: &str) {
    with_proc_file(m, path, |m, fd, _, _| {
        let outside = usize::MAX;
        error(syscall(WRITE, &[fd, outside, 1]), EFAULT);
        let vector = m.value([outside, 1]);
        error(syscall(WRITEV, &[fd, vector.0, 1]), EFAULT);
        assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), 0);
    });
}

/// `NonemptyVectorRejectsBeforePayloadAccess`.
fn nonempty_vector_rejects_before_payload_access(m: &mut User, path: &str) {
    with_proc_file(m, path, |m, fd, protected, _| {
        let byte = m.value(b'x');
        for input in [byte.0, 0, protected] {
            let vector = m.value([input, 1]);
            error(syscall(WRITEV, &[fd, vector.0, 1]), EIO);
            error(syscall(PWRITEV2, &[fd, vector.0, 1, usize::MAX, 0, 0]), EIO);
        }
        let leading_empty = m.value([[0usize, 0], [protected, 1]]);
        error(syscall(WRITEV, &[fd, leading_empty.0, 2]), EIO);
        assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), 0);
    });
}

/// `EmptyVectorCompletesWithoutCallingWrapper`.
fn empty_vector_completes_without_calling_wrapper(m: &mut User, path: &str) {
    with_proc_file(m, path, |m, fd, protected, _| {
        let empty = m.value([[0usize, 0], [protected, 0]]);
        assert_eq!(syscall(WRITEV, &[fd, 0, 0]), 0);
        assert_eq!(syscall(WRITEV, &[fd, empty.0, 1]), 0);
        assert_eq!(syscall(WRITEV, &[fd, empty.0, 2]), 0);
        assert_eq!(
            syscall(PWRITEV2, &[fd, empty.0, 2, usize::MAX, 0, ALL_RWF]),
            0
        );
        assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), 0);
    });
}

/// `VectorMetadataChecksStillPrecedeMissingCallback`.
fn vector_metadata_checks_still_precede_missing_callback(m: &mut User, path: &str) {
    with_proc_file(m, path, |m, fd, protected, _| {
        error(syscall(WRITEV, &[fd, protected, 1]), EFAULT);
        error(syscall(WRITEV, &[fd, protected, 1025]), EINVAL);
        let data = m.value([protected, 1]);
        // Linux's legacy write callback accepts HIPRI but no other RWF flags.
        error(
            syscall(PWRITEV2, &[fd, data.0, 1, usize::MAX, 0, UNKNOWN_RWF]),
            EOPNOTSUPP,
        );
    });
}

/// `PositionalRestrictionPrecedesPayloadAndMetadataImport`.
fn positional_restriction_precedes_payload_and_metadata_import(m: &mut User, path: &str) {
    with_proc_file(m, path, |_, fd, protected, _| {
        error(syscall(PWRITE64, &[fd, protected, 1, 0]), ESPIPE);
        error(syscall(PWRITEV, &[fd, protected, 1, 0, 0]), ESPIPE);
        error(syscall(PWRITEV2, &[fd, protected, 1, 0, 0, 0]), ESPIPE);
    });
}

/// `ReadOnlyOpenStillRejectsWrites`.
fn read_only_open_still_rejects_writes(m: &mut User, path: &str) {
    with_proc_file(m, path, |m, _, protected, path| {
        let read_only = ok(syscall(
            OPENAT,
            &[AT_FDCWD as usize, m.str(path), O_RDONLY | O_CLOEXEC, 0],
        ));
        let data = m.value([protected, 1]);
        error(syscall(WRITE, &[read_only, protected, 1]), EBADF);
        error(syscall(WRITEV, &[read_only, data.0, 1]), EBADF);
        syscall(CLOSE, &[read_only]);
    });
}

/// `DirectPidSeqFileStillHasNoWriteMethod`.
fn direct_pid_seq_file_still_has_no_write_method(m: &mut User) {
    let fd = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/proc/self/stat"),
            O_WRONLY | O_CLOEXEC,
            0,
        ],
    ));
    error(syscall(WRITE, &[fd, 0, 1]), EINVAL);
    let data = m.value([0usize, 1]);
    error(syscall(WRITEV, &[fd, data.0, 1]), EINVAL);
    error(syscall(WRITE, &[fd, 0, 0]), EINVAL);
    syscall(CLOSE, &[fd]);
}

/// `ExistingLegacyCallbackKeepsPayloadAndPositionContract`.
fn existing_legacy_callback_keeps_payload_and_position_contract(m: &mut User) {
    let fd = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/proc/self/oom_score_adj"),
            O_RDWR | O_CLOEXEC,
            0,
        ],
    ));
    let value = m.room::<u8>(VALUE_CAP);
    let length = syscall(READ, &[fd, value.0, VALUE_CAP]);
    assert!(length > 0);
    let length = length as usize;
    assert_eq!(syscall(LSEEK, &[fd, 7, SEEK_SET]), 7);
    // Reapply the current value, as proc_write_position does; no policy change.
    assert_eq!(syscall(WRITE, &[fd, value.0, length]), length as isize);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), 7);
    error(syscall(WRITE, &[fd, 0, 1]), EFAULT);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_CUR]), 7);
    let current = m.room::<u8>(VALUE_CAP);
    assert_eq!(
        syscall(PREAD64, &[fd, current.0, VALUE_CAP, 0]),
        length as isize
    );
    let mut written = [0u8; VALUE_CAP];
    value.get(&mut written);
    let mut read_back = [0u8; VALUE_CAP];
    current.get(&mut read_back);
    assert_eq!(written[..length], read_back[..length]);
    syscall(CLOSE, &[fd]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    // The two control tests, then the parameterized ones for each file.
    direct_pid_seq_file_still_has_no_write_method(&mut m);
    existing_legacy_callback_keeps_payload_and_position_contract(&mut m);
    // As gtest orders them: each test with every parameter.
    let tests: [fn(&mut User, &str); 7] = [
        scalar_missing_callback_rejects_before_payload_access,
        numerical_range_checks_still_precede_missing_callback,
        nonempty_vector_rejects_before_payload_access,
        empty_vector_completes_without_calling_wrapper,
        vector_metadata_checks_still_precede_missing_callback,
        positional_restriction_precedes_payload_and_metadata_import,
        read_only_open_still_rejects_writes,
    ];
    for test in tests {
        for path in PARAMS {
            test(&mut m, path);
        }
    }
    exit_group(0)
}
