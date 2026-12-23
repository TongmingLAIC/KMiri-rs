//! Asterinas: a file, a pipe, and the kernel's command line in procfs, which the
//! program mounts itself; a while in user mode, where interrupts arrive.
#![forbid(unsafe_code)]

use kmiri_user::*;

const READ: usize = 0;
const WRITE: usize = 1;
const OPEN: usize = 2;
const LSEEK: usize = 8;
const MKDIR: usize = 83;
const MOUNT: usize = 165;
const PIPE2: usize = 293;

const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const EBADF: isize = 9;

/// How the command line starts and ends, whatever the machine puts between.
const CMDLINE: [&[u8]; 2] = [
    b"SHELL=/bin/sh LOGNAME=root HOME=/ USER=root PATH=/bin:/benchmark ",
    b"-- sh -l\n",
];

/// `read(fd, .., text.len())` brings `text`.
fn reads(m: &mut User, fd: usize, text: &[u8]) {
    let got = m.room::<u8>(0x100);
    assert_eq!(syscall(READ, &[fd, got.0, 0x100]), text.len() as isize);
    assert!(got.holds(text));
}

pub fn main() {
    let mut m = User::new(0x1000);
    let text = m.bytes(b"hello\n");
    let fd = ok(syscall(
        OPEN,
        &[m.str("/hello.txt"), O_RDWR | O_CREAT, 0o644],
    ));
    assert_eq!(syscall(WRITE, &[fd, text.0, 6]), 6);
    assert_eq!(syscall(WRITE, &[fd + 1, text.0, 6]), -EBADF);
    spin(200);
    assert_eq!(syscall(LSEEK, &[fd, 0, 0]), 0);
    reads(&mut m, fd, b"hello\n");

    let fds = m.room::<i32>(2);
    assert_eq!(syscall(PIPE2, &[fds.0, 0]), 0);
    let [reader, writer] = [fds.load(), fds.at(1).load()].map(|fd| ok(fd as isize));
    assert_eq!(syscall(WRITE, &[writer, text.0, 6]), 6);
    reads(&mut m, reader, b"hello\n");

    let (at, kind) = (m.str("/proc"), m.str("proc"));
    assert_eq!(syscall(MKDIR, &[at, 0o555]), 0);
    assert_eq!(syscall(MOUNT, &[kind, at, kind, 0, 0]), 0);
    let cmdline = ok(syscall(OPEN, &[m.str("/proc/cmdline"), 0, 0]));
    let line = m.room::<u8>(0x100);
    let len = ok(syscall(READ, &[cmdline, line.0, 0x100]));
    assert!(line.holds(CMDLINE[0]) && line.at(len - CMDLINE[1].len()).holds(CMDLINE[1]));
    exit_group(0)
}
