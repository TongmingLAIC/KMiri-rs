//! Asterinas, `device/pty/open_pty.c`: `openpty` gives the master of a PTY
//! pair and the slave that it names. The slave is put into noncanonical
//! mode without echo; a line written to it comes back from the master with the
//! newline turned into CR LF, and a line written to the master comes back from
//! the slave unchanged.
//! From `open_pty.c`.
#![forbid(unsafe_code)]

use core::fmt::{self, Write};

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const IOCTL: usize = 16;
const OPENAT: usize = 257;

// The flags of the calls.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;
const O_NOCTTY: usize = 0x100;

// The ioctls of a PTY master, and the `termios` ioctls.
const TIOCGPTN: usize = 0x8004_5430;
const TIOCSPTLCK: usize = 0x4004_5431;
const TIOCGPTPEER: usize = 0x5441;
const TCGETS: usize = 0x5401;
const TCSETS: usize = 0x5402;

// The bits of `c_lflag` that the test clears, and the two control characters
// that it sets (`termios.h`).
const ICANON: u32 = 0x2;
const ECHO: u32 = 0x8;
const VTIME: usize = 5;
const VMIN: usize = 6;

/// `struct termios` as the kernel has it: 36 bytes, with `c_lflag` at 12 and
/// `c_cc` at 17.
const TERMIOS_SIZE: usize = 36;
const C_LFLAG: usize = 12;
const C_CC: usize = 17;

/// The `char buf[256]` of the test, and the buffer of its `printf`s.
const BUF_SIZE: usize = 256;
const OUT_SIZE: usize = 128;

/// A PTY pair: the master, the slave, and the number that names the slave.
struct Pty {
    master: usize,
    slave: usize,
    number: i32,
}

/// The `n` bytes that a `read` left at `bytes`: what `printf("%.*s", n, buf)`
/// prints.
struct ReadBytes {
    bytes: UPtr<u8>,
    len: usize,
}

impl fmt::Display for ReadBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for i in 0..self.len {
            f.write_char(self.bytes.at(i).load() as char)?;
        }
        Ok(())
    }
}

/// `openpty(&master, &slave, name, NULL, NULL)`, as the C library makes it:
/// the master of `/dev/ptmx`, the unlocked slave that `TIOCGPTPEER` gives, and
/// the number of the slave, which `ptsname_r` reads again for `name`.
fn openpty(m: &mut User) -> Pty {
    let path = m.str("/dev/ptmx");
    let master = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDWR, 0]);
    assert!(master >= 0, "openpty: open /dev/ptmx: {}", -master);
    let master = master as usize;

    // `grantpt`: the number of the slave.
    let number = m.value(0i32);
    let numbered = syscall(IOCTL, &[master, TIOCGPTN, number.0]);
    assert!(numbered >= 0, "openpty: TIOCGPTN: {}", -numbered);

    // `unlockpt`: the slave is not locked.
    let lock = m.value(0i32);
    let unlocked = syscall(IOCTL, &[master, TIOCSPTLCK, lock.0]);
    assert!(unlocked >= 0, "openpty: TIOCSPTLCK: {}", -unlocked);

    // The slave, opened through the master.
    let slave = syscall(IOCTL, &[master, TIOCGPTPEER, O_RDWR | O_NOCTTY]);
    assert!(slave >= 0, "openpty: TIOCGPTPEER: {}", -slave);
    let slave = slave as usize;

    // `ptsname_r`: the number again, for the name of the slave.
    let named = m.value(0i32);
    let name = syscall(IOCTL, &[master, TIOCGPTN, named.0]);
    assert!(name >= 0, "openpty: TIOCGPTN: {}", -name);

    Pty {
        master,
        slave,
        number: named.load(),
    }
}

/// The terminal attributes of the slave as the test sets them: `tcgetattr`,
/// `c_lflag` without `ICANON | ECHO`, `VMIN` 1 and `VTIME` 0, and
/// `tcsetattr(slave, TCSANOW, &term)`. The C library makes `tcsetattr` read
/// the current attributes, set the new ones, and read the result back, into a
/// buffer of its own.
fn set_noncanonical(m: &mut User, slave: usize) {
    let term = m.room::<u8>(TERMIOS_SIZE);
    syscall(IOCTL, &[slave, TCGETS, term.0]);

    let lflag = term.field::<u32>(C_LFLAG).load();
    term.field::<u32>(C_LFLAG).store(lflag & !(ICANON | ECHO));
    term.at(C_CC + VMIN).store(1);
    term.at(C_CC + VTIME).store(0);

    let current = m.room::<u8>(TERMIOS_SIZE);
    syscall(IOCTL, &[slave, TCGETS, current.0]);
    syscall(IOCTL, &[slave, TCSETS, term.0]);
    syscall(IOCTL, &[slave, TCGETS, current.0]);
}

/// `dprintf(fd, text)`: one `write` of the text, as the C library makes it.
fn dprintf(m: &mut User, fd: usize, text: &[u8]) {
    let at = m.bytes(text);
    syscall(WRITE, &[fd, at.0, text.len()]);
}

pub fn main() {
    let mut m = User::new(0x8000);

    let pty = openpty(&mut m);

    // `printf("slave name: %s\n", name)`.
    let out = m.room::<u8>(OUT_SIZE);
    print(out, format_args!("slave name: /dev/pts/{}\n", pty.number));

    // Set the terminal attributes of the slave.
    set_noncanonical(&mut m, pty.slave);

    // Print to the slave, and read it from the master.
    dprintf(&mut m, pty.slave, b"Hello world!\n");
    let buf = m.room::<u8>(BUF_SIZE);
    let n = syscall(READ, &[pty.master, buf.0, BUF_SIZE]);
    if n > 0 {
        let text = ReadBytes {
            bytes: buf,
            len: n as usize,
        };
        print(out, format_args!("read {} bytes from slave: {}", n, text));
    }

    // Write to the master, and read it from the slave.
    dprintf(&mut m, pty.master, b"hello world from master\n");
    let nbuf = m.room::<u8>(BUF_SIZE);
    let nn = syscall(READ, &[pty.slave, nbuf.0, BUF_SIZE]);
    if nn > 0 {
        let text = ReadBytes {
            bytes: nbuf,
            len: nn as usize,
        };
        print(out, format_args!("read {} bytes from master: {}", nn, text));
    }

    syscall(CLOSE, &[pty.master]);
    syscall(CLOSE, &[pty.slave]);

    exit_group(0)
}
