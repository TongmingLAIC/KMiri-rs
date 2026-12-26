//! Asterinas, `device/pty/pty_packet_mode.c`: the packet mode of a PTY master.
//! `TIOCPKT` and `TIOCGPKT` work on the master alone; data read in packet mode
//! starts with a zero; and the master gets a control packet when `EXTPROC`
//! changes (`TIOCPKT_IOCTL`) or `IXON` is cleared or set (`TIOCPKT_NOSTOP`,
//! `TIOCPKT_DOSTOP`), which also closing the slave does not undo.
//! From `device/pty/pty_packet_mode.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const POLL: usize = 7;
const IOCTL: usize = 16;
const FCNTL: usize = 72;
const OPENAT: usize = 257;

// The flags of the calls.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;
const O_NOCTTY: usize = 0x100;
const O_NONBLOCK: usize = 0x800;
const F_GETFL: usize = 3;
const F_SETFL: usize = 4;

// The ioctls of a PTY, and of terminals.
const TIOCGPTN: usize = 0x8004_5430;
const TIOCSPTLCK: usize = 0x4004_5431;
const TIOCGPTPEER: usize = 0x5441;
const TIOCPKT: usize = 0x5420;
const TIOCGPKT: usize = 0x8004_5438;
const TCGETS: usize = 0x5401;
const TCSETS: usize = 0x5402;

// The control packets.
const TIOCPKT_NOSTOP: u8 = 0x10;
const TIOCPKT_DOSTOP: u8 = 0x20;
const TIOCPKT_IOCTL: u8 = 0x40;

// The events of `poll`.
const POLLIN: u16 = 0x001;
const POLLPRI: u16 = 0x002;
const POLLOUT: u16 = 0x004;
const POLLRDNORM: u16 = 0x040;
const POLLRDHUP: u16 = 0x2000;
const POLL_EVENTS: u16 = POLLIN | POLLOUT | POLLRDHUP | POLLPRI | POLLRDNORM;
/// The `revents` of a master with a control packet, and with data alone.
const CONTROL: u16 = POLLIN | POLLPRI | POLLOUT | POLLRDNORM;
const DATA: u16 = POLLIN | POLLOUT | POLLRDNORM;

// Errors.
const EIO: isize = 5;
const EAGAIN: isize = 11;
const ENOTTY: isize = 25;

/// `struct termios` as the kernel has it: 36 bytes, with `c_iflag` at 0,
/// `c_lflag` at 12 and `c_cc` at 17.
const TERMIOS_SIZE: usize = 36;
const C_IFLAG: usize = 0;
const C_LFLAG: usize = 12;
const C_CC: usize = 17;
const IXON: u32 = 0x400;
const ICANON: u32 = 0x2;
const ECHO: u32 = 0x8;
const EXTPROC: u32 = 0x1_0000;
const VTIME: usize = 5;
const VMIN: usize = 6;
const VSTART: usize = 8;
const VSTOP: usize = 9;

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6.
const POLLFD_SIZE: usize = 8;
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;

const BUF_SIZE: usize = 128;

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

/// `tcgetattr(fd, &term)`, which must not fail: `term`.
fn tcgetattr(m: &mut User, fd: usize) -> UPtr<u8> {
    let term = m.room::<u8>(TERMIOS_SIZE);
    assert_eq!(syscall(IOCTL, &[fd, TCGETS, term.0]), 0);
    term
}

/// `tcsetattr(fd, TCSANOW, term)`, which must not fail: the C library reads the
/// attributes, sets the new ones and reads them back.
fn tcsetattr(m: &mut User, fd: usize, term: UPtr<u8>) {
    let current = m.room::<u8>(TERMIOS_SIZE);
    syscall(IOCTL, &[fd, TCGETS, current.0]);
    assert_eq!(syscall(IOCTL, &[fd, TCSETS, term.0]), 0);
    syscall(IOCTL, &[fd, TCGETS, current.0]);
}

/// Gets the attributes of `fd`, clears the bits `clear` of the flags at
/// `offset`, sets the bits `set`, and sets the attributes.
fn change_flags(m: &mut User, fd: usize, offset: usize, clear: u32, set: u32) {
    let term = tcgetattr(m, fd);
    let flags = term.field::<u32>(offset);
    flags.store((flags.load() & !clear) | set);
    tcsetattr(m, fd, term);
}

/// `poll(&pfd, 1, -1)`, which must not fail: `revents`.
fn poll(pfd: UPtr<u8>) -> u16 {
    assert!(syscall(POLL, &[pfd.0, 1, -1isize as usize]) >= 0);
    pfd.field::<u16>(POLLFD_REVENTS).load()
}

/// `read(fd, buf, count)`: the result.
fn read(fd: usize, buf: UPtr<u8>, count: usize) -> isize {
    syscall(READ, &[fd, buf.0, count])
}

/// `write(fd, "a", 1)`, which must not fail.
fn write_a(m: &mut User, fd: usize) {
    let buf = m.value(b'a');
    assert!(syscall(WRITE, &[fd, buf.0, 1]) >= 0);
}

/// `ioctl(fd, TIOCGPKT, &packet_mode)`: the result.
fn get_packet_mode(fd: usize, packet_mode: UPtr<i32>) -> isize {
    syscall(IOCTL, &[fd, TIOCGPKT, packet_mode.0])
}

/// The global variables of the test.
#[derive(Clone, Copy)]
struct Pty {
    master: usize,
    slave: usize,
    pfd: UPtr<u8>,
}

/// `setup_init`: a pair whose slave neither waits for lines nor echoes and has
/// software flow control.
fn init(m: &mut User) -> Pty {
    let (master, slave) = openpty(m);

    let term = tcgetattr(m, slave);

    // Disable canonical mode and echoing.
    let lflag = term.field::<u32>(C_LFLAG);
    lflag.store(lflag.load() & !(ICANON | ECHO));

    term.at(C_CC + VMIN).store(1);
    term.at(C_CC + VTIME).store(0);

    // Enable software flow control and set the start and stop characters.
    let iflag = term.field::<u32>(C_IFLAG);
    iflag.store(iflag.load() | IXON);
    term.at(C_CC + VSTOP).store(0o23);
    term.at(C_CC + VSTART).store(0o21);

    tcsetattr(m, slave, term);

    let pfd = m.room::<u8>(POLLFD_SIZE);
    pfd.field::<i32>(POLLFD_FD).store(master as i32);
    pfd.field::<u16>(POLLFD_EVENTS).store(POLL_EVENTS);

    Pty { master, slave, pfd }
}

/// `set_get_packet_mode`: the slave has no packet mode.
fn set_get_packet_mode(m: &mut User, pty: Pty) {
    let packet_mode = m.value(-1i32);
    assert!(get_packet_mode(pty.master, packet_mode) >= 0);
    assert_eq!(packet_mode.load(), 0);
    assert_eq!(get_packet_mode(pty.slave, packet_mode), -ENOTTY);

    packet_mode.store(1);
    assert!(syscall(IOCTL, &[pty.master, TIOCPKT, packet_mode.0]) >= 0);
    assert_eq!(
        syscall(IOCTL, &[pty.slave, TIOCPKT, packet_mode.0]),
        -ENOTTY
    );

    assert!(get_packet_mode(pty.master, packet_mode) >= 0);
    assert_eq!(packet_mode.load(), 1);
    assert_eq!(get_packet_mode(pty.slave, packet_mode), -ENOTTY);
}

/// `read_write`: what the master reads starts with a zero.
fn read_write(m: &mut User, pty: Pty) {
    write_a(m, pty.master);
    let read_buf = m.room::<u8>(BUF_SIZE);
    assert_eq!(read(pty.slave, read_buf, BUF_SIZE), 1);
    write_a(m, pty.slave);

    assert_eq!(read(pty.master, read_buf, 1), 1);
    assert_eq!(read_buf.load(), 0);
    assert_eq!(read(pty.master, read_buf, 1), 1);
    assert_eq!(read_buf.load(), 0);
    assert_eq!(read(pty.master, read_buf, BUF_SIZE), 2);
    assert_eq!(read_buf.load(), 0);
    assert_eq!(read_buf.at(1).load(), b'a');
}

/// `pkt_ioctl`: setting or clearing `EXTPROC` on the slave gives the master a
/// `TIOCPKT_IOCTL` packet.
fn pkt_ioctl(m: &mut User, pty: Pty) {
    change_flags(m, pty.slave, C_LFLAG, 0, EXTPROC);

    assert_eq!(poll(pty.pfd), CONTROL);

    let read_buf = m.room::<u8>(BUF_SIZE);
    assert_eq!(read(pty.master, read_buf, BUF_SIZE), 1);
    assert_eq!(read_buf.load(), TIOCPKT_IOCTL);

    change_flags(m, pty.slave, C_LFLAG, EXTPROC, 0);

    write_a(m, pty.slave);
    assert_eq!(poll(pty.pfd), CONTROL);

    assert_eq!(read(pty.master, read_buf, BUF_SIZE), 1);
    assert_eq!(read_buf.load(), TIOCPKT_IOCTL);
    assert_eq!(read(pty.master, read_buf, BUF_SIZE), 2);
    assert_eq!(read_buf.load(), 0);
    assert_eq!(read_buf.at(1).load(), b'a');
}

/// `pkt_nostop`: clearing `IXON` gives a `TIOCPKT_NOSTOP` packet.
fn pkt_nostop(m: &mut User, pty: Pty) {
    change_flags(m, pty.slave, C_IFLAG, IXON, 0);

    assert_eq!(poll(pty.pfd), CONTROL);

    write_a(m, pty.slave);
    let read_buf = m.room::<u8>(BUF_SIZE);
    assert_eq!(read(pty.master, read_buf, BUF_SIZE), 1);
    assert_eq!(read_buf.load(), TIOCPKT_NOSTOP);

    assert_eq!(poll(pty.pfd), DATA);
    assert_eq!(read(pty.master, read_buf, BUF_SIZE), 2);
    assert_eq!(read_buf.at(1).load(), b'a');
}

/// `pkt_dostop`: setting `IXON` gives a `TIOCPKT_DOSTOP` packet.
fn pkt_dostop(m: &mut User, pty: Pty) {
    change_flags(m, pty.slave, C_IFLAG, 0, IXON);

    assert_eq!(poll(pty.pfd), CONTROL);

    let read_buf = m.room::<u8>(BUF_SIZE);
    assert_eq!(read(pty.master, read_buf, BUF_SIZE), 1);
    assert_eq!(read_buf.load(), TIOCPKT_DOSTOP);
}

/// `close_and_reopen_slave`: closing the slave does not reset the packet
/// status. Returns the pair with the new slave.
fn close_and_reopen_slave(m: &mut User, pty: Pty) -> Pty {
    change_flags(m, pty.slave, C_LFLAG, 0, EXTPROC);

    assert_eq!(poll(pty.pfd), CONTROL);

    assert_eq!(syscall(CLOSE, &[pty.slave]), 0);

    let packet_mode = m.value(0i32);
    assert!(get_packet_mode(pty.master, packet_mode) >= 0);
    assert_eq!(packet_mode.load(), 1);

    let slave = ok(syscall(IOCTL, &[pty.master, TIOCGPTPEER, 0]));
    assert!(get_packet_mode(pty.master, packet_mode) >= 0);
    assert_eq!(packet_mode.load(), 1);

    let buf = m.room::<u8>(BUF_SIZE);
    assert_eq!(read(pty.master, buf, BUF_SIZE), 1);
    assert_eq!(buf.load(), TIOCPKT_IOCTL);

    Pty { slave, ..pty }
}

/// `no_data_read`: `EAGAIN` while the slave is open, `EIO` once it is closed.
fn no_data_read(m: &mut User, pty: Pty) {
    let flags = ok(syscall(FCNTL, &[pty.master, F_GETFL, 0]));
    assert!(syscall(FCNTL, &[pty.master, F_SETFL, flags | O_NONBLOCK]) >= 0);

    let buf = m.room::<u8>(1);
    assert_eq!(read(pty.master, buf, 1), -EAGAIN);
    assert_eq!(syscall(CLOSE, &[pty.slave]), 0);
    assert_eq!(read(pty.master, buf, 1), -EIO);
}

pub fn main() {
    let mut m = User::new(0x8000);

    let pty = init(&mut m);
    set_get_packet_mode(&mut m, pty);
    read_write(&mut m, pty);
    pkt_ioctl(&mut m, pty);
    pkt_nostop(&mut m, pty);
    pkt_dostop(&mut m, pty);
    let pty = close_and_reopen_slave(&mut m, pty);
    no_data_read(&mut m, pty);

    // `setup_cleanup`.
    assert!(syscall(CLOSE, &[pty.master]) >= 0);

    exit_group(0)
}
