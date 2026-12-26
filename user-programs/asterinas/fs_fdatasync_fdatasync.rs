//! Asterinas, `fs/fdatasync/fdatasync.c`: a file is created with
//! `O_WRONLY | O_CREAT | O_TRUNC`, its 23 bytes are written, and `fdatasync`
//! makes them reach the file system. The directory that the test gets is `/`,
//! so the file is `//test_fdatasync.txt`, and the program prints that it wrote
//! and synced the data on `/`.
//! From `fs/fdatasync/fdatasync.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FDATASYNC: usize = 75;
const OPENAT: usize = 257;

// The flags of `open`, and the mode that it gives a new file.
const AT_FDCWD: isize = -100;
const O_WRONLY: usize = 1;
const O_CREAT: usize = 0x40;
const O_TRUNC: usize = 0x200;
const S_IRUSR: usize = 0o400;
const S_IWUSR: usize = 0o200;

/// The directory that the test gets as `argv[1]`; the check of `argc` is left
/// out.
const DIRECTORY: &str = "/";

/// `data` of `test_fdatasync_on_fs`.
const DATA: &[u8] = b"Hello, fdatasync test!\n";

/// `test_fdatasync_on_fs(directory)`: makes `directory/test_fdatasync.txt`,
/// writes `DATA` to it, and syncs it.
fn test_fdatasync_on_fs(m: &mut User, directory: &str) {
    // `char filepath[256]`, with the `%s/test_fdatasync.txt` of `snprintf`.
    let filepath = m.room::<u8>(256);
    let len = put_text(filepath, format_args!("{directory}/test_fdatasync.txt"));
    filepath.at(len).store(0);

    let fd = syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            filepath.0,
            O_WRONLY | O_CREAT | O_TRUNC,
            S_IRUSR | S_IWUSR,
        ],
    );
    assert!(fd >= 0, "Error opening file: errno={}", -fd);

    let data = m.bytes(DATA);
    let written = syscall(WRITE, &[fd as usize, data.0, DATA.len()]);
    assert_eq!(
        written,
        DATA.len() as isize,
        "Error writing data: errno={}",
        -written
    );

    let synced = syscall(FDATASYNC, &[fd as usize]);
    assert_eq!(synced, 0, "Error syncing data: errno={}", -synced);

    print(
        m.room(64),
        format_args!("Data written and synced on {directory}\n"),
    );
    syscall(CLOSE, &[fd as usize]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    test_fdatasync_on_fs(&mut m, DIRECTORY);
    exit_group(0)
}
