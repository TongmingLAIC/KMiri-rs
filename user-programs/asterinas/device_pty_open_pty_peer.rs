//! Asterinas, `device/pty/open_pty_peer.c`: a `devpts` mounted on a directory
//! of `/tmp` has a `ptmx` whose master answers `TIOCGPTPEER` with a descriptor
//! of the slave that the mount shows under the number that `TIOCGPTN` gave:
//! `fstat` of that descriptor and `stat` of the path agree on `st_dev` and
//! `st_ino`.
//! From `open_pty_peer.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const IOCTL: usize = 16;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;

// The flags of the calls.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;

// The ioctls of a PTY master.
const TIOCGPTN: usize = 0x8004_5430;
const TIOCSPTLCK: usize = 0x4004_5431;
const TIOCGPTPEER: usize = 0x5441;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_dev` at 0 and `st_ino`
/// at 8.
const STAT_SIZE: usize = 144;
const ST_DEV: usize = 0;
const ST_INO: usize = 8;

/// The mount point of the test.
const DEVPTS_MOUNT: &str = "/tmp/devpts-peer";

/// `char slave_path[128]`.
const SLAVE_PATH_SIZE: usize = 128;

/// What `setup_mount_devpts` leaves for the test and for `setup_cleanup`: the
/// mount point, the master of the PTY, and the path of its slave in the mount.
struct Devpts {
    mount_point: usize,
    master: usize,
    slave_path: UPtr<u8>,
}

/// `setup_mount_devpts`: the mount, its `ptmx`, the number of the slave, and
/// the path that names it.
fn mount_devpts(m: &mut User) -> Devpts {
    // The two equal literals of the C are one string in its binary, so the
    // source and the filesystem type are both `devpts`.
    let devpts = m.str("devpts");
    let mount_point = m.str(DEVPTS_MOUNT);

    let made = syscall(MKDIR, &[mount_point, 0o755]);
    assert!(made >= 0, "mkdir: {}", -made);

    let mounted = syscall(MOUNT, &[devpts, mount_point, devpts, 0, 0]);
    assert!(mounted >= 0, "mount: {}", -mounted);

    let ptmx_path = m.str("/tmp/devpts-peer/ptmx");
    let master = syscall(OPENAT, &[AT_FDCWD as usize, ptmx_path, O_RDWR, 0]);
    assert!(master >= 0, "open ptmx: {}", -master);
    let master = master as usize;

    let index = m.value(0i32);
    let numbered = syscall(IOCTL, &[master, TIOCGPTN, index.0]);
    assert!(numbered >= 0, "TIOCGPTN: {}", -numbered);

    // `sprintf(slave_path, DEVPTS_MOUNT "/%d", index)`.
    let slave_path = m.room::<u8>(SLAVE_PATH_SIZE);
    let len = put_text(
        slave_path,
        format_args!("/tmp/devpts-peer/{}", index.load()),
    );
    slave_path.at(len).store(0);

    let lock = m.value(0i32);
    let unlocked = syscall(IOCTL, &[master, TIOCSPTLCK, lock.0]);
    assert!(unlocked >= 0, "TIOCSPTLCK: {}", -unlocked);

    Devpts {
        mount_point,
        master,
        slave_path,
    }
}

/// `test_open_peer_from_master_mount`.
fn open_peer_from_master_mount(m: &mut User, d: &Devpts) {
    let peer = syscall(IOCTL, &[d.master, TIOCGPTPEER, O_RDWR]);
    assert!(peer >= 0, "TIOCGPTPEER: {}", -peer);
    let peer = peer as usize;

    let peer_stat = m.room::<u8>(STAT_SIZE);
    assert_eq!(syscall(FSTAT, &[peer, peer_stat.0]), 0);

    let path_stat = m.room::<u8>(STAT_SIZE);
    path_stat.put(&[0xff; STAT_SIZE]);
    assert_eq!(
        syscall(
            NEWFSTATAT,
            &[AT_FDCWD as usize, d.slave_path.0, path_stat.0, 0]
        ),
        0
    );
    let peer_dev = peer_stat.field::<u64>(ST_DEV).load();
    let peer_ino = peer_stat.field::<u64>(ST_INO).load();
    let path_dev = path_stat.field::<u64>(ST_DEV).load();
    let path_ino = path_stat.field::<u64>(ST_INO).load();
    assert!(
        peer_dev == path_dev && peer_ino == path_ino,
        "the peer and the path of the slave are not the same inode"
    );

    assert_eq!(syscall(CLOSE, &[peer]), 0);
}

/// `setup_cleanup`.
fn cleanup(d: &Devpts) {
    assert_eq!(syscall(CLOSE, &[d.master]), 0);
    assert_eq!(syscall(UMOUNT2, &[d.mount_point, 0]), 0);
    assert_eq!(syscall(RMDIR, &[d.mount_point]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let devpts = mount_devpts(&mut m);
    open_peer_from_master_mount(&mut m, &devpts);
    cleanup(&devpts);
    exit_group(0)
}
