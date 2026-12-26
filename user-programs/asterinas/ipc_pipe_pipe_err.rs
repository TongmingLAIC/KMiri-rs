//! Asterinas, `ipc/pipe/pipe_err.c`: what the ends of a pipe return when the
//! other end is closed, with and without data in the pipe, what `poll` reports
//! on each end, that zero-length reads and writes succeed, and that
//! zero-length positional reads and writes fail with `ESPIPE`.
//! From `pipe_err.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const POLL: usize = 7;
const PREAD64: usize = 17;
const PWRITE64: usize = 18;
const PIPE2: usize = 293;
const PREADV: usize = 295;
const PWRITEV: usize = 296;

// The signal that the setup ignores, and the errors that the test expects.
const SIGPIPE: usize = 13;
const SIG_IGN: usize = 1;
const SA_RESTART: usize = 0x1000_0000;
const EBADF: isize = 9;
const EPIPE: isize = 32;
const ESPIPE: isize = 29;

// `struct pollfd`: `fd`, `events`, `revents`.
const POLLFD_SIZE: usize = 8;
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;

const POLLIN: u16 = 0x001;
const POLLOUT: u16 = 0x004;
const POLLERR: u16 = 0x008;
const POLLHUP: u16 = 0x010;
/// `POLL_MASK` of the C.
const POLL_MASK: u16 = POLLIN | POLLOUT | POLLERR | POLLHUP;

/// `char buf[8] = { 0 }`.
const ZERO8: [u8; 8] = [0; 8];

/// `signal(SIGPIPE, SIG_IGN)`, as the C library makes it.
fn ignore_sigpipe(m: &mut User) {
    let act = m.room::<[usize; 4]>(1);
    let old = m.room::<[usize; 4]>(1);
    sigaction(SIGPIPE, act, SIG_IGN, SA_RESTART, 1 << (SIGPIPE - 1), old.0);
}

/// `"hello"` in user memory, for `write(fd, "hello", 5)`.
fn hello(m: &mut User) -> UPtr<u8> {
    m.bytes(b"hello")
}

/// `test_close_without_data_then_read`.
fn test_close_without_data_then_read(m: &mut User) {
    let fildes = m.room::<i32>(2);
    let buf = m.bytes(&ZERO8);

    assert_eq!(syscall(PIPE2, &[fildes.0, 0]), 0);
    let read_end = fildes.at(0).load() as usize;
    let write_end = fildes.at(1).load() as usize;

    assert_eq!(syscall(CLOSE, &[write_end]), 0);

    assert_eq!(syscall(READ, &[read_end, buf.0, 8]), 0);
    assert_eq!(syscall(WRITE, &[read_end, buf.0, 8]), -EBADF);

    assert_eq!(syscall(READ, &[read_end, buf.0, 0]), 0);
    assert_eq!(syscall(WRITE, &[read_end, buf.0, 0]), -EBADF);

    assert_eq!(syscall(CLOSE, &[read_end]), 0);
}

/// `test_close_without_data_then_write`.
fn test_close_without_data_then_write(m: &mut User) {
    let fildes = m.room::<i32>(2);
    let buf = m.bytes(&ZERO8);

    assert_eq!(syscall(PIPE2, &[fildes.0, 0]), 0);
    let read_end = fildes.at(0).load() as usize;
    let write_end = fildes.at(1).load() as usize;

    assert_eq!(syscall(CLOSE, &[read_end]), 0);

    assert_eq!(syscall(READ, &[write_end, buf.0, 8]), -EBADF);
    assert_eq!(syscall(WRITE, &[write_end, buf.0, 8]), -EPIPE);

    assert_eq!(syscall(READ, &[write_end, buf.0, 0]), -EBADF);
    assert_eq!(syscall(WRITE, &[write_end, buf.0, 0]), 0);

    assert_eq!(syscall(CLOSE, &[write_end]), 0);
}

/// `test_close_with_data_then_read`.
fn test_close_with_data_then_read(m: &mut User) {
    let fildes = m.room::<i32>(2);
    let buf = m.bytes(&ZERO8);

    assert_eq!(syscall(PIPE2, &[fildes.0, 0]), 0);
    let read_end = fildes.at(0).load() as usize;
    let write_end = fildes.at(1).load() as usize;

    assert_eq!(syscall(WRITE, &[write_end, hello(m).0, 5]), 5);
    assert_eq!(syscall(CLOSE, &[write_end]), 0);

    assert_eq!(syscall(READ, &[read_end, buf.0, 2]), 2);
    assert!(buf.holds(b"he"));
    assert_eq!(syscall(READ, &[read_end, buf.0, 8]), 3);
    assert!(buf.holds(b"llo"));

    assert_eq!(syscall(READ, &[read_end, buf.0, 8]), 0);
    assert_eq!(syscall(WRITE, &[read_end, buf.0, 8]), -EBADF);

    assert_eq!(syscall(READ, &[read_end, buf.0, 0]), 0);
    assert_eq!(syscall(WRITE, &[read_end, buf.0, 0]), -EBADF);

    assert_eq!(syscall(CLOSE, &[read_end]), 0);
}

/// `test_close_with_data_then_write`.
fn test_close_with_data_then_write(m: &mut User) {
    let fildes = m.room::<i32>(2);
    let buf = m.bytes(&ZERO8);

    assert_eq!(syscall(PIPE2, &[fildes.0, 0]), 0);
    let read_end = fildes.at(0).load() as usize;
    let write_end = fildes.at(1).load() as usize;

    assert_eq!(syscall(WRITE, &[write_end, hello(m).0, 5]), 5);
    assert_eq!(syscall(CLOSE, &[read_end]), 0);

    assert_eq!(syscall(READ, &[write_end, buf.0, 8]), -EBADF);
    assert_eq!(syscall(WRITE, &[write_end, buf.0, 8]), -EPIPE);

    assert_eq!(syscall(READ, &[write_end, buf.0, 0]), -EBADF);
    assert_eq!(syscall(WRITE, &[write_end, buf.0, 0]), 0);

    assert_eq!(syscall(CLOSE, &[write_end]), 0);
}

/// `test_poll_basic`.
fn test_poll_basic(m: &mut User) {
    let fildes = m.room::<i32>(2);
    let buf = m.room::<u8>(8);
    let pfd = m.room::<u8>(POLLFD_SIZE);
    pfd.put(&[0; POLLFD_SIZE]);
    pfd.field::<u16>(POLLFD_EVENTS).store(POLL_MASK);

    assert_eq!(syscall(PIPE2, &[fildes.0, 0]), 0);
    let read_end = fildes.at(0).load() as usize;
    let write_end = fildes.at(1).load() as usize;

    pfd.field::<i32>(POLLFD_FD).store(read_end as i32);
    let ready = syscall(POLL, &[pfd.0, 1, 0]);
    assert!(ready >= 0);
    assert_eq!(pfd.field::<u16>(POLLFD_REVENTS).load() & POLL_MASK, 0);

    pfd.field::<i32>(POLLFD_FD).store(write_end as i32);
    let ready = syscall(POLL, &[pfd.0, 1, 0]);
    assert!(ready >= 0);
    assert_eq!(pfd.field::<u16>(POLLFD_REVENTS).load() & POLL_MASK, POLLOUT);

    assert_eq!(syscall(WRITE, &[write_end, hello(m).0, 5]), 5);

    pfd.field::<i32>(POLLFD_FD).store(read_end as i32);
    let ready = syscall(POLL, &[pfd.0, 1, 0]);
    assert!(ready >= 0);
    assert_eq!(pfd.field::<u16>(POLLFD_REVENTS).load() & POLL_MASK, POLLIN);

    pfd.field::<i32>(POLLFD_FD).store(write_end as i32);
    let ready = syscall(POLL, &[pfd.0, 1, 0]);
    assert!(ready >= 0);
    assert_eq!(pfd.field::<u16>(POLLFD_REVENTS).load() & POLL_MASK, POLLOUT);

    assert_eq!(syscall(READ, &[read_end, buf.0, 8]), 5);

    pfd.field::<i32>(POLLFD_FD).store(read_end as i32);
    let ready = syscall(POLL, &[pfd.0, 1, 0]);
    assert!(ready >= 0);
    assert_eq!(pfd.field::<u16>(POLLFD_REVENTS).load() & POLL_MASK, 0);

    pfd.field::<i32>(POLLFD_FD).store(write_end as i32);
    let ready = syscall(POLL, &[pfd.0, 1, 0]);
    assert!(ready >= 0);
    assert_eq!(pfd.field::<u16>(POLLFD_REVENTS).load() & POLL_MASK, POLLOUT);

    assert_eq!(syscall(CLOSE, &[read_end]), 0);
    assert_eq!(syscall(CLOSE, &[write_end]), 0);
}

/// `test_close_first_then_poll`.
fn test_close_first_then_poll(m: &mut User) {
    let fildes = m.room::<i32>(2);
    let pfd = m.room::<u8>(POLLFD_SIZE);
    pfd.put(&[0; POLLFD_SIZE]);
    pfd.field::<u16>(POLLFD_EVENTS).store(POLLIN | POLLOUT);

    assert_eq!(syscall(PIPE2, &[fildes.0, 0]), 0);
    let read_end = fildes.at(0).load() as usize;
    let write_end = fildes.at(1).load() as usize;

    assert_eq!(syscall(WRITE, &[write_end, hello(m).0, 5]), 5);
    assert_eq!(syscall(CLOSE, &[read_end]), 0);

    pfd.field::<i32>(POLLFD_FD).store(write_end as i32);
    let ready = syscall(POLL, &[pfd.0, 1, 0]);
    assert!(ready >= 0);
    assert_eq!(
        pfd.field::<u16>(POLLFD_REVENTS).load() & POLL_MASK,
        POLLOUT | POLLERR
    );

    assert_eq!(syscall(CLOSE, &[write_end]), 0);
}

/// `test_close_second_then_poll`.
fn test_close_second_then_poll(m: &mut User) {
    let fildes = m.room::<i32>(2);
    let buf = m.room::<u8>(8);
    let pfd = m.room::<u8>(POLLFD_SIZE);
    pfd.put(&[0; POLLFD_SIZE]);
    pfd.field::<u16>(POLLFD_EVENTS).store(POLLIN | POLLOUT);

    assert_eq!(syscall(PIPE2, &[fildes.0, 0]), 0);
    let read_end = fildes.at(0).load() as usize;
    let write_end = fildes.at(1).load() as usize;

    assert_eq!(syscall(WRITE, &[write_end, hello(m).0, 5]), 5);
    assert_eq!(syscall(CLOSE, &[write_end]), 0);

    pfd.field::<i32>(POLLFD_FD).store(read_end as i32);
    let ready = syscall(POLL, &[pfd.0, 1, 0]);
    assert!(ready >= 0);
    assert_eq!(
        pfd.field::<u16>(POLLFD_REVENTS).load() & POLL_MASK,
        POLLIN | POLLHUP
    );

    assert_eq!(syscall(READ, &[read_end, buf.0, 8]), 5);
    assert!(buf.holds(b"hello"));

    pfd.field::<i32>(POLLFD_FD).store(read_end as i32);
    let ready = syscall(POLL, &[pfd.0, 1, 0]);
    assert!(ready >= 0);
    assert_eq!(pfd.field::<u16>(POLLFD_REVENTS).load() & POLL_MASK, POLLHUP);

    assert_eq!(syscall(CLOSE, &[read_end]), 0);
}

/// `test_zero_reads_always_succeed`.
fn test_zero_reads_always_succeed(m: &mut User) {
    let fildes = m.room::<i32>(2);
    let buf = m.bytes(b"z");

    assert_eq!(syscall(PIPE2, &[fildes.0, 0]), 0);
    let read_end = fildes.at(0).load() as usize;
    let write_end = fildes.at(1).load() as usize;

    assert_eq!(syscall(READ, &[read_end, buf.0, 0]), 0);

    assert_eq!(syscall(WRITE, &[write_end, buf.0, 1]), 1);
    assert_eq!(syscall(READ, &[read_end, buf.0, 0]), 0);

    assert_eq!(syscall(CLOSE, &[read_end]), 0);
}

/// `test_zero_writes_always_succeed`.
fn test_zero_writes_always_succeed(m: &mut User) {
    let fildes = m.room::<i32>(2);
    let buf = m.bytes(b"z");

    assert_eq!(syscall(PIPE2, &[fildes.0, 0]), 0);
    let read_end = fildes.at(0).load() as usize;
    let write_end = fildes.at(1).load() as usize;

    assert_eq!(syscall(WRITE, &[write_end, buf.0, 0]), 0);

    assert_eq!(syscall(CLOSE, &[read_end]), 0);
    assert_eq!(syscall(WRITE, &[write_end, buf.0, 0]), 0);

    assert_eq!(syscall(CLOSE, &[write_end]), 0);
}

/// `test_zero_length_positional_io_fails_on_pipe`.
fn test_zero_length_positional_io_fails_on_pipe(m: &mut User) {
    let fildes = m.room::<i32>(2);
    let buf = m.bytes(b"z");
    // `struct iovec iov = { .iov_base = buf, .iov_len = 0 }`.
    let iov = m.room::<usize>(2);
    iov.at(0).store(buf.0);
    iov.at(1).store(0);

    assert_eq!(syscall(PIPE2, &[fildes.0, 0]), 0);
    let read_end = fildes.at(0).load() as usize;
    let write_end = fildes.at(1).load() as usize;

    assert_eq!(syscall(PREAD64, &[read_end, buf.0, 0, 3]), -ESPIPE);
    assert_eq!(syscall(PREAD64, &[write_end, buf.0, 0, 3]), -ESPIPE);
    assert_eq!(syscall(PWRITE64, &[write_end, buf.0, 0, 3]), -ESPIPE);
    assert_eq!(syscall(PWRITE64, &[read_end, buf.0, 0, 3]), -ESPIPE);
    assert_eq!(syscall(PREADV, &[read_end, 0, 0, 3, 0]), -ESPIPE);
    assert_eq!(syscall(PREADV, &[write_end, 0, 0, 3, 0]), -ESPIPE);
    assert_eq!(syscall(PWRITEV, &[write_end, 0, 0, 3, 0]), -ESPIPE);
    assert_eq!(syscall(PWRITEV, &[read_end, 0, 0, 3, 0]), -ESPIPE);
    assert_eq!(syscall(PREADV, &[read_end, iov.0, 1, 3, 0]), -ESPIPE);
    assert_eq!(syscall(PREADV, &[write_end, iov.0, 1, 3, 0]), -ESPIPE);
    assert_eq!(syscall(PWRITEV, &[write_end, iov.0, 1, 3, 0]), -ESPIPE);
    assert_eq!(syscall(PWRITEV, &[read_end, iov.0, 1, 3, 0]), -ESPIPE);

    assert_eq!(syscall(CLOSE, &[read_end]), 0);
    assert_eq!(syscall(CLOSE, &[write_end]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    ignore_sigpipe(&mut m);
    test_close_without_data_then_read(&mut m);
    test_close_without_data_then_write(&mut m);
    test_close_with_data_then_read(&mut m);
    test_close_with_data_then_write(&mut m);
    test_poll_basic(&mut m);
    test_close_first_then_poll(&mut m);
    test_close_second_then_poll(&mut m);
    test_zero_reads_always_succeed(&mut m);
    test_zero_writes_always_succeed(&mut m);
    test_zero_length_positional_io_fails_on_pipe(&mut m);
    exit_group(0)
}
