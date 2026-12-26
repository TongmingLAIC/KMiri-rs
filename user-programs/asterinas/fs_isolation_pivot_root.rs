//! Asterinas, `fs/isolation/pivot_root.c`: `pivot_root`, run inside a `chroot`
//! into a bind mount of the whole tree. It fails with `ENOTDIR`, `EINVAL` and
//! `EBUSY` where the new root or `put_old` will not do, and otherwise moves the
//! root to `put_old`; `pivot_root(".", ".")` stacks the old root on the new one;
//! and shared mounts around the new root or `put_old` are refused.
//! From `fs/isolation/pivot_root.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const ACCESS: usize = 21;
const GETCWD: usize = 79;
const CHDIR: usize = 80;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const PIVOT_ROOT: usize = 155;
const CHROOT: usize = 161;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const OPENAT: usize = 257;
const UNSHARE: usize = 272;

// The flags of the calls (`sched.h`, `sys/mount.h`, `fcntl.h`).
const CLONE_NEWNS: usize = 0x2_0000;
const MS_BIND: usize = 0x1000;
const MS_REC: usize = 0x4000;
const MS_PRIVATE: usize = 1 << 18;
const MS_SHARED: usize = 1 << 20;
const MNT_DETACH: usize = 2;
const AT_FDCWD: isize = -100;
const O_WRONLY: usize = 0o1;
const O_CREAT: usize = 0o100;
const F_OK: usize = 0;

// Errors.
const ENOENT: isize = 2;
const EBUSY: isize = 16;
const EEXIST: isize = 17;
const ENOTDIR: isize = 20;
const EINVAL: isize = 22;

// The directory that the test chroots into, the new root of the first test in
// it, and the marker directories and files, which lie on their own `tmpfs`.
const CHROOT_DIR: &str = "/new_root";
const PIVOT_TARGET_DIR: &str = "/second_root";
const OLD_ROOT_MARKER_MNT: &str = "/old_root_marker_mnt";
const OLD_ROOT_MARKER_FILE: &str = "/old_root_marker_mnt/old.txt";
const NEW_ROOT_MARKER_FILE: &str = "/new_root_marker_mnt/new.txt";

// `pivot_root(".", ".")`.
const DOT_PIVOT_DIR: &str = "/pivot_dot_test";
const DOT_EXTRA_DIR: &str = "/extra_dir";
const DOT_EXTRA_MOUNT: &str = "/extra_mount";
const DOT_PIVOT_MARKER_FILE: &str = "/dot_marker.txt";

// The restrictions of mount propagation.
const PROP_CHROOT_DIR: &str = "/pivot_prop_chroot";
const PROP_PRIVATE_CHROOT_DIR: &str = "/pivot_prop_private_chroot";
const PROP_NEW_ROOT_DIR: &str = "/pivot_prop_new_root";
const PROP_PUT_OLD_DIR: &str = "/pivot_prop_new_root/old_root";

/// `ensure_dir`: `mkdir(path, 0755)`, which may find the directory there.
fn ensure_dir(m: &mut User, path: &str) {
    let r = syscall(MKDIR, &[m.str(path), 0o755]);
    assert!(r >= 0 || r == -EEXIST);
}

/// `mount("tmpfs", path, "tmpfs", 0, data)`, with `data` an address; the equal
/// literals are one string.
fn mount_tmpfs(m: &mut User, path: &str, data: usize) -> isize {
    let tmpfs = m.str("tmpfs");
    let path = m.str(path);
    syscall(MOUNT, &[tmpfs, path, tmpfs, 0, data])
}

/// `mount("/", target, NULL, MS_BIND | MS_REC, NULL)`.
fn bind_root(m: &mut User, target: &str) -> isize {
    let root = m.str("/");
    let target = m.str(target);
    syscall(MOUNT, &[root, target, 0, MS_BIND | MS_REC, 0])
}

/// `mount(NULL, target, NULL, propagation, NULL)`.
fn set_propagation(m: &mut User, target: &str, propagation: usize) -> isize {
    syscall(MOUNT, &[0, m.str(target), 0, propagation, 0])
}

/// `chroot(dir)` and `chdir("/")`.
fn chroot(m: &mut User, dir: &str) {
    assert_eq!(syscall(CHROOT, &[m.str(dir)]), 0);
    assert_eq!(syscall(CHDIR, &[m.str("/")]), 0);
}

/// `pivot_root(new_root, put_old)`.
fn pivot_root(m: &mut User, new_root: &str, put_old: &str) -> isize {
    let new_root = m.str(new_root);
    let put_old = m.str(put_old);
    syscall(PIVOT_ROOT, &[new_root, put_old])
}

/// `access(path, F_OK)`.
fn access(m: &mut User, path: &str) -> isize {
    syscall(ACCESS, &[m.str(path), F_OK])
}

/// `open(path, O_CREAT | O_WRONLY, 0644)`.
fn create(m: &mut User, path: &str) -> isize {
    let path = m.str(path);
    syscall(
        OPENAT,
        &[AT_FDCWD as usize, path, O_CREAT | O_WRONLY, 0o644],
    )
}

/// `umount2(path, flags)`.
fn umount2(m: &mut User, path: &str, flags: usize) -> isize {
    syscall(UMOUNT2, &[m.str(path), flags])
}

/// `create_marker`: a file on a `tmpfs` of its own.
fn create_marker(m: &mut User, mount_point: &str, file_path: &str) {
    ensure_dir(m, mount_point);
    let data = m.str("");
    assert!(mount_tmpfs(m, mount_point, data) >= 0);
    let fd = create(m, file_path);
    assert!(fd >= 0);
    assert!(syscall(CLOSE, &[fd as usize]) >= 0);
}

/// `pivot_root`.
fn pivot_root_test(m: &mut User) {
    // Phase 1: a `chroot` with a nested bind mount.
    assert_eq!(syscall(UNSHARE, &[CLONE_NEWNS]), 0);
    ensure_dir(m, CHROOT_DIR);
    assert_eq!(bind_root(m, CHROOT_DIR), 0);

    ensure_dir(m, "/new_root/second_root");

    chroot(m, CHROOT_DIR);

    // Phase 2: prepare `pivot_root`.
    assert_eq!(bind_root(m, PIVOT_TARGET_DIR), 0);

    // The directory where the old root will be placed, with a `tmpfs` on it:
    // `put_old` may be on another filesystem than the new root.
    let put_old = "/second_root/old_root";
    assert_eq!(syscall(MKDIR, &[m.str(put_old), 0o755]), 0);
    assert_eq!(mount_tmpfs(m, put_old, 0), 0);

    create_marker(m, OLD_ROOT_MARKER_MNT, OLD_ROOT_MARKER_FILE);

    let new_root_marker_file = "/second_root/new_root_marker_mnt/new.txt";
    create_marker(m, "/second_root/new_root_marker_mnt", new_root_marker_file);

    // Phase 3: what `pivot_root` refuses. A `new_root` or `put_old` that is not
    // a directory, a `put_old` that is not below the `new_root`, a `new_root`
    // that is no mount root, and the current root.
    assert_eq!(pivot_root(m, new_root_marker_file, put_old), -ENOTDIR);
    assert_eq!(pivot_root(m, "./proc", put_old), -EINVAL);
    assert_eq!(pivot_root(m, "./sys/fs", "./sys/fs"), -EINVAL);
    assert_eq!(pivot_root(m, ".", "./bin"), -EBUSY);

    // Phase 4: `pivot_root` and what it did.
    assert_eq!(pivot_root(m, PIVOT_TARGET_DIR, put_old), 0);

    // The working directory is the new root.
    let cwd = m.room::<u8>(1024);
    assert!(syscall(GETCWD, &[cwd.0, 1024]) >= 0);
    assert!(cwd.holds(b"/\0"));

    assert_eq!(access(m, NEW_ROOT_MARKER_FILE), 0);
    // The old root has been moved, and its marker is no longer at the root.
    assert_eq!(access(m, "/old_root/old_root_marker_mnt/old.txt"), 0);
    assert_eq!(access(m, OLD_ROOT_MARKER_FILE), -ENOENT);

    // Phase 5: clean up.
    let old_root = "/old_root";
    assert_eq!(umount2(m, old_root, MNT_DETACH), 0);
    assert_eq!(umount2(m, old_root, 0), 0);
    assert_eq!(syscall(RMDIR, &[m.str(old_root)]), 0);
}

/// `pivot_root_dot_dot`: `pivot_root(".", ".")`.
fn pivot_root_dot_dot(m: &mut User) {
    assert_eq!(syscall(UNSHARE, &[CLONE_NEWNS]), 0);
    ensure_dir(m, CHROOT_DIR);
    assert_eq!(bind_root(m, CHROOT_DIR), 0);

    chroot(m, CHROOT_DIR);

    // The new root, and another `tmpfs` for a negative case below.
    ensure_dir(m, DOT_PIVOT_DIR);
    assert_eq!(mount_tmpfs(m, DOT_PIVOT_DIR, 0), 0);
    ensure_dir(m, DOT_EXTRA_MOUNT);
    assert_eq!(mount_tmpfs(m, DOT_EXTRA_MOUNT, 0), 0);

    // A marker on the new root.
    let dot_fd = ok(create(m, "/pivot_dot_test/dot_marker.txt"));
    assert_eq!(syscall(CLOSE, &[dot_fd]), 0);

    // The mount point is the new root, with the old root stacked on it.
    assert_eq!(syscall(CHDIR, &[m.str(DOT_PIVOT_DIR)]), 0);
    assert_eq!(pivot_root(m, ".", "."), 0);

    // "/" resolves to the root mount of the process, the new root.
    assert_eq!(access(m, DOT_PIVOT_MARKER_FILE), 0);

    // "." does not reach the old root ..
    let extra_mount_with_dot = ".//extra_mount";
    assert_eq!(access(m, extra_mount_with_dot), -ENOENT);

    // .. but a path with ".." does.
    ensure_dir(m, DOT_EXTRA_DIR);
    let through_extra_dir = "//extra_dir/..//extra_mount";
    assert_eq!(access(m, through_extra_dir), 0);

    // `umount2` resolves "." to the new root.
    assert_eq!(umount2(m, extra_mount_with_dot, MNT_DETACH), -ENOENT);

    // A `tmpfs` on "." hides the old root from ".." until it is unmounted.
    assert_eq!(mount_tmpfs(m, ".", 0), 0);
    assert_eq!(access(m, through_extra_dir), -ENOENT);
    assert_eq!(umount2(m, ".", MNT_DETACH), 0);
    assert_eq!(access(m, through_extra_dir), 0);

    // Now the topmost mount on "." is the old root.
    assert_eq!(umount2(m, ".", MNT_DETACH), 0);

    assert_eq!(access(m, DOT_PIVOT_MARKER_FILE), 0);
}

/// `pivot_root_shared_mounts`.
fn pivot_root_shared_mounts(m: &mut User) {
    assert_eq!(syscall(UNSHARE, &[CLONE_NEWNS]), 0);
    assert_eq!(set_propagation(m, "/", MS_REC | MS_PRIVATE), 0);

    ensure_dir(m, PROP_CHROOT_DIR);
    assert_eq!(bind_root(m, PROP_CHROOT_DIR), 0);
    assert_eq!(set_propagation(m, "/", MS_SHARED), 0);
    chroot(m, PROP_CHROOT_DIR);

    ensure_dir(m, PROP_NEW_ROOT_DIR);
    assert_eq!(mount_tmpfs(m, PROP_NEW_ROOT_DIR, 0), 0);
    ensure_dir(m, PROP_PUT_OLD_DIR);

    // A shared parent of the current root is rejected.
    assert_eq!(pivot_root(m, PROP_NEW_ROOT_DIR, PROP_PUT_OLD_DIR), -EINVAL);

    // A nested bind mount whose parent is private, for the remaining cases.
    ensure_dir(m, PROP_PRIVATE_CHROOT_DIR);
    assert_eq!(bind_root(m, PROP_PRIVATE_CHROOT_DIR), 0);
    chroot(m, PROP_PRIVATE_CHROOT_DIR);

    // A shared parent of `new_root` is rejected.
    assert_eq!(set_propagation(m, "/", MS_SHARED), 0);
    assert_eq!(pivot_root(m, PROP_NEW_ROOT_DIR, PROP_PUT_OLD_DIR), -EINVAL);
    assert_eq!(set_propagation(m, "/", MS_PRIVATE), 0);

    // A shared mount containing `put_old` is rejected.
    assert_eq!(mount_tmpfs(m, PROP_PUT_OLD_DIR, 0), 0);
    assert_eq!(set_propagation(m, PROP_PUT_OLD_DIR, MS_SHARED), 0);
    assert_eq!(pivot_root(m, PROP_NEW_ROOT_DIR, PROP_PUT_OLD_DIR), -EINVAL);
    assert_eq!(set_propagation(m, PROP_PUT_OLD_DIR, MS_PRIVATE), 0);

    // The allowed case last, since it changes the root.
    assert_eq!(set_propagation(m, PROP_NEW_ROOT_DIR, MS_SHARED), 0);
    assert_eq!(pivot_root(m, PROP_NEW_ROOT_DIR, PROP_PUT_OLD_DIR), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);

    pivot_root_test(&mut m);
    pivot_root_dot_dot(&mut m);
    pivot_root_shared_mounts(&mut m);

    exit_group(0)
}
