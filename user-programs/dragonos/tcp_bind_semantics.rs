//! DragonOS, `tcp_bind_semantics.cc`: a TCP socket that is bound with port `0`
//! keeps the port that the kernel chose through a second `bind`, which fails
//! with `EINVAL`; a `bind` on a port that another socket holds fails with
//! `EADDRINUSE` and leaves the socket usable; a `bind` on an address that is
//! not local fails with `EADDRNOTAVAIL` and leaves the socket usable; and a
//! socket that is closed releases its port.
//! From `tcp_bind_semantics.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const SOCKET: usize = 41;
const BIND: usize = 49;
const LISTEN: usize = 50;
const GETSOCKNAME: usize = 51;

// Errors.
const EINVAL: isize = 22;
const EADDRINUSE: isize = 98;
const EADDRNOTAVAIL: isize = 99;

// Address families and socket types.
const AF_INET: usize = 2;
const SOCK_STREAM: usize = 1;

/// `struct sockaddr`: `sa_family` at 0.
const SA_FAMILY: usize = 0;
/// `struct sockaddr_in`: `sin_port` at 2, `sin_addr` at 4, 16 bytes.
const SOCKADDR_IN: usize = 16;
const SIN_PORT: usize = 2;
const SIN_ADDR: usize = 4;

/// `htonl(INADDR_LOOPBACK)`: 127.0.0.1, in network byte order.
const INADDR_LOOPBACK: [u8; 4] = [127, 0, 0, 1];

/// `LoopbackAddr(port)`: `sockaddr_in addr {}`, with the loopback address and
/// `port` in network byte order.
fn loopback_addr(m: &mut User, port: u16) -> UPtr<u8> {
    let addr = m.room::<u8>(SOCKADDR_IN);
    addr.field::<u16>(SA_FAMILY).store(AF_INET as u16);
    addr.field::<u16>(SIN_PORT).store(port.to_be());
    addr.at(SIN_ADDR).put(&INADDR_LOOPBACK);
    addr
}

/// `BoundPort(fd)`: the port that `getsockname` reports, in host byte order.
fn bound_port(m: &mut User, fd: isize) -> u16 {
    let addr = m.room::<u8>(SOCKADDR_IN);
    let len = m.value(SOCKADDR_IN as u32);
    assert_eq!(
        syscall(GETSOCKNAME, &[fd as usize, addr.0, len.0]),
        0,
        "getsockname failed"
    );
    assert_eq!(len.load(), SOCKADDR_IN as u32);
    u16::from_be(addr.field::<u16>(SIN_PORT).load())
}

/// `inet_pton(AF_INET, text, dst)`: 1 when `text` is a dotted-quad address,
/// which is then at `dst` in network byte order; 0 when it is not one.
fn inet_pton(dst: UPtr<u8>, text: &[u8]) -> i32 {
    let mut bytes = [0u8; 4];
    let mut at = 0;
    for (i, byte) in bytes.iter_mut().enumerate() {
        if i > 0 {
            if text.get(at) != Some(&b'.') {
                return 0;
            }
            at += 1;
        }
        let mut value = 0usize;
        let mut digits = 0;
        while matches!(text.get(at), Some(digit) if digit.is_ascii_digit()) {
            value = value * 10 + (text[at] - b'0') as usize;
            digits += 1;
            at += 1;
        }
        if digits == 0 || digits > 3 || value > 255 {
            return 0;
        }
        *byte = value as u8;
    }
    if at != text.len() {
        return 0;
    }
    dst.put(&bytes);
    1
}

/// `TcpBindSemantics.RepeatedBindReturnsEinvalAndPreservesSocket`.
fn repeated_bind_returns_einval_and_preserves_socket(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
    assert!(
        fd >= 0,
        "socket(AF_INET, SOCK_STREAM) failed: errno={}",
        -fd
    );

    let addr = loopback_addr(m, 0);
    assert_eq!(
        syscall(BIND, &[fd as usize, addr.0, SOCKADDR_IN]),
        0,
        "first bind failed"
    );
    let first_port = bound_port(m, fd);
    assert_ne!(first_port, 0);

    assert_eq!(syscall(BIND, &[fd as usize, addr.0, SOCKADDR_IN]), -EINVAL);
    assert_eq!(bound_port(m, fd), first_port);

    assert_eq!(
        syscall(LISTEN, &[fd as usize, 1]),
        0,
        "listen after failed rebind failed"
    );
    // `~FdGuard`.
    syscall(CLOSE, &[fd as usize]);
}

/// `TcpBindSemantics.PortConflictDoesNotPoisonSocket`.
fn port_conflict_does_not_poison_socket(m: &mut User) {
    let first = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
    assert!(first >= 0, "socket(first) failed: errno={}", -first);

    let addr = loopback_addr(m, 0);
    assert_eq!(
        syscall(BIND, &[first as usize, addr.0, SOCKADDR_IN]),
        0,
        "bind(first) failed"
    );
    let occupied_port = bound_port(m, first);
    assert_ne!(occupied_port, 0);

    let second = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
    assert!(second >= 0, "socket(second) failed: errno={}", -second);

    let occupied = loopback_addr(m, occupied_port);
    assert_eq!(
        syscall(BIND, &[second as usize, occupied.0, SOCKADDR_IN]),
        -EADDRINUSE
    );

    let ephemeral = loopback_addr(m, 0);
    assert_eq!(
        syscall(BIND, &[second as usize, ephemeral.0, SOCKADDR_IN]),
        0,
        "bind(second, ephemeral) after conflict failed"
    );
    assert_ne!(bound_port(m, second), 0);
    assert_eq!(
        syscall(LISTEN, &[second as usize, 1]),
        0,
        "listen(second) failed"
    );
    // `~FdGuard second`, then `~FdGuard first`.
    syscall(CLOSE, &[second as usize]);
    syscall(CLOSE, &[first as usize]);
}

/// `TcpBindSemantics.NonlocalAddressFailureDoesNotPoisonSocket`.
fn nonlocal_address_failure_does_not_poison_socket(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
    assert!(
        fd >= 0,
        "socket(AF_INET, SOCK_STREAM) failed: errno={}",
        -fd
    );

    let nonlocal = loopback_addr(m, 0);
    assert_eq!(inet_pton(nonlocal.at(SIN_ADDR), b"203.0.113.1"), 1);

    assert_eq!(
        syscall(BIND, &[fd as usize, nonlocal.0, SOCKADDR_IN]),
        -EADDRNOTAVAIL
    );

    let loopback = loopback_addr(m, 0);
    assert_eq!(
        syscall(BIND, &[fd as usize, loopback.0, SOCKADDR_IN]),
        0,
        "bind(loopback) after nonlocal failure failed"
    );
    assert_ne!(bound_port(m, fd), 0);
    assert_eq!(
        syscall(LISTEN, &[fd as usize, 1]),
        0,
        "listen after nonlocal failure failed"
    );
    // `~FdGuard`.
    syscall(CLOSE, &[fd as usize]);
}

/// `TcpBindSemantics.CloseBoundSocketReleasesPort`.
fn close_bound_socket_releases_port(m: &mut User) {
    let port;
    {
        let first = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
        assert!(first >= 0, "socket(first) failed: errno={}", -first);

        let addr = loopback_addr(m, 0);
        assert_eq!(
            syscall(BIND, &[first as usize, addr.0, SOCKADDR_IN]),
            0,
            "bind(first) failed"
        );
        port = bound_port(m, first);
        assert_ne!(port, 0);
        // `~FdGuard first`, at the end of the block.
        syscall(CLOSE, &[first as usize]);
    }

    let second = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
    assert!(second >= 0, "socket(second) failed: errno={}", -second);
    let released = loopback_addr(m, port);
    assert_eq!(
        syscall(BIND, &[second as usize, released.0, SOCKADDR_IN]),
        0,
        "bind(second) after close failed"
    );
    syscall(CLOSE, &[second as usize]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    repeated_bind_returns_einval_and_preserves_socket(&mut m);
    port_conflict_does_not_poison_socket(&mut m);
    nonlocal_address_failure_does_not_poison_socket(&mut m);
    close_bound_socket_releases_port(&mut m);
    exit_group(0)
}
