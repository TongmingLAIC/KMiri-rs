//! Asterinas, `fs/empty_write/empty_write.c`: a `write`, `pwrite` or `pwritev`
//! of no bytes changes neither the size, the blocks and the times of a file nor
//! the position of the descriptor, wherever the write would be.
//! From `fs/empty_write/empty_write.c`, as it runs with neither `TEST_TMPDIR`
//! nor `TEST_DIRECT` set: in `/tmp`, buffered.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const LSEEK: usize = 8;
const PWRITE64: usize = 18;
const FTRUNCATE: usize = 77;
const UNLINK: usize = 87;
const OPENAT: usize = 257;
const UTIMENSAT: usize = 280;
const PWRITEV: usize = 296;

// The flags of the calls (`fcntl.h`, `unistd.h`).
const AT_FDCWD: usize = -100isize as usize;
const O_RDWR: usize = 0o2;
const O_CREAT: usize = 0o100;
const O_EXCL: usize = 0o200;
const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;

/// 2000-01-01 as atime and mtime, to detect unintended updates without
/// sleeping.
const OLD_TIMESTAMP_SEC: i64 = 946684800;
/// An offset well beyond the two-byte file.
const FAR_PAST_EOF: usize = 8192;
/// An initial position distinct from every write offset, so the test detects
/// `pwrite` or `pwritev` incorrectly moving the descriptor position.
const POSITIONAL_SEED: usize = 7;

/// `struct stat`: 144 bytes; the offsets of its fields that are used. A time is
/// a `struct timespec`.
const STAT_SIZE: usize = 144;
const ST_SIZE: usize = 48;
const ST_BLOCKS: usize = 64;
const ST_ATIM: usize = 72;
const ST_MTIM: usize = 88;
const ST_CTIM: usize = 104;

/// `mkstemp` of `/tmp/empty-write-XXXXXX`.
const PATH: &str = "/tmp/empty-write-AAAAAA";

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Write,
    Pwrite,
    Pwritev,
}

impl Op {
    fn name(self) -> &'static str {
        match self {
            Op::Write => "write",
            Op::Pwrite => "pwrite",
            Op::Pwritev => "pwritev",
        }
    }
}

/// The global variables of the test.
#[derive(Clone, Copy)]
struct Fixture {
    path: usize,
    /// The fixture is written through this one, the empty writes through `io_fd`.
    fd: usize,
    io_fd: usize,
    empty_buffer: UPtr<u8>,
    /// Where the lines for the standard error are made.
    line: UPtr<u8>,
}

/// `fprintf(stderr, ..)`.
fn report(f: Fixture, text: impl core::fmt::Display) {
    let len = put_text(f.line, text);
    syscall(WRITE, &[2, f.line.0, len]);
}

fn same_time(a: UPtr<[i64; 2]>, b: UPtr<[i64; 2]>) -> bool {
    a.load() == b.load()
}

/// Restores a two-byte file with an old mtime and seeks `io_fd` to `position`.
fn reset_fixture(m: &mut User, f: Fixture, before: UPtr<u8>, position: usize) {
    let times = m.value([OLD_TIMESTAMP_SEC, 0, OLD_TIMESTAMP_SEC, 0]);

    assert!(syscall(FTRUNCATE, &[f.fd, 0]) >= 0);
    let hi = m.bytes(b"hi");
    assert_eq!(syscall(PWRITE64, &[f.fd, hi.0, 2, 0]), 2);

    // `futimens(fd, times)`.
    assert!(syscall(UTIMENSAT, &[f.fd, 0, times.0, 0]) >= 0);

    assert!(syscall(FSTAT, &[f.fd, before.0]) >= 0);
    assert_eq!(before.field::<i64>(ST_SIZE).load(), 2);

    let sought = syscall(LSEEK, &[f.io_fd, position, SEEK_SET]);
    assert_eq!(sought, position as isize);
}

fn empty_write(m: &mut User, f: Fixture, op: Op, offset: usize) -> isize {
    let empty = f.empty_buffer.0;
    let iov = m.value([[empty, 0], [empty, 0]]);

    match op {
        Op::Write => {
            let nothing = m.str("");
            syscall(WRITE, &[f.io_fd, nothing, 0])
        }
        Op::Pwrite => {
            let nothing = m.str("");
            syscall(PWRITE64, &[f.io_fd, nothing, 0, offset])
        }
        // The offset is in the low word; the high word is 0.
        Op::Pwritev => syscall(PWRITEV, &[f.io_fd, iov.0, 2, offset, 0]),
    }
}

fn create_file(m: &mut User) -> Fixture {
    let path = m.str(PATH);
    let empty_buffer = m.room::<u8>(1);
    let line = m.room::<u8>(128);

    let flags = O_RDWR | O_CREAT | O_EXCL;
    let fd = syscall(OPENAT, &[AT_FDCWD, path, flags, 0o600]);
    assert!(fd >= 0);
    let io_fd = syscall(OPENAT, &[AT_FDCWD, path, O_RDWR]);
    assert!(io_fd >= 0);
    let f = Fixture {
        path,
        fd: fd as usize,
        io_fd: io_fd as usize,
        empty_buffer,
        line,
    };
    report(f, "fixture=/tmp mode=buffered\n");
    f
}

fn empty_writes_preserve_metadata_and_position(m: &User, f: Fixture) {
    let ops = [Op::Write, Op::Pwrite, Op::Pwritev];
    let offsets = [1, 2, FAR_PAST_EOF];

    for op in ops {
        for offset in offsets {
            // The memory of one round is free again after it.
            let mut m = *m;
            let position = if op == Op::Write {
                offset
            } else {
                POSITIONAL_SEED
            };
            let before = m.room::<u8>(STAT_SIZE);
            let after = m.room::<u8>(STAT_SIZE);

            report(f, format_args!("{} offset={offset}\n", op.name()));
            reset_fixture(&mut m, f, before, position);

            assert_eq!(empty_write(&mut m, f, op, offset), 0);

            assert_eq!(syscall(FSTAT, &[f.fd, after.0]), 0);
            assert_eq!(
                after.field::<i64>(ST_SIZE).load(),
                before.field::<i64>(ST_SIZE).load()
            );
            assert_eq!(
                after.field::<i64>(ST_BLOCKS).load(),
                before.field::<i64>(ST_BLOCKS).load()
            );
            assert!(same_time(before.field(ST_ATIM), after.field(ST_ATIM)));
            assert!(same_time(before.field(ST_MTIM), after.field(ST_MTIM)));
            assert!(same_time(before.field(ST_CTIM), after.field(ST_CTIM)));

            // Empty writes must leave the descriptor position unchanged.
            let at = syscall(LSEEK, &[f.io_fd, 0, SEEK_CUR]);
            assert_eq!(at, position as isize);
        }
    }
}

fn cleanup(f: Fixture) {
    assert!(syscall(CLOSE, &[f.io_fd]) >= 0);
    assert!(syscall(CLOSE, &[f.fd]) >= 0);
    assert!(syscall(UNLINK, &[f.path]) >= 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let f = create_file(&mut m);
    empty_writes_preserve_metadata_and_position(&m, f);
    cleanup(f);
    exit_group(0)
}
