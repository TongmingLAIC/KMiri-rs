//! Asterinas, `fs/pseudofs/pseudo_dev_id.c`: the device number of a pseudo file
//! system has major 0 and a minor that is not 0, differs from mount to mount,
//! and is the same for the files of one mount.
//! From `fs/pseudofs/pseudo_dev_id.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const NEWFSTATAT: usize = 262;

const AT_FDCWD: usize = -100isize as usize;

/// `struct stat`: 144 bytes, with `st_dev` at its start.
const STAT_SIZE: usize = 144;

/// The mount points that are looked at.
const MOUNTS: [&str; 6] = [
    "/proc",
    "/sys",
    "/dev/pts",
    "/sys/fs/cgroup",
    "/sys/kernel/config",
    "/dev",
];

/// `major` of `sys/sysmacros.h`.
fn major(dev: u64) -> u64 {
    ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff)
}

/// `minor` of `sys/sysmacros.h`.
fn minor(dev: u64) -> u64 {
    (dev & 0xff) | ((dev >> 12) & 0xffff_ff00)
}

/// `stat`s the file and gives its `st_dev`; returns 0 or -1.
fn get_dev_id(m: &User, path: &str, dev_id: &mut u64) -> isize {
    // What the call uses is free again when it returns.
    let mut m = *m;
    let st = m.room::<u8>(STAT_SIZE);
    // A device that no file here is on.
    st.field::<u64>(0).store(0xff00);

    if syscall(NEWFSTATAT, &[AT_FDCWD, m.str(path), st.0, 0]) < 0 {
        return -1;
    }

    *dev_id = st.field::<u64>(0).load();

    0
}

fn pseudo_fs_dev_id_major_is_zero(m: &User) {
    let mut dev_id = 0;

    for path in MOUNTS {
        assert_eq!(get_dev_id(m, path, &mut dev_id), 0);
        assert_eq!(major(dev_id), 0, "{path}");
    }
}

fn pseudo_fs_dev_id_minor_is_positive(m: &User) {
    let mut dev_id = 0;

    for path in MOUNTS {
        assert_eq!(get_dev_id(m, path, &mut dev_id), 0);
        assert!(minor(dev_id) > 0, "{path}");
    }
}

fn pseudo_fs_dev_id_unique_per_mount(m: &User) {
    let mut dev_ids = [0; 6];

    for (path, dev_id) in MOUNTS.iter().zip(&mut dev_ids) {
        assert_eq!(get_dev_id(m, path, dev_id), 0);
    }

    // Each pseudo file system has a device number of its own.
    for i in 0..6 {
        for j in i + 1..6 {
            assert_ne!(dev_ids[i], dev_ids[j], "{} {}", MOUNTS[i], MOUNTS[j]);
        }
    }
}

fn pseudo_fs_files_share_same_container_dev_id(m: &User) {
    let mut dev_id_proc_self = 0;
    let mut dev_id_proc_cpuinfo = 0;
    let mut dev_id_sys_kernel = 0;
    let mut dev_id_sys_fs = 0;

    // Files in the same pseudo file system share its device number.
    assert_eq!(get_dev_id(m, "/proc/self", &mut dev_id_proc_self), 0);
    assert_eq!(get_dev_id(m, "/proc/cpuinfo", &mut dev_id_proc_cpuinfo), 0);
    assert_eq!(dev_id_proc_self, dev_id_proc_cpuinfo);

    assert_eq!(get_dev_id(m, "/sys/kernel", &mut dev_id_sys_kernel), 0);
    assert_eq!(get_dev_id(m, "/sys/fs", &mut dev_id_sys_fs), 0);
    assert_eq!(dev_id_sys_kernel, dev_id_sys_fs);
}

pub fn main() {
    let m = User::new(0x8000);
    pseudo_fs_dev_id_major_is_zero(&m);
    pseudo_fs_dev_id_minor_is_positive(&m);
    pseudo_fs_dev_id_unique_per_mount(&m);
    pseudo_fs_files_share_same_container_dev_id(&m);
    exit_group(0)
}
