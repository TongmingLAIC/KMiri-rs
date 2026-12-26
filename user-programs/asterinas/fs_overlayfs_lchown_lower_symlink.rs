//! Asterinas, `fs/overlayfs/lchown_lower_symlink.c`: `lchown` of a symbolic
//! link that is in the lower layer of an overlay changes the owner and group of
//! the link, which still points where it did.
//! From `fs/overlayfs/lchown_lower_symlink.c` (`fs/overlayfs/ovl_common.h`).
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const SYMLINK: usize = 88;
const READLINK: usize = 89;
const LCHOWN: usize = 94;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const GETDENTS64: usize = 217;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;

// The flags of the calls (`fcntl.h`).
const AT_FDCWD: usize = -100isize as usize;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;
const O_RDONLY: usize = 0;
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
const BASE_DIR: &str = "/ovl_lchown_lower_symlink";
const UPPER_DIR: &str = "/ovl_lchown_lower_symlink/upper";
const WORK_DIR: &str = "/ovl_lchown_lower_symlink/work";
const LOWER_DIR: &str = "/ovl_lchown_lower_symlink/lower";
const MERGED_DIR: &str = "/ovl_lchown_lower_symlink/merged";
const WORK_WORK: &str = "/ovl_lchown_lower_symlink/work/work";
const LOWER_LINK: &str = "/ovl_lchown_lower_symlink/lower/link";
const UPPER_LINK: &str = "/ovl_lchown_lower_symlink/upper/link";
const MERGED_LINK: &str = "/ovl_lchown_lower_symlink/merged/link";

const LINK_TARGET: &str = "lower-symlink-target";
const NEW_UID: u32 = 1234;
const NEW_GID: u32 = 1234;
const ST_UID: usize = 28;
const ST_GID: usize = 32;
const TARGET_SIZE: usize = 64;

/// `create_dir`: `mkdir(path, 0755)`, which must succeed.
fn create_dir(m: &mut User, path: &str) {
    assert_eq!(syscall(MKDIR, &[m.str(path), 0o755]), 0);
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

    let target = m.str(LINK_TARGET);
    assert_eq!(syscall(SYMLINK, &[target, m.str(LOWER_LINK)]), 0);
}

fn cleanup_overlay_tree(m: &mut User) {
    let removed = syscall(UNLINK, &[m.str(UPPER_LINK)]);
    assert!(removed == 0 || removed == -ENOENT);
    assert_eq!(syscall(UNLINK, &[m.str(LOWER_LINK)]), 0);

    remove_overlay_dirs(m);
    assert_eq!(syscall(RMDIR, &[m.str(LOWER_DIR)]), 0);
    assert_eq!(syscall(RMDIR, &[m.str(BASE_DIR)]), 0);
}

fn lchown_lower_symlink(m: &mut User) {
    // `char target[64] = { 0 }`: new user memory is zeroed.
    let target = m.room::<u8>(TARGET_SIZE);
    let st = m.room::<u8>(STAT_SIZE);
    let link = m.str(MERGED_LINK);

    let uid = NEW_UID as usize;
    let gid = NEW_GID as usize;
    assert_eq!(syscall(LCHOWN, &[link, uid, gid]), 0);
    let flags = AT_SYMLINK_NOFOLLOW;
    assert_eq!(syscall(NEWFSTATAT, &[AT_FDCWD, link, st.0, flags]), 0);
    assert_eq!(st.field::<u32>(ST_UID).load(), NEW_UID);
    assert_eq!(st.field::<u32>(ST_GID).load(), NEW_GID);
    let len = syscall(READLINK, &[link, target.0, TARGET_SIZE]);
    assert_eq!(len, LINK_TARGET.len() as isize);
    // `strcmp(target, LINK_TARGET) == 0`: the bytes and the 0 after them.
    assert!(target.holds(b"lower-symlink-target\0"));
}

pub fn main() {
    let mut m = User::new(0x40000);
    setup_overlay_tree(&mut m);
    mount_overlay(&mut m);

    lchown_lower_symlink(&mut m);

    assert_eq!(syscall(UMOUNT2, &[m.str(MERGED_DIR), 0]), 0);
    cleanup_overlay_tree(&mut m);
    exit_group(0)
}
