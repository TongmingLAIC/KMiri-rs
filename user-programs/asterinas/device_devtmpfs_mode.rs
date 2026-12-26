//! Asterinas, `device/devtmpfs_mode.c`: the modes of the device nodes that
//! devtmpfs makes for devices whose tests do not exist. `/dev/null`,
//! `/dev/zero` and `/dev/tty` are character devices 1:3, 1:5 and 5:0 with
//! mode 0666; `/dev/console`, `/dev/tty0`, `/dev/tty1` and `/dev/ttyS0` are
//! character devices 5:1, 4:0, 4:1 and 4:64 with the devtmpfs default mode
//! 0600.
//! From `devtmpfs_mode.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const NEWFSTATAT: usize = 262;

// `AT_FDCWD`, the descriptor that stands for the current directory.
const AT_FDCWD: isize = -100;

// The bits of `st_mode` that tell the type of a node (`sys/stat.h`).
const S_IFMT: u32 = 0o170_000;
const S_IFCHR: u32 = 0o020_000;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at 24 and
/// `st_rdev` at 40.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;
const ST_RDEV: usize = 40;

/// A device node: its path, the mode that devtmpfs gives it, and its device
/// number.
#[derive(Clone, Copy)]
struct DeviceNode {
    path: &'static str,
    mode: u32,
    major: u64,
    minor: u64,
}

/// The nodes of the test, with what the test expects of each.
const DEVICE_NODES: [DeviceNode; 7] = [
    // Explicit Linux overrides (non-default mode).
    DeviceNode {
        path: "/dev/null",
        mode: 0o666,
        major: 1,
        minor: 3,
    },
    DeviceNode {
        path: "/dev/zero",
        mode: 0o666,
        major: 1,
        minor: 5,
    },
    DeviceNode {
        path: "/dev/tty",
        mode: 0o666,
        major: 5,
        minor: 0,
    },
    // The devices that fall back to the kernel devtmpfs default (0600).
    DeviceNode {
        path: "/dev/console",
        mode: 0o600,
        major: 5,
        minor: 1,
    },
    DeviceNode {
        path: "/dev/tty0",
        mode: 0o600,
        major: 4,
        minor: 0,
    },
    DeviceNode {
        path: "/dev/tty1",
        mode: 0o600,
        major: 4,
        minor: 1,
    },
    DeviceNode {
        path: "/dev/ttyS0",
        mode: 0o600,
        major: 4,
        minor: 64,
    },
];

/// `makedev` of `sys/sysmacros.h`.
const fn makedev(major: u64, minor: u64) -> u64 {
    (minor & 0xff) | ((major & 0xfff) << 8) | ((minor & !0xff) << 12) | ((major & !0xfff) << 32)
}

/// `test_rdev_and_mode`: every node is a character device with the device
/// number and the permission bits that the table gives.
fn rdev_and_mode(m: &mut User) {
    for node in DEVICE_NODES {
        let st = m.room::<u8>(STAT_SIZE);
        let path = m.str(node.path);
        assert_eq!(syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, st.0, 0]), 0);

        let mode = st.field::<u32>(ST_MODE).load();
        assert_eq!(
            mode & S_IFMT,
            S_IFCHR,
            "{} is not a character device",
            node.path
        );
        assert_eq!(
            st.field::<u64>(ST_RDEV).load(),
            makedev(node.major, node.minor),
            "{} has the wrong device number",
            node.path
        );
        assert_eq!(mode & 0o777, node.mode, "{} has the wrong mode", node.path);
    }
}

pub fn main() {
    let mut m = User::new(0x8000);
    rdev_and_mode(&mut m);
    exit_group(0)
}
