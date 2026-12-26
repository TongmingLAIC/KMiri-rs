//! What `proc_write_position.cc` tests: the file position of writes to files of
//! `/proc`. The handler of a numeric or string sysctl ignores a write that is
//! not at the start, `setgroups` refuses one, and the file of a process such as
//! `oom_score_adj` leaves the open file's position unchanged, with `O_APPEND`,
//! with every kind of write and under a file size limit of 0; a write to
//! `/proc/self/mem` goes to the requested address even with `O_APPEND`.
//! From `proc_write_position.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const PREAD64: usize = 17;
const PWRITE64: usize = 18;
const WRITEV: usize = 20;
const WAIT4: usize = 61;
const OPENAT: usize = 257;
const PWRITEV: usize = 296;
const PRLIMIT64: usize = 302;
const PWRITEV2: usize = 328;

// Errors.
const EINTR: isize = 4;
const EINVAL: isize = 22;

// The flags of the calls.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_RDWR: usize = 2;
const O_APPEND: usize = 0x400;
const O_CLOEXEC: usize = 0x8_0000;
const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;
const SIGXFSZ: usize = 25;
const SIG_IGN: usize = 1;
const SA_RESTART: usize = 0x1000_0000;
const RLIMIT_FSIZE: usize = 1;

/// `struct iovec`: the base and the length.
type Iovec = [usize; 2];

/// `Operation`: how the value is written.
#[derive(Clone, Copy, PartialEq)]
enum Operation {
    Write,
    Writev,
    Pwrite,
    Pwritev,
    Pwritev2,
    Pwritev2Current,
}

const OPERATIONS: [Operation; 6] = [
    Operation::Write,
    Operation::Writev,
    Operation::Pwrite,
    Operation::Pwritev,
    Operation::Pwritev2,
    Operation::Pwritev2Current,
];

/// `value_`: what `oom_score_adj` holds, in user memory.
#[derive(Clone, Copy)]
struct Value {
    bytes: UPtr<u8>,
    size: usize,
}

fn open(path: usize, flags: usize) -> isize {
    syscall(OPENAT, &[AT_FDCWD as usize, path, flags, 0])
}

fn lseek(fd: usize, offset: usize, whence: usize) -> isize {
    syscall(LSEEK, &[fd, offset, whence])
}

/// `memcmp(a, b, length) == 0`.
fn same(a: UPtr<u8>, b: UPtr<u8>, length: usize) -> bool {
    (0..length).all(|i| a.at(i).load() == b.at(i).load())
}

/// Two `iovec`s of these buffers, in user memory.
fn iovecs(m: &mut User, first: (UPtr<u8>, usize), second: (UPtr<u8>, usize)) -> UPtr<Iovec> {
    let vectors = m.room::<Iovec>(2);
    vectors.at(0).store([first.0 .0, first.1]);
    vectors.at(1).store([second.0 .0, second.1]);
    vectors
}

/// `Write`: the value once or, with a vector, twice.
fn write_value(m: &mut User, op: Operation, fd: usize, value: Value, offset: usize) -> isize {
    let Value { bytes, size } = value;
    let vectors = iovecs(m, (bytes, size), (bytes, size)).0;
    match op {
        Operation::Write => syscall(WRITE, &[fd, bytes.0, size]),
        Operation::Writev => syscall(WRITEV, &[fd, vectors, 2]),
        Operation::Pwrite => syscall(PWRITE64, &[fd, bytes.0, size, offset]),
        Operation::Pwritev => syscall(PWRITEV, &[fd, vectors, 2, offset, 0]),
        Operation::Pwritev2 => syscall(PWRITEV2, &[fd, vectors, 2, offset, 0, 0]),
        Operation::Pwritev2Current => syscall(PWRITEV2, &[fd, vectors, 2, usize::MAX, 0, 0]),
    }
}

/// What `Write` returns when all of it is written.
fn written(op: Operation, value: Value) -> isize {
    let scalar = op == Operation::Write || op == Operation::Pwrite;
    (value.size * if scalar { 1 } else { 2 }) as isize
}

/// `ProcWritePosition::SetUp`.
fn set_up(m: &mut User) -> Value {
    let fd = open(m.str("/proc/self/oom_score_adj"), O_RDONLY | O_CLOEXEC);
    assert!(fd >= 0);
    let bytes = m.room::<u8>(32);
    let length = syscall(READ, &[fd as usize, bytes.0, 32]);
    syscall(CLOSE, &[fd as usize]);
    assert!(length > 0);
    Value {
        bytes,
        size: length as usize,
    }
}

/// `ProcWritePosition::Check`.
fn check(m: &mut User, op: Operation, value: Value, append: bool) {
    let path = m.str("/proc/self/oom_score_adj");
    let flags = O_WRONLY | O_CLOEXEC | if append { O_APPEND } else { 0 };
    let fd = open(path, flags);
    assert!(fd >= 0, "open: {fd}");
    let fd = fd as usize;
    assert_eq!(lseek(fd, 3, SEEK_SET), 3);
    assert_eq!(write_value(m, op, fd, value, 7), written(op, value));
    assert_eq!(lseek(fd, 0, SEEK_CUR), 3);
    // The callback ignores the supplied position, but the file remains
    // seekable.
    assert_eq!(lseek(fd, 11, SEEK_SET), 11);
    syscall(CLOSE, &[fd]);
    let readback = open(path, O_RDONLY | O_CLOEXEC);
    assert!(readback >= 0);
    let current = m.room::<u8>(32);
    let length = syscall(READ, &[readback as usize, current.0, 32]);
    syscall(CLOSE, &[readback as usize]);
    assert_eq!(length, value.size as isize);
    assert!(same(current, value.bytes, value.size));
}

/// The child of `FileSizeLimitDoesNotApplyToTheProcOwner`.
fn write_under_size_limit(mut m: User, op: Operation, value: Value) -> usize {
    // `signal(SIGXFSZ, SIG_IGN)`.
    let act = m.room::<[usize; 4]>(1);
    let old = m.room::<[usize; 4]>(1);
    sigaction(SIGXFSZ, act, SIG_IGN, SA_RESTART, 1 << (SIGXFSZ - 1), old.0);
    // `rlimit limit{0, 0}`.
    let limit = m.value([0u64; 2]);
    assert_eq!(syscall(PRLIMIT64, &[0, RLIMIT_FSIZE, limit.0, 0]), 0);
    let fd = open(m.str("/proc/self/oom_score_adj"), O_WRONLY | O_CLOEXEC);
    assert!(fd >= 0);
    let fd = fd as usize;
    assert_eq!(lseek(fd, 3, SEEK_SET), 3);
    let expected = written(op, value);
    let result = write_value(&mut m, op, fd, value, 7);
    let position = lseek(fd, 0, SEEK_CUR);
    syscall(CLOSE, &[fd]);
    assert_eq!(result, expected, "position {position}");
    assert_eq!(position, 3);
    0
}

/// `ProcWritePosition.FileSizeLimitDoesNotApplyToTheProcOwner`.
fn file_size_limit_does_not_apply_to_the_proc_owner(m: &mut User, op: Operation, value: Value) {
    let tid = m.room(1);
    let child_memory = *m;
    let child = fork_tid(tid, move || write_under_size_limit(child_memory, op, value));
    assert!(child >= 0);
    let status = m.value(0i32);
    let result = loop {
        let result = syscall(WAIT4, &[child as usize, status.0, 0, 0]);
        if !(result < 0 && result == -EINTR) {
            break result;
        }
    };
    assert_eq!(result, child);
    let status = status.load();
    // `WIFEXITED` and `WEXITSTATUS`.
    assert!(status & 0x7f == 0, "status {status}");
    assert_eq!(status >> 8 & 0xff, 0);
}

/// `ProcWritePositionPolicy.NumericSysctlNonzeroAppendUsesOwnerPosition`.
fn numeric_sysctl_nonzero_append_uses_owner_position(m: &mut User) {
    let path = m.str("/proc/sys/kernel/pid_max");
    let original = m.room::<u8>(64);
    let current = m.room::<u8>(64);
    let reader = open(path, O_RDONLY | O_CLOEXEC);
    assert!(reader >= 0, "open: {reader}");
    let length = syscall(READ, &[reader as usize, original.0, 64]);
    syscall(CLOSE, &[reader as usize]);
    assert!(length > 0);
    for vector in [false, true] {
        let fd = open(path, O_RDWR | O_APPEND | O_CLOEXEC);
        assert!(fd >= 0, "open: {fd}");
        let fd = fd as usize;
        assert_eq!(lseek(fd, 13, SEEK_SET), 13);
        // Nonzero numeric sysctl writes are ignored. An invalid value also
        // prevents a regressed append-to-zero path from changing pid_max.
        let x = m.bytes(b"x");
        let vectors = iovecs(m, (x, 1), (x, 1));
        if vector {
            assert_eq!(syscall(WRITEV, &[fd, vectors.0, 2]), 2);
        } else {
            assert_eq!(syscall(WRITE, &[fd, x.0, 1]), 1);
        }
        assert_eq!(lseek(fd, 0, SEEK_CUR), if vector { 15 } else { 14 });
        let readback = syscall(PREAD64, &[fd, current.0, 64, 0]);
        assert_eq!(readback, length, "vector {vector}");
        assert!(same(original, current, length as usize));
        syscall(CLOSE, &[fd]);
    }
}

/// `ProcWritePositionPolicy.SetgroupsAppendDoesNotBypassNonzeroPosition`.
fn setgroups_append_does_not_bypass_nonzero_position(m: &mut User) {
    let path = m.str("/proc/self/setgroups");
    let original = m.room::<u8>(32);
    let current = m.room::<u8>(32);
    let reader = open(path, O_RDONLY | O_CLOEXEC);
    assert!(reader >= 0, "open: {reader}");
    let length = syscall(READ, &[reader as usize, original.0, 32]);
    syscall(CLOSE, &[reader as usize]);
    assert!(length > 0);
    assert!(length < 32);
    let size = length as usize;
    assert!(
        size == 6 && original.holds(b"allow\n") || size == 5 && original.holds(b"deny\n"),
        "setgroups holds neither allow nor deny"
    );
    let fd = open(path, O_WRONLY | O_APPEND | O_CLOEXEC);
    assert!(fd >= 0, "open: {fd}");
    let fd = fd as usize;
    assert_eq!(lseek(fd, 7, SEEK_SET), 7);
    // Use the existing value: even a broken append-to-zero implementation
    // cannot disable a namespace's setgroups permission during the baseline.
    assert_eq!(syscall(WRITE, &[fd, original.0, size]), -EINVAL);
    assert_eq!(lseek(fd, 0, SEEK_CUR), 7);
    syscall(CLOSE, &[fd]);
    let reader = open(path, O_RDONLY | O_CLOEXEC);
    assert!(reader >= 0);
    let readback = syscall(READ, &[reader as usize, current.0, 32]);
    syscall(CLOSE, &[reader as usize]);
    assert_eq!(readback, length);
    assert!(same(original, current, size));
}

/// `UtsNoopWrite.BeyondTheStringKeepsValueAndPosition`.
fn beyond_the_string_keeps_value_and_position(m: &mut User, param: usize) {
    let path = m.str(if param < 2 {
        "/proc/sys/kernel/hostname"
    } else {
        "/proc/sys/kernel/domainname"
    });
    let vector = param % 2 != 0;
    let fd = open(path, O_RDWR | O_CLOEXEC);
    assert!(fd >= 0, "open of parameter {param}: {fd}");
    let fd = fd as usize;
    let original = m.room::<u8>(256);
    let current = m.room::<u8>(256);
    let length = syscall(PREAD64, &[fd, original.0, 256, 0]);
    assert!(length > 0);
    assert!(length < 256);
    let offset = length as usize + 17;
    assert_eq!(lseek(fd, offset, SEEK_SET), offset as isize);
    // Both Linux's strict string handler and the DragonOS owner discard a
    // write beyond the current string. Do not write at zero or change UTS state.
    let x = m.bytes(b"x");
    let y = m.bytes(b"y");
    let vectors = iovecs(m, (x, 1), (y, 1));
    let result = if vector {
        syscall(WRITEV, &[fd, vectors.0, 2])
    } else {
        syscall(WRITE, &[fd, x.0, 1])
    };
    assert_eq!(result, if vector { 2 } else { 1 });
    assert_eq!(lseek(fd, 0, SEEK_CUR), offset as isize);
    let readback = syscall(PREAD64, &[fd, current.0, 256, 0]);
    assert_eq!(readback, length);
    assert!(same(original, current, length as usize));
    syscall(CLOSE, &[fd]);
}

/// `ProcWritePositionMemory.AppendStillUsesTheRequestedMemoryAddress`.
fn append_still_uses_the_requested_memory_address(m: &mut User) {
    // /proc/pid/mem's legacy write owns its address cursor; O_APPEND must not
    // redirect this to the proc inode's synthetic zero-size EOF.
    let fd = open(m.str("/proc/self/mem"), O_RDWR | O_APPEND | O_CLOEXEC);
    assert!(fd >= 0, "open: {fd}");
    let fd = fd as usize;
    let output = m.room::<u8>(8);
    let address = output.0;
    assert_eq!(lseek(fd, address, SEEK_SET), address as isize);
    let ab = m.bytes(b"ab");
    assert_eq!(syscall(WRITE, &[fd, ab.0, 2]), 2);
    assert_eq!(lseek(fd, 0, SEEK_CUR), address as isize + 2);
    assert!(output.holds(b"ab"));
    let cd = m.bytes(b"CD");
    let ef = m.bytes(b"ef");
    let vectors = iovecs(m, (cd, 2), (ef, 2));
    assert_eq!(syscall(WRITEV, &[fd, vectors.0, 2]), 4);
    assert_eq!(lseek(fd, 0, SEEK_CUR), address as isize + 6);
    assert!(output.holds(b"abCDef"));
    let gh = m.bytes(b"GH");
    assert_eq!(syscall(PWRITE64, &[fd, gh.0, 2, address + 6]), 2);
    assert_eq!(lseek(fd, 0, SEEK_CUR), address as isize + 6);
    assert!(output.holds(b"abCDefGH"));
    syscall(CLOSE, &[fd]);
}

/// `ProcWritePositionMemory.PositionalVectorsWithAppendKeepTheRequestedMemoryAddress`.
fn positional_vectors_with_append_keep_the_requested_memory_address(m: &mut User) {
    let fd = open(m.str("/proc/self/mem"), O_RDWR | O_APPEND | O_CLOEXEC);
    assert!(fd >= 0);
    let fd = fd as usize;
    let output = m.room::<u8>(4);
    let address = output.0;
    assert_eq!(lseek(fd, 3, SEEK_SET), 3);
    let ab = m.bytes(b"ab");
    let cd = m.bytes(b"CD");
    let vectors = iovecs(m, (ab, 2), (cd, 2));
    // The offset in two halves, as the C library passes it.
    assert_eq!(
        syscall(PWRITEV, &[fd, vectors.0, 2, address, address >> 32]),
        4
    );
    assert!(output.holds(b"abCD"));
    assert_eq!(lseek(fd, 0, SEEK_CUR), 3);
    output.put(&[0; 4]);
    assert_eq!(syscall(PWRITEV2, &[fd, vectors.0, 2, address, 0, 0]), 4);
    assert!(output.holds(b"abCD"));
    assert_eq!(lseek(fd, 0, SEEK_CUR), 3);
    syscall(CLOSE, &[fd]);
}

pub fn main() {
    let mut m = User::new(0x10000);
    numeric_sysctl_nonzero_append_uses_owner_position(&mut m);
    setgroups_append_does_not_bypass_nonzero_position(&mut m);
    append_still_uses_the_requested_memory_address(&mut m);
    positional_vectors_with_append_keep_the_requested_memory_address(&mut m);
    // `CallbackLeavesTheOpenFilePositionUnchanged`, then
    // `AppendDoesNotReplaceTheProcOwnerPositionContract`.
    for append in [false, true] {
        for op in OPERATIONS {
            let value = set_up(&mut m);
            check(&mut m, op, value, append);
        }
    }
    for op in OPERATIONS {
        let value = set_up(&mut m);
        file_size_limit_does_not_apply_to_the_proc_owner(&mut m, op, value);
    }
    for param in 0..4 {
        beyond_the_string_keeps_value_and_position(&mut m, param);
    }
    exit_group(0)
}
