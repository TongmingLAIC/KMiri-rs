//! Asterinas, `fs/mount/mount_move.c`: a mount cannot be moved into its own
//! subtree. A `tmpfs` is mounted on `/tmp/move_mount_root` and another on its
//! `child`; `mount(.., MS_MOVE)` of the root onto itself, onto that child and
//! onto `child/target` then fails with `ELOOP`, and the two mounts are taken
//! down again.
//! From `fs/mount/mount_move.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const MKDIR: usize = 83;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const UNSHARE: usize = 272;

// The flags of the calls (`sched.h`, `sys/mount.h`).
const CLONE_NEWNS: usize = 0x2_0000;
const MS_MOVE: usize = 0x2000;

// The errors that the test expects.
const EEXIST: isize = 17;
const ELOOP: isize = 40;

/// The three paths of the test.
const MOVE_ROOT: &str = "/tmp/move_mount_root";
const MOVE_CHILD: &str = "/tmp/move_mount_root/child";
const MOVE_TARGET: &str = "/tmp/move_mount_root/child/target";

/// `ensure_dir`: `mkdir(path, 0755)`, which may find the directory there.
fn ensure_dir(path: usize) {
    let r = syscall(MKDIR, &[path, 0o755]);
    assert!(r >= 0 || r == -EEXIST, "mkdir: {}", r);
}

/// `move_mount_rejects_descendant_target`.
fn move_mount_rejects_descendant_target(m: &mut User) {
    let root = m.str(MOVE_ROOT);
    let child = m.str(MOVE_CHILD);
    let target = m.str(MOVE_TARGET);

    assert_eq!(syscall(UNSHARE, &[CLONE_NEWNS]), 0);

    ensure_dir(root);
    // The two equal literals of the C are one string in its binary, so the
    // source and the filesystem type are both `tmpfs`.
    let tmpfs = m.str("tmpfs");
    assert_eq!(syscall(MOUNT, &[tmpfs, root, tmpfs, 0, 0]), 0);

    ensure_dir(child);
    assert_eq!(syscall(MOUNT, &[tmpfs, child, tmpfs, 0, 0]), 0);

    ensure_dir(target);

    assert_eq!(syscall(MOUNT, &[root, root, 0, MS_MOVE, 0]), -ELOOP);
    assert_eq!(syscall(MOUNT, &[root, child, 0, MS_MOVE, 0]), -ELOOP);
    assert_eq!(syscall(MOUNT, &[root, target, 0, MS_MOVE, 0]), -ELOOP);

    assert_eq!(syscall(UMOUNT2, &[child, 0]), 0);
    assert_eq!(syscall(UMOUNT2, &[root, 0]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    move_mount_rejects_descendant_target(&mut m);
    exit_group(0)
}
