//! Asterinas, `fs/overlayfs/readdir_small_buffer.c`: `getdents64` with a buffer
//! that holds one entry of the longest name still lists the whole merged
//! directory of an overlay, without the whiteout and the file that it hides.
//! From `fs/overlayfs/readdir_small_buffer.c` (`fs/overlayfs/ovl_common.h`).
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const GETDENTS64: usize = 217;
const OPENAT: usize = 257;
const MKNODAT: usize = 259;
const NEWFSTATAT: usize = 262;

// The flags of the calls (`fcntl.h`).
const AT_FDCWD: usize = -100isize as usize;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 0o1;
const O_CREAT: usize = 0o100;
const O_NONBLOCK: usize = 0o4000;
const O_DIRECTORY: usize = 0o200000;
const O_CLOEXEC: usize = 0o2000000;

const ENOENT: isize = 2;

/// `struct stat`: 144 bytes; the offsets of its fields that are used.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;
const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;

/// `PATH_MAX`, the buffer of `readdir`, and `char options[256]`.
const PATH_MAX: usize = 4096;
const DIRENT_BUFFER: usize = 32 * 1024;
const OPTIONS_SIZE: usize = 256;

/// `struct linux_dirent64`: the offsets of `d_reclen` and `d_name`.
const DIRENT_RECLEN: usize = 16;
const DIRENT_NAME: usize = 19;

// The tree of the overlay.
const BASE_DIR: &str = "/ovl_readdir_test";
const UPPER_DIR: &str = "/ovl_readdir_test/upper";
const WORK_DIR: &str = "/ovl_readdir_test/work";
const LOWER_DIR: &str = "/ovl_readdir_test/lower";
const MERGED_DIR: &str = "/ovl_readdir_test/merged";
const WORK_WORK: &str = "/ovl_readdir_test/work/work";
const NUM_UPPER_EXTRA: u32 = 3;
const NUM_LOWER_EXTRA: u32 = 5;
/// `sizeof(struct linux_dirent64) + NAME_MAX + 1`.
const ONE_LONG_DIRENT_BUF_SIZE: usize = 24 + 255 + 1;

const S_IFCHR: usize = 0o020000;

const UPPER_DELETED: &str = "/ovl_readdir_test/upper/deleted";

/// The files of the upper layer, without the whiteout.
const UPPER_FILES: [&str; 4] = [
    "/ovl_readdir_test/upper/normal_file",
    "/ovl_readdir_test/upper/normal_extra_0",
    "/ovl_readdir_test/upper/normal_extra_1",
    "/ovl_readdir_test/upper/normal_extra_2",
];

/// The files of the lower layer.
const LOWER_FILES: [&str; 7] = [
    "/ovl_readdir_test/lower/deleted",
    "/ovl_readdir_test/lower/another_file",
    "/ovl_readdir_test/lower/another_extra_0",
    "/ovl_readdir_test/lower/another_extra_1",
    "/ovl_readdir_test/lower/another_extra_2",
    "/ovl_readdir_test/lower/another_extra_3",
    "/ovl_readdir_test/lower/another_extra_4",
];

/// `struct readdir_result`: how often each kind of name is listed.
#[derive(Default)]
struct ReaddirResult {
    normal_file: u32,
    normal_extra: u32,
    another_file: u32,
    another_extra: u32,
    deleted: u32,
    whiteout: u32,
    total_entries: u32,
}

/// `create_dir`: `mkdir(path, 0755)`, which must succeed.
fn create_dir(m: &mut User, path: &str) {
    assert_eq!(syscall(MKDIR, &[m.str(path), 0o755]), 0);
}

/// `write_file`: makes the file and writes `content` into it.
fn write_file(m: &mut User, path: &str, content: &[u8]) {
    let flags = O_WRONLY | O_CREAT;
    let fd = syscall(OPENAT, &[AT_FDCWD, m.str(path), flags, 0o644]);
    assert!(fd >= 0);
    let data = m.bytes(content);
    assert!(syscall(WRITE, &[fd as usize, data.0, content.len()]) >= 0);
    assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
}

/// `create_overlay_dirs`: the base, upper, work, lower and merged directories.
fn create_overlay_dirs(m: &mut User) {
    create_dir(m, BASE_DIR);
    create_dir(m, UPPER_DIR);
    create_dir(m, WORK_DIR);
    create_dir(m, LOWER_DIR);
    create_dir(m, MERGED_DIR);
}

/// `strcmp(name, ".") == 0 || strcmp(name, "..") == 0`.
fn is_dot_or_dotdot(name: UPtr<u8>) -> bool {
    name.holds(b".\0") || name.holds(b"..\0")
}

/// `snprintf(child, PATH_MAX, "%s/%s", path, name)` at `child`; says whether
/// the whole path fits.
fn join_path(child: UPtr<u8>, path: usize, name: UPtr<u8>) -> bool {
    let mut len = 0;
    for part in [UPtr::new(path), name] {
        if len > 0 {
            if len < PATH_MAX {
                child.at(len).store(b'/');
            }
            len += 1;
        }
        let mut i = 0;
        while part.at(i).load() != 0 {
            if len < PATH_MAX {
                child.at(len).store(part.at(i).load());
            }
            len += 1;
            i += 1;
        }
    }
    child.at(len.min(PATH_MAX - 1)).store(0);
    len < PATH_MAX
}

/// `remove_tree`: removes `path` and everything under it. A path that is not
/// there is not an error. Returns 0 on success and a negative number on
/// failure. `opendir`, `readdir` and `closedir` are written as the calls that
/// the C library makes for them.
fn remove_tree(m: &User, path: usize) -> isize {
    // What this level allocates is free again when it returns.
    let mut m = *m;
    let st = m.room::<u8>(STAT_SIZE);
    let stated = syscall(NEWFSTATAT, &[AT_FDCWD, path, st.0, AT_SYMLINK_NOFOLLOW]);
    if stated != 0 {
        return if stated == -ENOENT { 0 } else { -1 };
    }
    if st.field::<u32>(ST_MODE).load() & S_IFMT != S_IFDIR {
        return syscall(UNLINK, &[path]);
    }

    let flags = O_RDONLY | O_NONBLOCK | O_CLOEXEC | O_DIRECTORY;
    let dir = syscall(OPENAT, &[AT_FDCWD, path, flags]);
    if dir < 0 {
        return syscall(RMDIR, &[path]);
    }
    let dir = dir as usize;
    syscall(FSTAT, &[dir, st.0]);
    let entries = m.room::<u8>(DIRENT_BUFFER);
    loop {
        let count = syscall(GETDENTS64, &[dir, entries.0, DIRENT_BUFFER]);
        if count == 0 {
            break;
        }
        if count < 0 {
            syscall(CLOSE, &[dir]);
            return -1;
        }
        let mut offset = 0;
        while offset < count as usize {
            let name = entries.at(offset + DIRENT_NAME);
            if !is_dot_or_dotdot(name) {
                let child = m.room::<u8>(PATH_MAX);
                if !join_path(child, path, name) || remove_tree(&m, child.0) != 0 {
                    syscall(CLOSE, &[dir]);
                    return -1;
                }
            }
            offset += entries.field::<u16>(offset + DIRENT_RECLEN).load() as usize;
        }
    }
    if syscall(CLOSE, &[dir]) != 0 {
        return -1;
    }
    syscall(RMDIR, &[path])
}

/// `remove_overlay_dirs`: the mount point and the upper and work halves of the
/// tree.
fn remove_overlay_dirs(m: &mut User) {
    assert_eq!(syscall(RMDIR, &[m.str(MERGED_DIR)]), 0);
    let work_work = m.str(WORK_WORK);
    assert_eq!(remove_tree(m, work_work), 0);
    assert_eq!(syscall(RMDIR, &[m.str(WORK_DIR)]), 0);
    assert_eq!(syscall(RMDIR, &[m.str(UPPER_DIR)]), 0);
}

/// `mount_overlay`: mounts the overlay of the three layers at `MERGED_DIR`.
fn mount_overlay(m: &mut User) {
    let options = m.room::<u8>(OPTIONS_SIZE);
    let len = put_text(
        options,
        format_args!("lowerdir={LOWER_DIR},upperdir={UPPER_DIR},workdir={WORK_DIR}"),
    );
    options.at(len).store(0);
    let overlay = m.str("overlay");
    let merged = m.str(MERGED_DIR);
    assert_eq!(syscall(MOUNT, &[overlay, merged, overlay, 0, options.0]), 0);
}

fn setup_overlay_tree(m: &mut User) {
    create_overlay_dirs(m);

    write_file(m, UPPER_FILES[0], b"data");
    // A char-device 0:0 whiteout named like a deleted file hides itself and
    // the lower entry.
    let mode = S_IFCHR | 0o644;
    let whiteout = m.str(UPPER_DELETED);
    assert_eq!(syscall(MKNODAT, &[AT_FDCWD, whiteout, mode, 0]), 0);
    for path in &UPPER_FILES[1..] {
        write_file(m, path, b"data");
    }

    for path in LOWER_FILES {
        write_file(m, path, b"data");
    }
}

fn cleanup_overlay_tree(m: &mut User) {
    assert_eq!(syscall(UNLINK, &[m.str(UPPER_FILES[0])]), 0);
    assert_eq!(syscall(UNLINK, &[m.str(UPPER_DELETED)]), 0);
    for path in &UPPER_FILES[1..] {
        assert_eq!(syscall(UNLINK, &[m.str(path)]), 0);
    }

    for path in LOWER_FILES {
        assert_eq!(syscall(UNLINK, &[m.str(path)]), 0);
    }

    remove_overlay_dirs(m);
    assert_eq!(syscall(RMDIR, &[m.str(LOWER_DIR)]), 0);
    assert_eq!(syscall(RMDIR, &[m.str(BASE_DIR)]), 0);
}

fn readdir_small_buffer(m: &mut User) {
    let flags = O_RDONLY | O_DIRECTORY;
    let fd = syscall(OPENAT, &[AT_FDCWD, m.str(MERGED_DIR), flags]);
    assert!(fd >= 0);
    let fd = fd as usize;

    // A one-dirent buffer must still yield the full view: whiteout and hidden
    // lower excluded.
    let buf = m.room::<u8>(ONE_LONG_DIRENT_BUF_SIZE);
    let mut result = ReaddirResult::default();

    loop {
        let nread = syscall(GETDENTS64, &[fd, buf.0, ONE_LONG_DIRENT_BUF_SIZE]);
        assert!(nread >= 0);
        if nread == 0 {
            break;
        }

        let mut pos = 0;
        while pos < nread as usize {
            let name = buf.at(pos + DIRENT_NAME);

            if name.holds(b"normal_file\0") {
                result.normal_file += 1;
            } else if name.holds(b"normal_extra_") {
                result.normal_extra += 1;
            } else if name.holds(b"another_file\0") {
                result.another_file += 1;
            } else if name.holds(b"another_extra_") {
                result.another_extra += 1;
            } else if name.holds(b"deleted\0") {
                result.deleted += 1;
            } else if name.holds(b".wh.") {
                result.whiteout += 1;
            }

            result.total_entries += 1;
            pos += buf.field::<u16>(pos + DIRENT_RECLEN).load() as usize;
        }
    }

    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(result.deleted, 0);
    assert_eq!(result.whiteout, 0);
    assert_eq!(result.normal_file, 1);
    assert_eq!(result.normal_extra, NUM_UPPER_EXTRA);
    assert_eq!(result.another_file, 1);
    assert_eq!(result.another_extra, NUM_LOWER_EXTRA);
    let entries = 2 + 1 + NUM_UPPER_EXTRA + 1 + NUM_LOWER_EXTRA;
    assert_eq!(result.total_entries, entries);
}

pub fn main() {
    let mut m = User::new(0x40000);
    setup_overlay_tree(&mut m);
    mount_overlay(&mut m);

    readdir_small_buffer(&mut m);

    assert_eq!(syscall(UMOUNT2, &[m.str(MERGED_DIR), 0]), 0);
    cleanup_overlay_tree(&mut m);
    exit_group(0)
}
