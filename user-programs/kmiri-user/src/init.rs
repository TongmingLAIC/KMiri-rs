//! What the first process of a system does for a test that is not made to be
//! the first process.
#![forbid(unsafe_code)]

use crate::*;

const CLOSE: usize = 3;
const IOCTL: usize = 16;
const SOCKET: usize = 41;
const WAIT4: usize = 61;
const CHDIR: usize = 80;
const MKDIR: usize = 83;
const SYMLINK: usize = 88;
const CHMOD: usize = 90;
const PRCTL: usize = 157;
const MOUNT: usize = 165;

/// Runs `test` as a command of the system, in a child, as the shell runs the C
/// test; it must exit with 0. `name` is the name of the test's executable file,
/// which `execve` makes the name of the process (`prctl(PR_SET_NAME)`).
pub fn run(name: &str, test: fn()) {
    let mut m = User::new(0x1000);
    let name = m.str(name);
    let child = fork(move || {
        assert_eq!(syscall(PRCTL, &[15, name]), 0);
        test();
        0
    });
    assert!(child > 0);
    let status = m.value(-1i32);
    // Orphans of the test are its children too.
    while syscall(WAIT4, &[usize::MAX, status.0, 0, 0]) != child {}
    assert_eq!(status.load(), 0, "the test failed");
}

/// The mounts of Asterinas' own init script; the test starts in `dir`.
pub fn asterinas(dir: &str) {
    let mut user = User::new(0x1000);
    let m = &mut user;
    let mount = |m: &mut User, kind: &str, source: &str, at: &str| {
        let (kind, source, at) = (m.str(kind), m.str(source), m.str(at));
        syscall(MOUNT, &[source, at, kind, 0, 0])
    };
    assert_eq!(mount(m, "sysfs", "none", "/sys"), 0);
    assert_eq!(mount(m, "proc", "none", "/proc"), 0);
    mount(m, "cgroup2", "none", "/sys/fs/cgroup");
    mount(m, "configfs", "none", "/sys/kernel/config");
    assert_eq!(mount(m, "devtmpfs", "devtmpfs", "/dev"), 0);
    let (pts, shm) = (m.str("/dev/pts"), m.str("/dev/shm"));
    syscall(MKDIR, &[pts, 0o755]);
    syscall(MKDIR, &[shm, 0o755]);
    assert_eq!(mount(m, "tmpfs", "tmpfs", "/dev/shm"), 0);
    assert_eq!(syscall(CHMOD, &[shm, 0o1777]), 0);
    assert_eq!(mount(m, "devpts", "devpts", "/dev/pts"), 0);
    let ptmx = m.str("/dev/pts/ptmx");
    syscall(CHMOD, &[ptmx, 0o666]);
    let (target, link) = (m.str("pts/ptmx"), m.str("/dev/ptmx"));
    syscall(SYMLINK, &[target, link]);
    let ramfs = m.str("/ramfs");
    syscall(MKDIR, &[ramfs, 0o755]);
    let dir = m.str(dir);
    assert_eq!(syscall(CHDIR, &[dir]), 0);
}

/// Mounts a `tmpfs` on `/tmp`, as `/etc/init.d/rcS` of an installed DragonOS does.
/// `size=1g` is what the default, half of the memory, gives on the machine of the
/// native runs, which has 2 GiB.
pub fn dragonos_tmp() {
    let mut m = User::new(0x1000);
    let (tmp, tmpfs) = (m.str("/tmp"), m.str("tmpfs"));
    syscall(MKDIR, &[tmp, 0o755]);
    let size = m.str("size=1g");
    assert_eq!(syscall(MOUNT, &[tmpfs, tmp, tmpfs, 0, size]), 0);
}

/// Brings the network cards of DragonOS up (`eth0` to `eth20`). In an installed
/// system its script `dragon-network` does this, with `ip link set dev .. up`.
pub fn dragonos_network() {
    const SIOCGIFFLAGS: usize = 0x8913;
    const SIOCSIFFLAGS: usize = 0x8914;
    let mut m = User::new(0x1000);
    let fd = ok(syscall(SOCKET, &[2, 2, 0]));
    // `struct ifreq`: the name, then the flags.
    let request = m.room::<u8>(40);
    for card in 0..=20 {
        request.put(&[0; 40]);
        put_text(request, format_args!("eth{card}"));
        if syscall(IOCTL, &[fd, SIOCGIFFLAGS, request.0]) == 0 {
            let flags = request.field::<u16>(16);
            flags.store(flags.load() | 1);
            assert_eq!(syscall(IOCTL, &[fd, SIOCSIFFLAGS, request.0]), 0);
        }
    }
    syscall(CLOSE, &[fd]);
}
