//! DragonOS, `tcp_listen_poll_semantics.cc`: a listening TCP socket reports
//! `POLLIN` only while a connection is pending: `poll` returns 0 before a
//! connection arrives and again after it is accepted, and returns 1 when one
//! is pending. The readiness is recomputed on every call, so a `POLLHUP` that
//! an interface notification left on the socket between `bind` and `listen`
//! is gone after `listen`, whether the notification came from closing another
//! listener or from a background poll.
//! From `tcp_listen_poll_semantics.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const POLL: usize = 7;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const ACCEPT: usize = 43;
const BIND: usize = 49;
const LISTEN: usize = 50;
const GETSOCKNAME: usize = 51;
const CLOCK_NANOSLEEP: usize = 230;

// Errors.
const EINTR: isize = 4;

// Address families, socket types, and the backlog of `listen`.
const AF_INET: usize = 2;
const SOCK_STREAM: usize = 1;
const IPPROTO_TCP: usize = 6;
const SOMAXCONN: usize = 4096;

// What `poll` asks for, and what a listening socket never reports.
const POLLIN: i16 = 0x001;
const POLLERR: i16 = 0x008;
const POLLHUP: i16 = 0x010;

/// `CLOCK_REALTIME`, which `usleep` sleeps on.
const CLOCK_REALTIME: usize = 0;

/// `htonl(INADDR_LOOPBACK)`: 127.0.0.1, in network byte order.
const INADDR_LOOPBACK: [u8; 4] = [127, 0, 0, 1];

/// `struct sockaddr`: `sa_family` at 0.
const SA_FAMILY: usize = 0;
/// `struct sockaddr_in`: `sin_port` at 2, `sin_addr` at 4, 16 bytes.
const SOCKADDR_IN: usize = 16;
const SIN_PORT: usize = 2;
const SIN_ADDR: usize = 4;

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6; 8 bytes.
const POLLFD_SIZE: usize = 8;
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;

/// `NewTcpSocket()`: `socket(AF_INET, SOCK_STREAM, IPPROTO_TCP)`.
fn new_tcp_socket() -> isize {
    syscall(SOCKET, &[AF_INET, SOCK_STREAM, IPPROTO_TCP])
}

/// `LoopbackAddr(port)`: `sockaddr_in addr {}`, with the loopback address and
/// `port` in network byte order.
fn loopback_addr(m: &mut User, port: u16) -> UPtr<u8> {
    let addr = m.room::<u8>(SOCKADDR_IN);
    addr.field::<u16>(SA_FAMILY).store(AF_INET as u16);
    addr.field::<u16>(SIN_PORT).store(port.to_be());
    addr.at(SIN_ADDR).put(&INADDR_LOOPBACK);
    addr
}

/// `BindLoopback(fd)`: binds `fd` to 127.0.0.1:0 and returns the port that the
/// kernel chose, in host byte order.
fn bind_loopback(m: &mut User, fd: isize) -> u16 {
    let addr = loopback_addr(m, 0);
    let result = syscall(BIND, &[fd as usize, addr.0, SOCKADDR_IN]);
    assert_eq!(result, 0, "bind(127.0.0.1:0) failed: errno={}", -result);

    // `sockaddr_in bound {}; socklen_t len = sizeof(bound);`
    let bound = m.room::<u8>(SOCKADDR_IN);
    let len = m.value(SOCKADDR_IN as u32);
    let result = syscall(GETSOCKNAME, &[fd as usize, bound.0, len.0]);
    assert_eq!(result, 0, "getsockname failed: errno={}", -result);
    u16::from_be(bound.field::<u16>(SIN_PORT).load())
}

/// `struct PollOutcome`: what `poll` returned, and the `revents` it left.
struct PollOutcome {
    ret: isize,
    revents: i16,
}

/// `PollFd(fd, events, timeout_ms)`: polls `fd` for `events`, and repeats the
/// call while it fails with `EINTR`.
fn poll_fd(m: &mut User, fd: isize, events: i16, timeout_ms: usize) -> PollOutcome {
    // `pollfd pfd = {fd, events, 0}`.
    let pfd = m.room::<u8>(POLLFD_SIZE);
    pfd.field::<i32>(POLLFD_FD).store(fd as i32);
    pfd.field::<i16>(POLLFD_EVENTS).store(events);
    pfd.field::<i16>(POLLFD_REVENTS).store(0);
    let ret = loop {
        let ret = syscall(POLL, &[pfd.0, 1, timeout_ms]);
        if ret != -EINTR {
            break ret;
        }
    };
    PollOutcome {
        ret,
        revents: pfd.field::<i16>(POLLFD_REVENTS).load(),
    }
}

/// `ExpectNoHangup(outcome)`: a listening socket never reports `POLLHUP` or
/// `POLLERR`.
fn expect_no_hangup(outcome: &PollOutcome) {
    assert_eq!(
        outcome.revents & POLLHUP,
        0,
        "revents={:#x}",
        outcome.revents
    );
    assert_eq!(
        outcome.revents & POLLERR,
        0,
        "revents={:#x}",
        outcome.revents
    );
}

/// `ConnectTo(port)`: a new socket, connected to 127.0.0.1:`port`.
fn connect_to(m: &mut User, port: u16) -> isize {
    let connector = new_tcp_socket();
    assert!(connector >= 0, "socket failed: errno={}", -connector);

    let addr = loopback_addr(m, port);
    let result = syscall(CONNECT, &[connector as usize, addr.0, SOCKADDR_IN]);
    assert_eq!(
        result, 0,
        "connect(127.0.0.1:{port}) failed: errno={}",
        -result
    );
    connector
}

/// `TcpListenPollSemantics.ListenerPollAroundAccept`.
fn listener_poll_around_accept(m: &mut User) {
    let listener = new_tcp_socket();
    assert!(listener >= 0, "socket failed: errno={}", -listener);
    let port = bind_loopback(m, listener);
    assert_ne!(port, 0);
    let result = syscall(LISTEN, &[listener as usize, SOMAXCONN]);
    assert_eq!(result, 0, "listen failed: errno={}", -result);

    let before = poll_fd(m, listener, POLLIN, 0);
    assert_eq!(before.ret, 0, "no pending connection: poll must return 0");
    expect_no_hangup(&before);

    let connector = connect_to(m, port);

    let pending = poll_fd(m, listener, POLLIN, 2000);
    assert_eq!(
        pending.ret, 1,
        "a pending connection must make the listener ready"
    );
    assert_ne!(
        pending.revents & POLLIN,
        0,
        "revents={:#x}",
        pending.revents
    );
    expect_no_hangup(&pending);

    let accepted = syscall(ACCEPT, &[listener as usize, 0, 0]);
    assert!(accepted >= 0, "accept failed: errno={}", -accepted);

    let after = poll_fd(m, listener, POLLIN, 0);
    assert_eq!(after.ret, 0, "after accept the listener must not be ready");
    expect_no_hangup(&after);

    // `~FdGuard accepted`, `~FdGuard connector`, `~FdGuard listener`.
    syscall(CLOSE, &[accepted as usize]);
    syscall(CLOSE, &[connector as usize]);
    syscall(CLOSE, &[listener as usize]);
}

/// `TcpListenPollSemantics.StaleHangupClearedAfterListen`.
fn stale_hangup_cleared_after_listen(m: &mut User) {
    let target = new_tcp_socket();
    assert!(target >= 0, "socket(target) failed: errno={}", -target);
    let port = bind_loopback(m, target);
    assert_ne!(port, 0);

    {
        let other = new_tcp_socket();
        assert!(other >= 0, "socket(other) failed: errno={}", -other);
        assert_ne!(bind_loopback(m, other), 0);
        let result = syscall(LISTEN, &[other as usize, SOMAXCONN]);
        assert_eq!(result, 0, "listen(other) failed: errno={}", -result);
        // `~FdGuard other`, at the end of the block: closing a listening socket
        // makes the interface notify every bound socket, `target` among them.
        syscall(CLOSE, &[other as usize]);
    }

    let result = syscall(LISTEN, &[target as usize, SOMAXCONN]);
    assert_eq!(result, 0, "listen(target) failed: errno={}", -result);

    let outcome = poll_fd(m, target, POLLIN, 0);
    assert_eq!(
        outcome.ret, 0,
        "listen must clear the POLLHUP of the bind window"
    );
    expect_no_hangup(&outcome);

    let connector = connect_to(m, port);
    let pending = poll_fd(m, target, POLLIN, 2000);
    assert_eq!(pending.ret, 1, "the accept readiness path must still work");
    assert_ne!(
        pending.revents & POLLIN,
        0,
        "revents={:#x}",
        pending.revents
    );
    expect_no_hangup(&pending);

    // `~FdGuard connector`, then `~FdGuard target`.
    syscall(CLOSE, &[connector as usize]);
    syscall(CLOSE, &[target as usize]);
}

/// `TcpListenPollSemantics.BackgroundPollDoesNotPoisonListener`.
fn background_poll_does_not_poison_listener(m: &mut User) {
    let listener = new_tcp_socket();
    assert!(listener >= 0, "socket failed: errno={}", -listener);
    let port = bind_loopback(m, listener);
    assert_ne!(port, 0);

    // `usleep(50 * 1000)`: `clock_nanosleep(CLOCK_REALTIME, 0, {0, 50000000},
    // NULL)`, which gives a background interface poll time to notify.
    let pause = m.value([0i64, 50_000_000i64]);
    syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, pause.0, 0]);

    let result = syscall(LISTEN, &[listener as usize, SOMAXCONN]);
    assert_eq!(result, 0, "listen failed: errno={}", -result);

    let outcome = poll_fd(m, listener, POLLIN, 0);
    assert_eq!(
        outcome.ret, 0,
        "a background notification must not leave a POLLHUP"
    );
    expect_no_hangup(&outcome);

    let connector = connect_to(m, port);
    let pending = poll_fd(m, listener, POLLIN, 2000);
    assert_eq!(pending.ret, 1);
    assert_ne!(
        pending.revents & POLLIN,
        0,
        "revents={:#x}",
        pending.revents
    );

    // `~FdGuard connector`, then `~FdGuard listener`.
    syscall(CLOSE, &[connector as usize]);
    syscall(CLOSE, &[listener as usize]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    listener_poll_around_accept(&mut m);
    stale_hangup_cleared_after_listen(&mut m);
    background_poll_does_not_poison_listener(&mut m);
    exit_group(0)
}
