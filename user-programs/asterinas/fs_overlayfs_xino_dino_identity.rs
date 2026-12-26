//! Asterinas, `fs/overlayfs/xino_dino_identity.c`: the identity of files in a
//! non-samefs overlay mounted with `xino=on`. The lower layer lies on its own
//! `tmpfs`. The merged files share one `st_dev`, which is not that of the lower
//! file; `getdents64` of the merged directory reports the inode numbers that
//! `stat` reports, the same on every pass; and a copy-up does not change
//! `st_ino` or `st_dev`.
//! From `fs/overlayfs/xino_dino_identity.c` (`fs/overlayfs/ovl_common.h`).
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
const GETDENTS64: usize = 217;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;

// The flags of the calls (`fcntl.h`, `unistd.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 0o1;
const O_CREAT: usize = 0o100;
const O_NONBLOCK: usize = 0o4000;
const O_DIRECTORY: usize = 0o200000;
const O_CLOEXEC: usize = 0o2000000;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;
const AT_EMPTY_PATH: usize = 0x1000;
const SEEK_SET: usize = 0;

// Errors.
const ENOENT: isize = 2;

/// `struct stat` of the x86-64 ABI: 144 bytes.
const STAT_SIZE: usize = 144;
const ST_DEV: usize = 0;
const ST_INO: usize = 8;
const ST_MODE: usize = 24;
const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;

/// One record of `getdents64`: `d_ino` at 0, `d_reclen` at 16, `d_name` at 19.
const DIRENT_INO: usize = 0;
const DIRENT_RECLEN: usize = 16;
const DIRENT_NAME: usize = 19;
const DIRENT_BUF_SIZE: usize = 4096;

/// `PATH_MAX`, the buffer of glibc's `readdir`, and the `options[256]` of
/// `mount_overlay_with`.
const PATH_MAX: usize = 4096;
const READDIR_BUFFER: usize = 32 * 1024;
const OPTIONS_SIZE: usize = 256;

const LOWER_CONTENT: &[u8] = b"lower-data";

// The layout of the overlay tree.
const LOWER_BASE: &str = "/ovl_xino_lower";
const BASE_DIR: &str = "/ovl_xino_identity";
const LOWER_DIR: &str = "/ovl_xino_lower/lower";
const UPPER_DIR: &str = "/ovl_xino_identity/upper";
const WORK_DIR: &str = "/ovl_xino_identity/work";
const MERGED_DIR: &str = "/ovl_xino_identity/merged";
const WORK_WORK: &str = "/ovl_xino_identity/work/work";

const LOWER_LFILE: &str = "/ovl_xino_lower/lower/lfile";
const LOWER_LDIR: &str = "/ovl_xino_lower/lower/ldir";
const LOWER_INNER: &str = "/ovl_xino_lower/lower/ldir/inner";
const UPPER_UFILE: &str = "/ovl_xino_identity/upper/ufile";
const UPPER_LFILE: &str = "/ovl_xino_identity/upper/lfile";
const MERGED_LFILE: &str = "/ovl_xino_identity/merged/lfile";
const MERGED_UFILE: &str = "/ovl_xino_identity/merged/ufile";
const MERGED_LDIR: &str = "/ovl_xino_identity/merged/ldir";

/// `open(path, flags, mode)`.
fn open(m: &mut User, path: &str, flags: usize, mode: usize) -> isize {
    syscall(OPENAT, &[AT_FDCWD as usize, m.str(path), flags, mode])
}

/// `stat(path, &st)`, which must not fail: `st_dev` and `st_ino`.
fn stat(m: &mut User, path: &str) -> (u64, u64) {
    let st = m.room::<u8>(STAT_SIZE);
    let path = m.str(path);
    assert_eq!(syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, st.0, 0]), 0);
    (
        st.field::<u64>(ST_DEV).load(),
        st.field::<u64>(ST_INO).load(),
    )
}

/// `create_dir`: `mkdir(path, 0755)`, which must not fail.
fn create_dir(m: &mut User, path: &str) {
    assert!(syscall(MKDIR, &[m.str(path), 0o755]) >= 0);
}

/// `write_file`: the file is made, `content` is written into it and the
/// descriptor is closed.
fn write_file(m: &mut User, path: &str, content: &[u8]) {
    let fd = open(m, path, O_WRONLY | O_CREAT, 0o644);
    assert!(fd >= 0);
    let data = m.bytes(content);
    assert!(syscall(WRITE, &[fd as usize, data.0, content.len()]) >= 0);
    assert!(syscall(CLOSE, &[fd as usize]) >= 0);
}

/// `mount(source, target, fstype, 0, options)`, which must not fail.
fn mount(m: &mut User, source: &str, target: &str, options: usize) {
    let source = m.str(source);
    let target = m.str(target);
    assert!(syscall(MOUNT, &[source, target, source, 0, options]) >= 0);
}

/// `mount_overlay_with`: the overlay over the three layers, with
/// `extra_options` appended to the options.
fn mount_overlay_with(m: &mut User, extra_options: &str) {
    let options = m.room::<u8>(OPTIONS_SIZE);
    let len = put_text(
        options,
        format_args!("lowerdir={LOWER_DIR},upperdir={UPPER_DIR},workdir={WORK_DIR}{extra_options}"),
    );
    options.at(len).store(0);
    mount(m, "overlay", MERGED_DIR, options.0);
}

/// `umount(path)`, which must not fail.
fn umount(m: &mut User, path: &str) {
    assert!(syscall(UMOUNT2, &[m.str(path), 0]) >= 0);
}

/// `unlink(path)`, which must not fail.
fn unlink(m: &mut User, path: &str) {
    assert!(syscall(UNLINK, &[m.str(path)]) >= 0);
}

/// `rmdir(path)`, which must not fail.
fn rmdir(m: &mut User, path: &str) {
    assert!(syscall(RMDIR, &[m.str(path)]) >= 0);
}

/// What one pass over the merged directory found: the inode numbers of the
/// names that the test looks at, and how often each name was there.
#[derive(Clone, Copy, Default)]
struct MergedDinos {
    lfile: u64,
    ufile: u64,
    ldir: u64,
    parent: u64,
    lfile_count: u32,
    ufile_count: u32,
    ldir_count: u32,
    parent_count: u32,
}

/// `strcmp(name, expected) == 0`.
fn is_name(name: UPtr<u8>, expected: &[u8]) -> bool {
    name.holds(expected) && name.at(expected.len()).load() == 0
}

/// `scan_merged_dinos`: reads the merged directory to its end; `None` where the
/// C returns -1.
fn scan_merged_dinos(m: &mut User) -> Option<MergedDinos> {
    let mut out = MergedDinos::default();

    let fd = open(m, MERGED_DIR, O_RDONLY | O_DIRECTORY, 0);
    if fd < 0 {
        return None;
    }
    let fd = fd as usize;

    let buf = m.room::<u8>(DIRENT_BUF_SIZE);
    loop {
        let nread = syscall(GETDENTS64, &[fd, buf.0, DIRENT_BUF_SIZE]);
        if nread < 0 {
            syscall(CLOSE, &[fd]);
            return None;
        }
        if nread == 0 {
            break;
        }

        let mut pos = 0;
        while pos < nread as usize {
            let ino = buf.field::<u64>(pos + DIRENT_INO).load();
            let name = buf.at(pos + DIRENT_NAME);

            if is_name(name, b"lfile") {
                out.lfile = ino;
                out.lfile_count += 1;
            } else if is_name(name, b"ufile") {
                out.ufile = ino;
                out.ufile_count += 1;
            } else if is_name(name, b"ldir") {
                out.ldir = ino;
                out.ldir_count += 1;
            } else if is_name(name, b"..") {
                out.parent = ino;
                out.parent_count += 1;
            }

            pos += buf.field::<u16>(pos + DIRENT_RECLEN).load() as usize;
        }
    }

    if syscall(CLOSE, &[fd]) < 0 {
        return None;
    }
    Some(out)
}

/// `opendir`: the `openat` of the directory and the `fstat` of the descriptor
/// that the C library makes with it.
fn opendir(m: &mut User, path: usize) -> isize {
    let flags = O_RDONLY | O_NONBLOCK | O_CLOEXEC | O_DIRECTORY;
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, flags]);
    if fd >= 0 {
        let st = m.room::<u8>(STAT_SIZE);
        let empty = m.str("");
        assert!(syscall(NEWFSTATAT, &[fd as usize, empty, st.0, AT_EMPTY_PATH]) >= 0);
    }
    fd
}

/// `snprintf(child, sizeof(child), "%s/%s", path, name)`: writes the path of
/// the child at `out`, and says whether it fits in `PATH_MAX`.
fn put_child(out: UPtr<u8>, path: usize, name: UPtr<u8>) -> bool {
    let mut len = 0;
    let mut push = |byte: u8| {
        if len < PATH_MAX {
            out.at(len).store(byte);
        }
        len += 1;
    };
    for part in [UPtr::<u8>::new(path), name] {
        let mut i = 0;
        while part.at(i).load() != 0 {
            push(part.at(i).load());
            i += 1;
        }
        // The separator after the path, and the end after the name.
        push(if part.0 == path { b'/' } else { 0 });
    }
    len <= PATH_MAX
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
    let dir = dir as usize;

    // `readdir` until it returns NULL: one `getdents64` after another into the
    // buffer of glibc, and the records that it holds.
    let entries = m.room::<u8>(READDIR_BUFFER);
    loop {
        let count = syscall(GETDENTS64, &[dir, entries.0, READDIR_BUFFER]);
        if count < 0 {
            syscall(CLOSE, &[dir]);
            return -1;
        }
        if count == 0 {
            break;
        }
        let mut offset = 0;
        while offset < count as usize {
            let name = entries.at(offset + DIRENT_NAME);
            if !is_name(name, b".") && !is_name(name, b"..") {
                let child = m.room::<u8>(PATH_MAX);
                if !put_child(child, path, name) || remove_tree(m, child.0) != 0 {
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
    if syscall(RMDIR, &[path]) == 0 {
        0
    } else {
        -1
    }
}

/// `remove_overlay_dirs`: the merged mount point and the upper and work halves
/// of the tree.
fn remove_overlay_dirs(m: &mut User) {
    rmdir(m, MERGED_DIR);
    let work_work = m.str(WORK_WORK);
    assert!(remove_tree(m, work_work) >= 0);
    rmdir(m, WORK_DIR);
    rmdir(m, UPPER_DIR);
}

/// `setup_overlay_tree`: the two `tmpfs` and the layers on them.
fn setup_overlay_tree(m: &mut User) {
    create_dir(m, LOWER_BASE);
    create_dir(m, BASE_DIR);

    mount(m, "tmpfs", LOWER_BASE, 0);
    mount(m, "tmpfs", BASE_DIR, 0);

    create_dir(m, LOWER_DIR);
    create_dir(m, UPPER_DIR);
    create_dir(m, WORK_DIR);
    create_dir(m, MERGED_DIR);

    write_file(m, LOWER_LFILE, LOWER_CONTENT);
    create_dir(m, LOWER_LDIR);
    write_file(m, LOWER_INNER, b"inner-data");
    write_file(m, UPPER_UFILE, b"upper-data");
}

/// `cleanup_overlay_tree`.
fn cleanup_overlay_tree(m: &mut User) {
    unlink(m, UPPER_UFILE);
    // `lfile` reached the upper layer through copy-up.
    unlink(m, UPPER_LFILE);

    remove_overlay_dirs(m);

    unlink(m, LOWER_LFILE);
    unlink(m, LOWER_INNER);
    rmdir(m, LOWER_LDIR);
    rmdir(m, LOWER_DIR);
}

/// `xino_publishes_uniform_dev_and_encoded_ino`.
fn xino_publishes_uniform_dev_and_encoded_ino(m: &mut User) {
    let (lfile_dev, lfile_ino) = stat(m, MERGED_LFILE);
    let (ufile_dev, _) = stat(m, MERGED_UFILE);
    let (ldir_dev, _) = stat(m, MERGED_LDIR);
    let (lower_dev, lower_ino) = stat(m, LOWER_LFILE);

    assert_eq!(lfile_dev, ufile_dev);
    assert_eq!(ufile_dev, ldir_dev);
    assert_ne!(lfile_dev, lower_dev);

    assert_ne!(lfile_ino, lower_ino);
}

/// `dino_matches_stat_and_is_stable`.
fn dino_matches_stat_and_is_stable(m: &mut User) {
    let (_, lfile_ino) = stat(m, MERGED_LFILE);
    let (_, ufile_ino) = stat(m, MERGED_UFILE);
    let (_, ldir_ino) = stat(m, MERGED_LDIR);
    let (_, root_ino) = stat(m, MERGED_DIR);

    let first_pass = scan_merged_dinos(m);
    assert!(first_pass.is_some());
    let second_pass = scan_merged_dinos(m);
    assert!(second_pass.is_some());
    let (first, second) = (first_pass.unwrap(), second_pass.unwrap());

    assert_eq!(first.lfile_count, 1);
    assert_eq!(first.ufile_count, 1);
    assert_eq!(first.ldir_count, 1);
    assert_eq!(first.parent_count, 1);
    assert_eq!(second.lfile_count, 1);
    assert_eq!(second.ufile_count, 1);
    assert_eq!(second.ldir_count, 1);
    assert_eq!(second.parent_count, 1);

    assert_eq!(first.lfile, lfile_ino);
    assert_eq!(first.ufile, ufile_ino);
    assert_eq!(first.ldir, ldir_ino);
    assert_eq!(first.parent, root_ino);

    assert_eq!(second.lfile, first.lfile);
    assert_eq!(second.ufile, first.ufile);
    assert_eq!(second.ldir, first.ldir);
    assert_eq!(second.parent, first.parent);
}

/// `ino_stable_across_copyup`.
fn ino_stable_across_copyup(m: &mut User) {
    let buf = m.room::<u8>(16);
    let (before_dev, before_ino) = stat(m, MERGED_LFILE);

    let fd = ok(open(m, MERGED_LFILE, O_WRONLY, 0));
    assert!(syscall(LSEEK, &[fd, 0, SEEK_SET]) >= 0);
    let h = m.bytes(b"H");
    assert_eq!(syscall(WRITE, &[fd, h.0, 1]), 1);
    assert_eq!(syscall(CLOSE, &[fd]), 0);

    let (after_dev, after_ino) = stat(m, MERGED_LFILE);
    assert_eq!(after_ino, before_ino);
    assert_eq!(after_dev, before_dev);

    let fd = ok(open(m, MERGED_LFILE, O_RDONLY, 0));
    assert_eq!(
        syscall(READ, &[fd, buf.0, 16]),
        LOWER_CONTENT.len() as isize
    );
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert!(buf.holds(b"Hower-data"));
}

/// `setup_cleanup`: the overlay and the two `tmpfs` are taken down.
fn cleanup(m: &mut User) {
    umount(m, MERGED_DIR);
    cleanup_overlay_tree(m);
    umount(m, BASE_DIR);
    umount(m, LOWER_BASE);
    rmdir(m, BASE_DIR);
    rmdir(m, LOWER_BASE);
}

pub fn main() {
    let mut m = User::new(0x4_0000);

    setup_overlay_tree(&mut m);
    mount_overlay_with(&mut m, ",xino=on");

    xino_publishes_uniform_dev_and_encoded_ino(&mut m);
    dino_matches_stat_and_is_stable(&mut m);
    ino_stable_across_copyup(&mut m);

    cleanup(&mut m);
    exit_group(0)
}
