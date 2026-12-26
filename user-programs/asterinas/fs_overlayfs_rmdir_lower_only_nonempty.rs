//! Asterinas, `fs/overlayfs/rmdir_lower_only_nonempty.c`: `rmdir` of a
//! directory that exists only in the lower layer of an overlay and has a
//! regular file named `.wh.foo` in it, which is no whiteout (that is a 0:0
//! character device). The merged view of the directory is not empty, so the
//! `rmdir` fails with `ENOTEMPTY`. The tree is built, the overlay is mounted,
//! the `rmdir` is asked for, and the overlay and its tree are taken down again.
//! From `fs/overlayfs/rmdir_lower_only_nonempty.c`
//! (`fs/overlayfs/ovl_common.h`).
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const WRITE: usize = 1;
const CLOSE: usize = 3;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const GETDENTS64: usize = 217;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;
const FSTAT: usize = 5;

// The flags of the calls (`fcntl.h`, `sys/stat.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 0o1;
const O_CREAT: usize = 0o100;
const O_NONBLOCK: usize = 0o4000;
const O_DIRECTORY: usize = 0o200000;
const O_CLOEXEC: usize = 0o2000000;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;

// The errors that the test expects.
const ENOENT: isize = 2;
const ENOTEMPTY: isize = 39;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at 24.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;
const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;

/// `PATH_MAX` of `limits.h`, the buffer that glibc's `readdir` reads into, and
/// the `options[256]` of `mount_overlay_with`.
const PATH_MAX: usize = 4096;
const DIRENT_BUFFER: usize = 32 * 1024;
const OPTIONS_SIZE: usize = 256;

/// One record of `getdents64`: `d_reclen` at 16 and `d_name` at 19.
const DIRENT_RECLEN: usize = 16;
const DIRENT_NAME: usize = 19;

/// The directories of the overlay tree: `BASE_DIR`, and its `upper`, `work`,
/// `lower` and `merged` subdirectories.
const BASE_DIR: &str = "/ovl_rmdir_lower_only";
const UPPER_DIR: &str = "/ovl_rmdir_lower_only/upper";
const WORK_DIR: &str = "/ovl_rmdir_lower_only/work";
const LOWER_DIR: &str = "/ovl_rmdir_lower_only/lower";
const MERGED_DIR: &str = "/ovl_rmdir_lower_only/merged";

/// `target` in the lower layer, the file `.wh.foo` in it, `target` in the merged
/// view, and the `work` directory that the mount makes in the work layer.
const TARGET_DIR: &str = "/ovl_rmdir_lower_only/lower/target";
const WH_FILE: &str = "/ovl_rmdir_lower_only/lower/target/.wh.foo";
const MERGED_TARGET: &str = "/ovl_rmdir_lower_only/merged/target";
const WORK_WORK: &str = "/ovl_rmdir_lower_only/work/work";

/// `create_dir`: `mkdir(path, 0755)`, which must not fail.
fn create_dir(m: &mut User, path: &str) {
    let made = syscall(MKDIR, &[m.str(path), 0o755]);
    assert!(made >= 0, "mkdir({}) failed: errno={}", path, -made);
}

/// `write_file`: the file is made, `content` is written into it and the
/// descriptor is closed, as the three `CHECK`s of the C.
fn write_file(m: &mut User, path: &str, content: &[u8]) {
    let fd = syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str(path), O_WRONLY | O_CREAT, 0o644],
    );
    assert!(fd >= 0, "open({}) failed: errno={}", path, -fd);

    let data = m.bytes(content);
    let written = syscall(WRITE, &[fd as usize, data.0, content.len()]);
    assert!(written >= 0, "write({}) failed: errno={}", path, -written);

    let closed = syscall(CLOSE, &[fd as usize]);
    assert_eq!(closed, 0, "close({}) failed: errno={}", path, -closed);
}

/// `create_overlay_dirs`: the base, upper, work, lower and merged directories.
fn create_overlay_dirs(m: &mut User) {
    create_dir(m, BASE_DIR);
    create_dir(m, UPPER_DIR);
    create_dir(m, WORK_DIR);
    create_dir(m, LOWER_DIR);
    create_dir(m, MERGED_DIR);
}

/// `opendir`: the `openat` of the directory and the `fstat` of the descriptor
/// that the C library makes with it.
fn opendir(m: &mut User, path: usize) -> isize {
    let fd = syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            path,
            O_RDONLY | O_NONBLOCK | O_CLOEXEC | O_DIRECTORY,
        ],
    );
    if fd >= 0 {
        let st = m.room::<u8>(STAT_SIZE);
        let stated = syscall(FSTAT, &[fd as usize, st.0]);
        assert!(
            stated >= 0,
            "fstat of the directory failed: errno={}",
            -stated
        );
    }
    fd
}

/// `strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0`.
fn is_dot_or_dotdot(name: UPtr<u8>) -> bool {
    (name.holds(b".") && name.at(1).load() == 0) || (name.holds(b"..") && name.at(2).load() == 0)
}

/// `snprintf(child, sizeof(child), "%s/%s", path, entry->d_name)`: writes the
/// path of the child at `out`, and says whether it fits in `PATH_MAX`.
fn put_child(out: UPtr<u8>, path: usize, name: UPtr<u8>) -> bool {
    let mut len = 0;
    let mut i = 0;
    loop {
        let byte = UPtr::<u8>::new(path).at(i).load();
        if byte == 0 {
            break;
        }
        if len < PATH_MAX {
            out.at(len).store(byte);
        }
        len += 1;
        i += 1;
    }
    if len < PATH_MAX {
        out.at(len).store(b'/');
    }
    len += 1;
    let mut i = 0;
    loop {
        let byte = name.at(i).load();
        if byte == 0 {
            break;
        }
        if len < PATH_MAX {
            out.at(len).store(byte);
        }
        len += 1;
        i += 1;
    }
    if len < PATH_MAX {
        out.at(len).store(0);
    }
    len < PATH_MAX
}

/// `remove_tree`: removes `path`, and everything under it when it is a
/// directory. A path that is not there is not an error. Returns 0 on success
/// and -1 on failure, as the C does.
fn remove_tree(m: &mut User, path: usize) -> isize {
    let st = m.room::<u8>(STAT_SIZE);
    let stated = syscall(
        NEWFSTATAT,
        &[AT_FDCWD as usize, path, st.0, AT_SYMLINK_NOFOLLOW],
    );
    if stated < 0 {
        return if stated == -ENOENT { 0 } else { -1 };
    }
    if st.field::<u32>(ST_MODE).load() & S_IFMT != S_IFDIR {
        return if syscall(UNLINK, &[path]) >= 0 { 0 } else { -1 };
    }

    let dir = opendir(m, path);
    if dir < 0 {
        return if syscall(RMDIR, &[path]) >= 0 { 0 } else { -1 };
    }

    // `readdir` until it returns NULL: the buffer of glibc, filled by one
    // `getdents64` after another, and the records that it holds.
    let mut failed = false;
    let entries = m.room::<u8>(DIRENT_BUFFER);
    let mut size = 0;
    let mut offset = 0;
    while !failed {
        if offset == size {
            let count = syscall(GETDENTS64, &[dir as usize, entries.0, DIRENT_BUFFER]);
            if count < 0 {
                failed = true;
                break;
            }
            if count == 0 {
                break;
            }
            size = count as usize;
            offset = 0;
        }
        let name = entries.at(offset + DIRENT_NAME);
        if !is_dot_or_dotdot(name) {
            let child = m.room::<u8>(PATH_MAX);
            if !put_child(child, path, name) || remove_tree(m, child.0) != 0 {
                failed = true;
                break;
            }
        }
        offset += entries.field::<u16>(offset + DIRENT_RECLEN).load() as usize;
    }

    let closed = syscall(CLOSE, &[dir as usize]);
    if closed < 0 {
        return -1;
    }
    if failed {
        return -1;
    }
    if syscall(RMDIR, &[path]) < 0 {
        -1
    } else {
        0
    }
}

/// `mount_overlay_with`: `mount(overlay)` over the three layers, with
/// `extra_options` appended to the options, which must not fail.
fn mount_overlay_with(m: &mut User, extra_options: &str) {
    let options = m.room::<u8>(OPTIONS_SIZE);
    let len = put_text(
        options,
        format_args!(
            "lowerdir={},upperdir={},workdir={}{}",
            LOWER_DIR, UPPER_DIR, WORK_DIR, extra_options
        ),
    );
    options.at(len).store(0);

    let overlay = m.str("overlay");
    let mounted = syscall(MOUNT, &[overlay, m.str(MERGED_DIR), overlay, 0, options.0]);
    assert_eq!(mounted, 0, "mount(overlay) failed: errno={}", -mounted);
}

/// `mount_overlay`: the overlay with the default options.
fn mount_overlay(m: &mut User) {
    mount_overlay_with(m, "");
}

/// `remove_overlay_dirs`: the merged mount point and the upper and work halves
/// of the tree, the tail that every overlay cleanup shares.
fn remove_overlay_dirs(m: &mut User) {
    let removed = syscall(RMDIR, &[m.str(MERGED_DIR)]);
    assert_eq!(
        removed, 0,
        "rmdir({}) failed: errno={}",
        MERGED_DIR, -removed
    );

    let work_work = m.str(WORK_WORK);
    let removed = remove_tree(m, work_work);
    assert_eq!(removed, 0, "remove_tree({}) failed", WORK_WORK);

    let removed = syscall(RMDIR, &[m.str(WORK_DIR)]);
    assert_eq!(removed, 0, "rmdir({}) failed: errno={}", WORK_DIR, -removed);

    let removed = syscall(RMDIR, &[m.str(UPPER_DIR)]);
    assert_eq!(
        removed, 0,
        "rmdir({}) failed: errno={}",
        UPPER_DIR, -removed
    );
}

/// `setup_overlay_tree`: the tree of the overlay, with `target` in the lower
/// layer and the file `.wh.foo` in it.
fn setup_overlay_tree(m: &mut User) {
    create_overlay_dirs(m);

    create_dir(m, TARGET_DIR);
    write_file(m, WH_FILE, b"data");
}

/// `cleanup_overlay_tree`: the file `.wh.foo` and the lower `target` go first, then
/// the rest of the tree and the base directory.
fn cleanup_overlay_tree(m: &mut User) {
    let removed = syscall(UNLINK, &[m.str(WH_FILE)]);
    assert_eq!(removed, 0, "unlink({}) failed: errno={}", WH_FILE, -removed);

    let removed = syscall(RMDIR, &[m.str(TARGET_DIR)]);
    assert_eq!(
        removed, 0,
        "rmdir({}) failed: errno={}",
        TARGET_DIR, -removed
    );

    remove_overlay_dirs(m);

    let removed = syscall(RMDIR, &[m.str(LOWER_DIR)]);
    assert_eq!(
        removed, 0,
        "rmdir({}) failed: errno={}",
        LOWER_DIR, -removed
    );

    let removed = syscall(RMDIR, &[m.str(BASE_DIR)]);
    assert_eq!(removed, 0, "rmdir({}) failed: errno={}", BASE_DIR, -removed);
}

/// `rmdir_lower_only_nonempty`: `rmdir` of the merged `target` fails with
/// `ENOTEMPTY`, although `target` is in the lower layer only.
fn rmdir_lower_only_nonempty(m: &mut User) {
    let removed = syscall(RMDIR, &[m.str(MERGED_TARGET)]);
    assert_eq!(removed, -ENOTEMPTY);
}

/// `setup_init`: the tree is made and the overlay is mounted on it.
fn setup_init(m: &mut User) {
    setup_overlay_tree(m);
    mount_overlay(m);
}

/// `setup_cleanup`: the overlay is unmounted and the tree is removed.
fn setup_cleanup(m: &mut User) {
    let unmounted = syscall(UMOUNT2, &[m.str(MERGED_DIR), 0]);
    assert_eq!(
        unmounted, 0,
        "umount({}) failed: errno={}",
        MERGED_DIR, -unmounted
    );
    cleanup_overlay_tree(m);
}

pub fn main() {
    let mut m = User::new(0x1_0000);
    setup_init(&mut m);
    rmdir_lower_only_nonempty(&mut m);
    setup_cleanup(&mut m);
    exit_group(0)
}
