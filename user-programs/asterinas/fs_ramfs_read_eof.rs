//! Asterinas, `fs/ramfs/read_eof.c`: a read that reaches EOF leaves the bytes
//! beyond the returned count unchanged. A file of two bytes is written, and
//! `pread` of the whole 64-byte buffer at offset 1 returns 1 and changes only
//! its first byte.
//! From `fs/ramfs/read_eof.c` (`fs/common/read_eof_common.h`).
#![forbid(unsafe_code)]

use kmiri_user::*;

// The system calls, by number.
const OPENAT: usize = 257;
const WRITE: usize = 1;
const PREAD64: usize = 17;
const CLOSE: usize = 3;
const UNLINK: usize = 87;

// The flags of `open`.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 0o2;
const O_CREAT: usize = 0o100;
const O_TRUNC: usize = 0o1000;

/// `TEST_FILE` of the test.
const TEST_FILE: &str = "/tmp/aster_read_eof";

/// `char buf[64]` of the test.
const BUF_LEN: usize = 64;

/// `pread_across_eof_leaves_tail_untouched`.
fn pread_across_eof_leaves_tail_untouched(m: &mut User) {
    let path = m.str(TEST_FILE);
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_TRUNC, 0o600],
    ));

    let data = m.bytes(b"hi");
    assert_eq!(syscall(WRITE, &[fd, data.0, 2]), 2);

    let buf = m.room::<u8>(BUF_LEN);
    buf.put(&[b'x'; BUF_LEN]);
    let mut expected = [b'x'; BUF_LEN];
    expected[0] = b'i';
    let count = syscall(PREAD64, &[fd, buf.0, BUF_LEN, 1]);
    assert_eq!(count, 1);
    assert!(buf.holds(&expected));

    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(syscall(UNLINK, &[path]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    pread_across_eof_leaves_tail_untouched(&mut m);
    exit_group(0)
}
