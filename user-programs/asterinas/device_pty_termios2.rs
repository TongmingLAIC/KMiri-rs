//! Asterinas, `device/pty/termios2.c`: the `termios2` ioctls of a PTY. What is
//! set through the master with `TCSETS2` or `TCSETSW2` is read through the
//! slave, and `TCSETSF2` also flushes the input that is pending on the slave.
//! From `device/pty/termios2.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const WRITE: usize = 1;
const CLOSE: usize = 3;
const POLL: usize = 7;
const IOCTL: usize = 16;
const OPENAT: usize = 257;

// The flags of the calls.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;
const O_NOCTTY: usize = 0x100;
const POLLIN: u16 = 0x001;

// The ioctls of a PTY, and of terminals.
const TIOCGPTN: usize = 0x8004_5430;
const TIOCSPTLCK: usize = 0x4004_5431;
const TIOCGPTPEER: usize = 0x5441;
const TCGETS2: usize = 0x802c_542a;
const TCSETS2: usize = 0x402c_542b;
const TCSETSW2: usize = 0x402c_542c;
const TCSETSF2: usize = 0x402c_542d;
const FIONREAD: usize = 0x541b;

/// `struct termios2`: 44 bytes, with `c_lflag` at 12 and `c_cc` at 17.
const TERMIOS2_SIZE: usize = 44;
const C_LFLAG: usize = 12;
const C_CC: usize = 17;
const ECHO: u32 = 0x8;
const VTIME: usize = 5;
const VMIN: usize = 6;

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6.
const POLLFD_SIZE: usize = 8;
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;

/// `openpty(&master, &slave, NULL, NULL, NULL)`, as the C library makes it: the
/// master of `/dev/ptmx` and the unlocked slave that `TIOCGPTPEER` gives.
fn openpty(m: &mut User) -> (usize, usize) {
    let ptmx = m.str("/dev/ptmx");
    let master = ok(syscall(OPENAT, &[AT_FDCWD as usize, ptmx, O_RDWR, 0]));
    let number = m.value(0i32);
    assert_eq!(syscall(IOCTL, &[master, TIOCGPTN, number.0]), 0);
    let lock = m.value(0i32);
    assert_eq!(syscall(IOCTL, &[master, TIOCSPTLCK, lock.0]), 0);
    let slave = ok(syscall(IOCTL, &[master, TIOCGPTPEER, O_RDWR | O_NOCTTY]));
    (master, slave)
}

/// `ioctl(fd, request, termios)`, which must not fail.
fn termios_ioctl(fd: usize, request: usize, termios: UPtr<u8>) {
    assert!(syscall(IOCTL, &[fd, request, termios.0]) >= 0);
}

/// `ioctl(fd, FIONREAD, &bytes)`, which must not fail: `bytes`.
fn fionread(fd: usize, bytes: UPtr<i32>) -> i32 {
    assert!(syscall(IOCTL, &[fd, FIONREAD, bytes.0]) >= 0);
    bytes.load()
}

/// Sets attributes through the master with `set`, after `change` to `c_lflag`,
/// and reads them through the slave.
fn set_via_master(
    m: &mut User,
    (master, slave): (usize, usize),
    set: usize,
    change: impl Fn(u32) -> u32,
    vmin: u8,
    vtime: u8,
) {
    let termios = m.room::<u8>(TERMIOS2_SIZE);
    let observed = m.room::<u8>(TERMIOS2_SIZE);
    let lflag = termios.field::<u32>(C_LFLAG);

    termios_ioctl(master, TCGETS2, termios);
    lflag.store(change(lflag.load()));
    termios.at(C_CC + VMIN).store(vmin);
    termios.at(C_CC + VTIME).store(vtime);
    termios_ioctl(master, set, termios);

    termios_ioctl(slave, TCGETS2, observed);
    assert_eq!(observed.field::<u32>(C_LFLAG).load(), lflag.load());
    assert_eq!(
        observed.at(C_CC + VMIN).load(),
        termios.at(C_CC + VMIN).load()
    );
    assert_eq!(
        observed.at(C_CC + VTIME).load(),
        termios.at(C_CC + VTIME).load()
    );
}

/// `flush_pending_input`: `TCSETSF2` drops what the slave has not read.
fn flush_pending_input(m: &mut User, (master, slave): (usize, usize)) {
    let termios = m.room::<u8>(TERMIOS2_SIZE);
    let pfd = m.room::<u8>(POLLFD_SIZE);
    pfd.field::<i32>(POLLFD_FD).store(slave as i32);
    pfd.field::<u16>(POLLFD_EVENTS).store(POLLIN);
    let bytes = m.value(0i32);

    let text = m.str("discard\n");
    assert!(syscall(WRITE, &[master, text, 8]) >= 0);
    assert!(syscall(POLL, &[pfd.0, 1, -1isize as usize]) >= 0);
    assert_eq!(pfd.field::<u16>(POLLFD_REVENTS).load(), POLLIN);
    assert_eq!(fionread(slave, bytes), 8);
    termios_ioctl(master, TCGETS2, termios);
    termios_ioctl(master, TCSETSF2, termios);
    assert_eq!(fionread(slave, bytes), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);

    // `setup_open_pty`.
    let pty = openpty(&mut m);

    // `set_termios_via_master` and `set_termios_wait_via_master`.
    set_via_master(&mut m, pty, TCSETS2, |lflag| lflag & !ECHO, 2, 3);
    set_via_master(&mut m, pty, TCSETSW2, |lflag| lflag | ECHO, 4, 5);
    flush_pending_input(&mut m, pty);

    // `setup_cleanup`.
    let (master, slave) = pty;
    assert!(syscall(CLOSE, &[master]) >= 0);
    assert!(syscall(CLOSE, &[slave]) >= 0);

    exit_group(0)
}
