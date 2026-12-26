//! Asterinas, `io/epoll/epoll_err.c`: `epoll` on descriptors that are closed
//! and reused, `EPOLL_CTL_MOD`, edge-triggered and one-shot events, and the
//! `sigsetsize` of `epoll_pwait2`.
//! From `io/epoll/epoll_err.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const DUP: usize = 32;
const EPOLL_WAIT: usize = 232;
const EPOLL_CTL: usize = 233;
const EPOLL_CREATE1: usize = 291;
const PIPE2: usize = 293;
const EPOLL_PWAIT2: usize = 441;

// What `epoll_ctl` does, and the events (`sys/epoll.h`).
const EPOLL_CTL_ADD: usize = 1;
const EPOLL_CTL_DEL: usize = 2;
const EPOLL_CTL_MOD: usize = 3;
const EPOLLIN: u32 = 0x001;
const EPOLLOUT: u32 = 0x004;
const EPOLLONESHOT: u32 = 1 << 30;
const EPOLLET: u32 = 1 << 31;

// Errors.
const ENOENT: isize = 2;
const EBADF: isize = 9;
const EINVAL: isize = 22;

/// `struct epoll_event`: `events` at 0 and `data` at 4; 12 bytes.
const EPOLL_EVENT_SIZE: usize = 12;
const EVENTS: usize = 0;
const DATA_FD: usize = 4;

/// `pipe(fildes)`: the result.
fn pipe(fildes: UPtr<[u32; 2]>) -> isize {
    syscall(PIPE2, &[fildes.0, 0])
}

/// `pipe(fildes)`, which must not fail: the read end and the write end.
fn open_pipe(m: &mut User) -> (usize, usize) {
    let fildes = m.room::<[u32; 2]>(1);
    assert_eq!(pipe(fildes), 0);
    let [rfd, wfd] = fildes.load();
    (rfd as usize, wfd as usize)
}

/// `write(wfd, byte, 1)`, which must not fail.
fn write_byte(m: &mut User, wfd: usize, byte: &str) {
    let byte = m.str(byte);
    assert!(syscall(WRITE, &[wfd, byte, 1]) >= 0);
}

fn close(fd: usize) {
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `ev.events = events; ev.data.fd = fd;`
fn set_event(ev: UPtr<u8>, events: u32, fd: usize) {
    ev.field::<u32>(EVENTS).store(events);
    ev.field::<u32>(DATA_FD).store(fd as u32);
}

/// `epoll_ctl(epfd, op, fd, ev)`.
fn epoll_ctl(epfd: usize, op: usize, fd: usize, ev: usize) -> isize {
    syscall(EPOLL_CTL, &[epfd, op, fd, ev])
}

/// `epoll_wait(epfd, &ev, 1, 0)`.
fn poll(epfd: usize, ev: UPtr<u8>) -> isize {
    syscall(EPOLL_WAIT, &[epfd, ev.0, 1, 0])
}

/// An `epoll` file with the read end of a pipe in it, for `events`.
fn watch(rfd: usize, ev: UPtr<u8>, events: u32) -> usize {
    let epfd = ok(syscall(EPOLL_CREATE1, &[0]));
    set_event(ev, events, rfd);
    assert_eq!(epoll_ctl(epfd, EPOLL_CTL_ADD, rfd, ev.0), 0);
    epfd
}

/// `epoll_add_del`.
fn epoll_add_del(m: &mut User) {
    let ev = m.room::<u8>(EPOLL_EVENT_SIZE);

    let fildes = m.room::<[u32; 2]>(1);
    assert_eq!(pipe(fildes), 0);
    let [rfd, wfd] = fildes.load().map(|fd| fd as usize);
    write_byte(m, wfd, "");

    let epfd = watch(rfd, ev, EPOLLIN);

    // Dup and close.
    let rfd2 = syscall(DUP, &[rfd]) as usize;
    syscall(CLOSE, &[rfd]);

    // No way to operate on closed file descriptors.
    assert_eq!(poll(epfd, ev), 1);
    assert_eq!(ev.field::<u32>(DATA_FD).load(), rfd as u32);
    assert_eq!(epoll_ctl(epfd, EPOLL_CTL_DEL, rfd, 0), -EBADF);
    assert_eq!(epoll_ctl(epfd, EPOLL_CTL_DEL, rfd2, 0), -ENOENT);

    // Old file descriptor and new file.
    assert_eq!(pipe(fildes), 0);
    let [new_rfd, new_wfd] = fildes.load().map(|fd| fd as usize);
    assert_eq!(new_rfd, rfd);
    assert_eq!(epoll_ctl(epfd, EPOLL_CTL_DEL, rfd, 0), -ENOENT);
    assert_eq!(epoll_ctl(epfd, EPOLL_CTL_ADD, rfd, ev.0), 0);
    assert_eq!(epoll_ctl(epfd, EPOLL_CTL_DEL, rfd, 0), 0);
    close(new_rfd);
    close(new_wfd);

    // Old file descriptor and old file.
    assert_eq!(syscall(DUP, &[rfd2]), rfd as isize);
    assert_eq!(epoll_ctl(epfd, EPOLL_CTL_DEL, rfd, 0), 0);

    close(epfd);
    close(rfd);
    close(wfd);
    close(rfd2);
}

/// `epoll_mod`.
fn epoll_mod(m: &mut User) {
    let ev = m.room::<u8>(EPOLL_EVENT_SIZE);
    let buf = m.room::<u8>(1);
    let (rfd, wfd) = open_pipe(m);
    write_byte(m, wfd, "");

    let epfd = watch(rfd, ev, EPOLLOUT);

    // Wait for `EPOLLOUT`.
    assert_eq!(poll(epfd, ev), 0);

    // Modify the events.
    set_event(ev, EPOLLIN, rfd);
    assert_eq!(epoll_ctl(epfd, EPOLL_CTL_MOD, rfd, ev.0), 0);

    // Wait for `EPOLLIN`.
    assert_eq!(poll(epfd, ev), 1);
    assert!(syscall(READ, &[rfd, buf.0, 1]) >= 0);
    assert_eq!(poll(epfd, ev), 0);
    write_byte(m, wfd, "");
    assert_eq!(poll(epfd, ev), 1);

    close(epfd);
    close(rfd);
    close(wfd);
}

/// `epoll_flags_et`: an edge is reported once.
fn epoll_flags_et(m: &mut User) {
    let ev = m.room::<u8>(EPOLL_EVENT_SIZE);
    let (rfd, wfd) = open_pipe(m);

    let epfd = watch(rfd, ev, EPOLLIN | EPOLLET);

    write_byte(m, wfd, "");
    assert_eq!(poll(epfd, ev), 1);

    // Without writing something.
    assert_eq!(poll(epfd, ev), 0);

    write_byte(m, wfd, "");
    assert_eq!(poll(epfd, ev), 1);

    close(epfd);
    close(rfd);
    close(wfd);
}

/// `epoll_flags_oneshot`: one event until the descriptor is armed again.
fn epoll_flags_oneshot(m: &mut User) {
    let ev = m.room::<u8>(EPOLL_EVENT_SIZE);
    let (rfd, wfd) = open_pipe(m);

    let epfd = watch(rfd, ev, EPOLLIN | EPOLLONESHOT);

    write_byte(m, wfd, "");
    assert_eq!(poll(epfd, ev), 1);

    // Without writing something.
    assert_eq!(poll(epfd, ev), 0);

    // After writing something.
    write_byte(m, wfd, "");
    assert_eq!(poll(epfd, ev), 0);

    // After rearming.
    set_event(ev, EPOLLIN | EPOLLONESHOT, rfd);
    assert_eq!(epoll_ctl(epfd, EPOLL_CTL_MOD, rfd, ev.0), 0);
    assert_eq!(poll(epfd, ev), 1);

    close(epfd);
    close(rfd);
    close(wfd);
}

/// `epoll_pwait2_sigsetsize_invalid`.
fn epoll_pwait2_sigsetsize_invalid(m: &mut User) {
    let ev = m.room::<u8>(EPOLL_EVENT_SIZE);
    let ts = m.value([0u64, 0]);
    // `sigset_t` of the C library: 128 bytes, which `sigemptyset` clears.
    let mask = m.value([0u64; 16]);
    let (rfd, wfd) = open_pipe(m);

    let epfd = watch(rfd, ev, EPOLLIN);

    write_byte(m, wfd, "x");

    let pwait2 =
        |mask: usize, size: usize| syscall(EPOLL_PWAIT2, &[epfd, ev.0, 1, ts.0, mask, size]);

    // If `sigmask` is given, `sigsetsize` must be 8.
    assert_eq!(pwait2(mask.0, 0), -EINVAL);
    assert_eq!(pwait2(mask.0, 4), -EINVAL);
    assert_eq!(pwait2(mask.0, 8), 1);
    assert_eq!(pwait2(mask.0, 16), -EINVAL);

    // Otherwise it is ignored.
    assert_eq!(pwait2(0, 0), 1);
    assert_eq!(pwait2(0, 99), 1);

    close(epfd);
    close(rfd);
    close(wfd);
}

pub fn main() {
    let mut m = User::new(0x8000);

    epoll_add_del(&mut m);
    epoll_mod(&mut m);
    epoll_flags_et(&mut m);
    epoll_flags_oneshot(&mut m);
    epoll_pwait2_sigsetsize_invalid(&mut m);

    exit_group(0)
}
