//! Asterinas, `device/pty/close_pty.c`: what closing one end of a PTY pair does
//! to the other. Duplicated descriptors keep the pair alive; after the slave is
//! closed, the master drains what was written and then reads `EIO`; the node of
//! the slave cannot be unlinked and goes with the master; after the master is
//! closed, the slave polls `POLLHUP`, reads end of file, and fails with `EIO` on
//! `FIONREAD` and `write`; and a slave that was closed can be opened again by its
//! name.
//! From `device/pty/close_pty.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const POLL: usize = 7;
const IOCTL: usize = 16;
const DUP: usize = 32;
const UNLINK: usize = 87;
const OPENAT: usize = 257;

// The flags of the calls.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;
const O_NOCTTY: usize = 0x100;

// The ioctls of a PTY, and of terminals.
const TIOCGPTN: usize = 0x8004_5430;
const TIOCSPTLCK: usize = 0x4004_5431;
const TIOCGPTPEER: usize = 0x5441;
const TCGETS: usize = 0x5401;
const TCSETS: usize = 0x5402;
const FIONREAD: usize = 0x541b;

// The events of `poll`.
const POLLIN: u16 = 0x001;
const POLLPRI: u16 = 0x002;
const POLLOUT: u16 = 0x004;
const POLLERR: u16 = 0x008;
const POLLHUP: u16 = 0x010;
const POLLRDNORM: u16 = 0x040;
const POLLRDHUP: u16 = 0x2000;
const POLL_EVENTS: u16 = POLLIN | POLLOUT | POLLRDHUP | POLLPRI | POLLRDNORM;

// Errors.
const EPERM: isize = 1;
const ENOENT: isize = 2;
const EIO: isize = 5;

/// `struct termios` as the kernel has it: 36 bytes, with `c_lflag` at 12 and
/// `c_cc` at 17.
const TERMIOS_SIZE: usize = 36;
const C_LFLAG: usize = 12;
const C_CC: usize = 17;
const ICANON: u32 = 0x2;
const ECHO: u32 = 0x8;
const VTIME: usize = 5;
const VMIN: usize = 6;

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6.
const POLLFD_SIZE: usize = 8;
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;

/// A PTY pair and the name of the slave (`master`, `slave` and `slave_name`).
struct Pty {
    master: usize,
    slave: usize,
    slave_name: usize,
}

/// `openpty(&master, &slave, slave_name, NULL, NULL)`, as the C library makes
/// it: the master of `/dev/ptmx`, the unlocked slave that `TIOCGPTPEER` gives,
/// and the number of the slave, which `ptsname_r` reads again for the name.
fn openpty(m: &mut User) -> Pty {
    let ptmx = m.str("/dev/ptmx");
    let master = ok(syscall(OPENAT, &[AT_FDCWD as usize, ptmx, O_RDWR, 0]));
    let number = m.value(0i32);
    assert_eq!(syscall(IOCTL, &[master, TIOCGPTN, number.0]), 0);
    let lock = m.value(0i32);
    assert_eq!(syscall(IOCTL, &[master, TIOCSPTLCK, lock.0]), 0);
    let slave = ok(syscall(IOCTL, &[master, TIOCGPTPEER, O_RDWR | O_NOCTTY]));
    let number = m.value(0i32);
    assert_eq!(syscall(IOCTL, &[master, TIOCGPTN, number.0]), 0);

    let slave_name = m.room::<u8>(256);
    let len = put_text(slave_name, format_args!("/dev/pts/{}", number.load()));
    slave_name.at(len).store(0);
    Pty {
        master,
        slave,
        slave_name: slave_name.0,
    }
}

/// `open_and_set_slave_raw_mode`. `tcsetattr` of the C library reads the
/// attributes, sets the new ones and reads them back.
fn open_and_set_slave_raw_mode(m: &mut User) -> Pty {
    let pty = openpty(m);

    let term = m.room::<u8>(TERMIOS_SIZE);
    assert_eq!(syscall(IOCTL, &[pty.slave, TCGETS, term.0]), 0);
    let lflag = term.field::<u32>(C_LFLAG);
    lflag.store(lflag.load() & !(ICANON | ECHO));
    term.at(C_CC + VMIN).store(1);
    term.at(C_CC + VTIME).store(0);

    let current = m.room::<u8>(TERMIOS_SIZE);
    syscall(IOCTL, &[pty.slave, TCGETS, current.0]);
    assert_eq!(syscall(IOCTL, &[pty.slave, TCSETS, term.0]), 0);
    syscall(IOCTL, &[pty.slave, TCGETS, current.0]);
    pty
}

/// A `struct pollfd` in user memory.
fn pollfd(m: &mut User, fd: usize, events: u16) -> UPtr<u8> {
    let pfd = m.room::<u8>(POLLFD_SIZE);
    set_fd(pfd, fd);
    pfd.field::<u16>(POLLFD_EVENTS).store(events);
    pfd
}

fn set_fd(pfd: UPtr<u8>, fd: usize) {
    pfd.field::<i32>(POLLFD_FD).store(fd as i32);
}

/// `poll(pfd, 1, -1)`, which must not fail: `revents`.
fn poll(pfd: UPtr<u8>) -> u16 {
    assert!(syscall(POLL, &[pfd.0, 1, -1isize as usize]) >= 0);
    pfd.field::<u16>(POLLFD_REVENTS).load()
}

/// `ioctl(fd, FIONREAD, &bytes)`, which must not fail: `bytes`.
fn fionread(m: &mut User, fd: usize) -> i32 {
    let bytes = m.value(-1i32);
    assert_eq!(syscall(IOCTL, &[fd, FIONREAD, bytes.0]), 0);
    bytes.load()
}

/// `write(fd, buf, count)`: the result.
fn write(fd: usize, buf: UPtr<u8>, count: usize) -> isize {
    syscall(WRITE, &[fd, buf.0, count])
}

/// `read(fd, buf, count)`: the result.
fn read(fd: usize, buf: UPtr<u8>, count: usize) -> isize {
    syscall(READ, &[fd, buf.0, count])
}

fn close(fd: usize) {
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `unlink(path)`: the result.
fn unlink(path: usize) -> isize {
    syscall(UNLINK, &[path])
}

/// `dup_then_closed`: the duplicates keep the pair.
fn dup_then_closed(m: &mut User) {
    let Pty { master, slave, .. } = open_and_set_slave_raw_mode(m);

    let buf = m.value(b'a');

    let dupped_master = ok(syscall(DUP, &[master]));
    let dupped_slave = ok(syscall(DUP, &[slave]));
    close(master);
    close(slave);

    assert!(write(dupped_master, buf, 1) >= 0);
    assert!(write(dupped_slave, buf, 1) >= 0);
    let in_pfd = pollfd(m, dupped_master, POLLIN);
    assert_eq!(poll(in_pfd), POLLIN);
    set_fd(in_pfd, dupped_slave);
    assert_eq!(poll(in_pfd), POLLIN);

    assert_eq!(read(dupped_master, buf, 1), 1);
    assert_eq!(buf.load(), b'a');
    assert_eq!(read(dupped_slave, buf, 1), 1);
    assert_eq!(buf.load(), b'a');

    close(dupped_master);
    close(dupped_slave);
}

/// `close_slave`.
fn close_slave(m: &mut User) {
    let Pty { master, slave, .. } = open_and_set_slave_raw_mode(m);

    let buf = m.value(b'b');
    let pfd = pollfd(m, master, POLL_EVENTS);

    assert!(write(slave, buf, 1) >= 0);
    let in_pfd = pollfd(m, master, POLLIN);
    assert_eq!(poll(in_pfd), POLLIN);

    close(slave);

    assert_eq!(poll(pfd), POLLIN | POLLOUT | POLLHUP | POLLRDNORM);
    assert_eq!(fionread(m, master), 1);
    assert_eq!(read(master, buf, 1), 1);
    assert_eq!(buf.load(), b'b');

    assert_eq!(poll(pfd), POLLOUT | POLLHUP);
    assert_eq!(fionread(m, master), 0);
    assert_eq!(read(master, buf, 1), -EIO);
    assert_eq!(read(master, buf, 0), 0);
    assert_eq!(write(master, buf, 1), 1);

    close(master);
}

/// `unlink_slave`: the node of the slave cannot be unlinked, and goes with the
/// master.
fn unlink_slave(m: &mut User) {
    let Pty {
        master,
        slave,
        slave_name,
    } = open_and_set_slave_raw_mode(m);

    assert_eq!(unlink(slave_name), -EPERM);
    close(slave);
    assert_eq!(unlink(slave_name), -EPERM);

    close(master);

    assert_eq!(unlink(slave_name), -ENOENT);
}

/// `close_master`.
fn close_master(m: &mut User) {
    let Pty {
        master,
        slave,
        slave_name,
    } = open_and_set_slave_raw_mode(m);

    let buf = m.value(b'c');
    let pfd = pollfd(m, slave, POLL_EVENTS);

    assert!(write(master, buf, 1) >= 0);
    let in_pfd = pollfd(m, slave, POLLIN);
    assert_eq!(poll(in_pfd), POLLIN);

    assert_eq!(poll(pfd), POLLIN | POLLOUT | POLLRDNORM);
    assert_eq!(fionread(m, slave), 1);

    close(master);
    assert_eq!(unlink(slave_name), -ENOENT);

    assert_eq!(poll(pfd), POLLIN | POLLOUT | POLLERR | POLLHUP | POLLRDNORM);
    let bytes = m.value(0i32);
    assert_eq!(syscall(IOCTL, &[slave, FIONREAD, bytes.0]), -EIO);
    assert_eq!(read(slave, buf, 1), 0);
    assert_eq!(write(slave, buf, 1), -EIO);
    assert_eq!(write(slave, buf, 0), -EIO);

    close(slave);
}

/// `reopen_slave_after_close`.
fn reopen_slave_after_close(m: &mut User) {
    let Pty {
        master,
        slave,
        slave_name,
    } = open_and_set_slave_raw_mode(m);

    let buf = m.value(b'd');
    let pfd = pollfd(m, master, POLL_EVENTS);
    let in_pfd = pollfd(m, 0, POLLIN);

    close(slave);

    assert_eq!(write(master, buf, 1), 1);

    let open = || ok(syscall(OPENAT, &[AT_FDCWD as usize, slave_name, O_RDWR, 0]));
    let slave = open();
    let slave2 = open();

    set_fd(in_pfd, slave2);
    assert_eq!(poll(in_pfd), POLLIN);
    assert_eq!(fionread(m, slave2), 1);
    assert_eq!(read(slave, buf, 1), 1);
    assert_eq!(buf.load(), b'd');
    assert_eq!(fionread(m, slave), 0);

    assert!(write(slave2, buf, 1) >= 0);
    set_fd(in_pfd, master);
    assert_eq!(poll(in_pfd), POLLIN);
    assert_eq!(poll(pfd), POLLIN | POLLOUT | POLLRDNORM);
    assert_eq!(fionread(m, master), 1);
    assert_eq!(read(master, buf, 1), 1);
    assert_eq!(buf.load(), b'd');

    assert!(write(master, buf, 1) >= 0);
    set_fd(in_pfd, slave);
    assert_eq!(poll(in_pfd), POLLIN);

    assert_eq!(fionread(m, slave), 1);
    assert_eq!(fionread(m, slave2), 1);
    assert_eq!(read(slave2, buf, 1), 1);
    assert_eq!(buf.load(), b'd');
    assert_eq!(fionread(m, slave), 0);
    assert_eq!(fionread(m, slave2), 0);

    close(master);
    close(slave);
    close(slave2);
}

pub fn main() {
    let mut m = User::new(0x8000);

    dup_then_closed(&mut m);
    close_slave(&mut m);
    unlink_slave(&mut m);
    close_master(&mut m);
    reopen_slave_after_close(&mut m);

    exit_group(0)
}
