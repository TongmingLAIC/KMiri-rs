//! Asterinas, `fs/overlayfs/ovl_test.c`: an overlay with two lower layers. A
//! file of a lower layer is read through the merged view, a write copies it up,
//! and a new file is made in the merged view and read back.
//! From `fs/overlayfs/ovl_test.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const OPENAT: usize = 257;

// The flags of the calls (`fcntl.h`).
const AT_FDCWD: usize = -100isize as usize;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 0o1;
const O_CREAT: usize = 0o100;
const SEEK_SET: usize = 0;

const ENOENT: isize = 2;
const EEXIST: isize = 17;

const OVERLAYDIR: &str = "/overlay";
const LOWERDIR1: &str = "/overlay/lower1";
const LOWERDIR2: &str = "/overlay/lower2";
const UPPERDIR: &str = "/overlay/upper";
const WORKDIR: &str = "/overlay/work";
const MERGEDDIR: &str = "/overlay/merged";

/// `char buffer[1024]` of `main`.
const BUFFER_SIZE: usize = 1024;
/// `char options[512]`.
const OPTIONS_SIZE: usize = 512;
/// The longest line that the test prints, with room to spare.
const LINE_SIZE: usize = 256;

fn create_dir(m: &mut User, line: UPtr<u8>, path: &str) {
    print(line, format_args!("Creating directory: {path}\n"));
    let made = syscall(MKDIR, &[m.str(path), 0o755]);
    assert!(made == 0 || made == -EEXIST);
}

fn write_to_file(m: &mut User, line: UPtr<u8>, path: &str, data: &[u8]) {
    print(line, format_args!("Writing to file: {path}\n"));
    let flags = O_WRONLY | O_CREAT;
    let fd = syscall(OPENAT, &[AT_FDCWD, m.str(path), flags, 0o644]);
    assert!(fd >= 0);
    let bytes = m.bytes(data);
    assert!(syscall(WRITE, &[fd as usize, bytes.0, data.len()]) >= 0);
    syscall(CLOSE, &[fd as usize]);
}

/// Reads the file into `buffer`, which has room for `size` bytes and the 0.
fn read_file(m: &mut User, path: &str, buffer: UPtr<u8>, size: usize) {
    let fd = syscall(OPENAT, &[AT_FDCWD, m.str(path), O_RDONLY]);
    assert!(fd >= 0);
    let bytes_read = syscall(READ, &[fd as usize, buffer.0, size]);
    assert!(bytes_read >= 0);
    // Null-terminate the string.
    buffer.at(bytes_read as usize).store(0);
    syscall(CLOSE, &[fd as usize]);
}

fn write_data_at_offset(m: &mut User, path: &str, data: &[u8], offset: usize) {
    let fd = syscall(OPENAT, &[AT_FDCWD, m.str(path), O_WRONLY]);
    assert!(fd >= 0);
    let fd = fd as usize;
    assert!(syscall(LSEEK, &[fd, offset, SEEK_SET]) >= 0);
    let bytes = m.bytes(data);
    assert!(syscall(WRITE, &[fd, bytes.0, data.len()]) >= 0);
    syscall(CLOSE, &[fd]);
}

/// `assert_eq` of the test: `strcmp(result, expected) == 0`, where `expected`
/// ends with its 0.
#[track_caller]
fn assert_string(result: UPtr<u8>, expected: &[u8]) {
    assert!(result.holds(expected));
}

fn mount_overlayfs(m: &mut User, line: UPtr<u8>) {
    let options = m.room::<u8>(OPTIONS_SIZE);
    let len = put_text(
        options,
        format_args!("lowerdir={LOWERDIR1}:{LOWERDIR2},upperdir={UPPERDIR},workdir={WORKDIR}"),
    );
    options.at(len).store(0);
    let mut text = [0; 128];
    options.get(&mut text[..len]);
    let text = core::str::from_utf8(&text[..len]).unwrap();
    print(line, format_args!("Mount options: {text}\n"));

    let overlay = m.str("overlay");
    let merged = m.str(MERGEDDIR);
    assert_eq!(syscall(MOUNT, &[overlay, merged, overlay, 0, options.0]), 0);
}

fn unlink_if_exists(m: &mut User, path: &str) {
    let removed = syscall(UNLINK, &[m.str(path)]);
    assert!(removed == 0 || removed == -ENOENT);
}

/// Unmounts and removes what there is; no result is looked at.
fn clean_up(m: &mut User) {
    syscall(UMOUNT2, &[m.str(MERGEDDIR), 0]);
    syscall(UMOUNT2, &[m.str(OVERLAYDIR), 0]);
    for dir in [
        MERGEDDIR, WORKDIR, UPPERDIR, LOWERDIR1, LOWERDIR2, OVERLAYDIR,
    ] {
        syscall(RMDIR, &[m.str(dir)]);
    }
}

/// The test's `main`. Its `handle_error`, which prints `errno`, cleans up and
/// exits, is an assertion here: the end of the program is the end of the
/// system, so there is nothing to clean up for.
pub fn main() {
    let mut m = User::new(0x8000);
    let line = m.room::<u8>(LINE_SIZE);

    create_dir(&mut m, line, OVERLAYDIR);

    create_dir(&mut m, line, LOWERDIR1);
    create_dir(&mut m, line, LOWERDIR2);
    create_dir(&mut m, line, UPPERDIR);
    create_dir(&mut m, line, WORKDIR);
    create_dir(&mut m, line, MERGEDDIR);

    // Create files and directories in lower directories.
    create_dir(&mut m, line, "/overlay/lower1/d1");
    write_to_file(&mut m, line, "/overlay/lower1/d1/f11", b"file in lower1");

    write_to_file(&mut m, line, "/overlay/lower2/f2", b"88");
    create_dir(&mut m, line, "/overlay/lower2/d1");
    write_to_file(
        &mut m,
        line,
        "/overlay/lower2/d1/f11",
        b"another file in lower2 d1",
    );
    write_to_file(
        &mut m,
        line,
        "/overlay/lower2/d1/f12",
        b"another file in lower2 d1 f12",
    );

    print(line, "Mounting OverlayFS\n");
    mount_overlayfs(&mut m, line);

    // Read and verify the contents of the merged directory.
    let buffer = m.room::<u8>(BUFFER_SIZE + 1);

    print(line, "Reading /overlay/merged/f2:\n");
    read_file(&mut m, "/overlay/merged/f2", buffer, BUFFER_SIZE);
    // Content of /overlay/merged/f2 should be '88'.
    assert_string(buffer, b"88\0");

    // Write and read test - Copy up test.
    print(line, "Writing '99' to /overlay/merged/f2 at offset 2\n");
    write_data_at_offset(&mut m, "/overlay/merged/f2", b"99", 2);

    read_file(&mut m, "/overlay/merged/f2", buffer, BUFFER_SIZE);
    // Content of /overlay/merged/f2 should be '8899' after writing '99' at
    // offset 2.
    assert_string(buffer, b"8899\0");

    // Whiteout test.
    print(line, "Unlinking /overlay/merged/f1 if exists\n");
    unlink_if_exists(&mut m, "/overlay/merged/f1");

    // Create a new f1.
    write_to_file(&mut m, line, "/overlay/merged/f1", b"new content for f1");

    // Read and verify the new f1.
    print(line, "Reading /overlay/merged/f1:\n");
    read_file(&mut m, "/overlay/merged/f1", buffer, BUFFER_SIZE);
    // Content of /overlay/merged/f1 should be 'new content for f1'.
    assert_string(buffer, b"new content for f1\0");

    // Clean up before exit.
    print(line, "Cleaning up\n");
    clean_up(&mut m);

    exit_group(0)
}
