//! Asterinas, `memory/mmap/mmap_shared_filebacked.c`: what is written through a
//! shared file mapping is read back from the file after the mapping is gone.
//! From `mmap_shared_filebacked.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const MMAP: usize = 9;
const MUNMAP: usize = 11;
const FTRUNCATE: usize = 77;
const UNLINK: usize = 87;
const OPENAT: usize = 257;

// `open` and `mmap`.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_RDWR: usize = 0o2;
const O_CREAT: usize = 0o100;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_SHARED: usize = 0x01;

/// `sizeof(struct stat)`.
const SIZEOF_STAT: usize = 144;

const FILE_PATH: &str = "test.dat";
const FILE_SIZE: usize = 4096;
const CONTENT: &[u8] = b"shared filebacked mmap test!";

/// `create_file`: makes sure that the file at `path` has `size` bytes.
fn create_file(path: usize, size: usize) {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDWR | O_CREAT, 0o666]);
    assert!(fd >= 0, "open failed: errno={}", -fd);
    let fd = fd as usize;

    let r = syscall(FTRUNCATE, &[fd, size]);
    assert_eq!(r, 0, "ftruncate failed: errno={}", -r);

    syscall(CLOSE, &[fd]);
}

/// `verify_file_contents`: reads the file as `fopen` and `fread` do, and says
/// whether the expected content is in it. As in the C, a mismatch is only
/// reported.
fn verify_file_contents(m: &mut User, path: usize, expected_content: &[u8]) {
    let file = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    assert!(file >= 0, "fopen failed: errno={}", -file);
    let file = file as usize;

    let buffer = m.room::<u8>(FILE_SIZE);
    // The stream asks for the block size of the file before it first reads.
    let statbuf = m.room::<u8>(SIZEOF_STAT);
    syscall(FSTAT, &[file, statbuf.0]);
    syscall(READ, &[file, buffer.0, FILE_SIZE]);
    syscall(CLOSE, &[file]);

    // `strstr`: the string in the buffer ends at its first 0.
    let mut text = [0u8; FILE_SIZE];
    buffer.get(&mut text);
    let text = text.split(|&byte| byte == 0).next().unwrap_or_default();
    let line = m.room::<u8>(128);
    if text
        .windows(expected_content.len())
        .any(|window| window == expected_content)
    {
        print(
            line,
            "Content written to the file successfully matches the expected content.\n",
        );
    } else {
        print(
            line,
            "Content mismatch! Expected content was not found in the file.\n",
        );
    }
}

/// `perror`, for the two failures after which the test goes on.
fn print_error(m: &mut User, what: &str, result: isize) {
    let line = m.room::<u8>(64);
    let len = put_text(line, format_args!("{what}: errno={}\n", -result));
    syscall(WRITE, &[2, line.0, len]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let path = m.str(FILE_PATH);

    // Create a file.
    create_file(path, FILE_SIZE);

    // Open the file.
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDWR, 0]);
    assert!(fd >= 0, "open failed: errno={}", -fd);
    let fd = fd as usize;

    // Create a shared mmap.
    let map = syscall(
        MMAP,
        &[0, FILE_SIZE, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0],
    );
    assert!(!(-4095..0).contains(&map), "mmap failed: errno={}", -map);
    let map = UPtr::<u8>::new(map as usize);

    // Write to the memory.
    map.put(CONTENT);
    map.at(CONTENT.len()).store(0);

    // Unmap the memory.
    let r = syscall(MUNMAP, &[map.0, FILE_SIZE]);
    if r < 0 {
        print_error(&mut m, "munmap", r);
    }

    // Close the file descriptor.
    syscall(CLOSE, &[fd]);

    // Verify the file contents.
    verify_file_contents(&mut m, path, CONTENT);

    // Remove the file before exiting.
    let r = syscall(UNLINK, &[path]);
    if r != 0 {
        print_error(&mut m, "remove", r);
    } else {
        print(m.room(64), "Temporary file removed successfully.\n");
    }

    exit_group(0)
}
