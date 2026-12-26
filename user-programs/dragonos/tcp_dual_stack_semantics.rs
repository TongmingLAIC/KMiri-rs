//! DragonOS, `tcp_dual_stack_semantics.cc`: an IPv6 TCP socket's
//! `IPV6_V6ONLY` decides whether its port is shared with IPv4. The option
//! cannot be changed after a `bind`; a v6-only socket and an IPv4 socket bind
//! the same port in either order, while a dual-stack socket conflicts with it;
//! an accepted IPv4 connection has a v4-mapped name; and a native `bind` to
//! `::1` sets the option only when it succeeds. The case that needs two
//! assigned IPv4 addresses skips itself when `getifaddrs` reports fewer.
//! From `tcp_dual_stack_semantics.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const POLL: usize = 7;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const ACCEPT: usize = 43;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const RECVMSG: usize = 47;
const BIND: usize = 49;
const LISTEN: usize = 50;
const GETSOCKNAME: usize = 51;
const GETPEERNAME: usize = 52;
const SETSOCKOPT: usize = 54;
const GETSOCKOPT: usize = 55;

// Errors.
const EINVAL: isize = 22;
const EINPROGRESS: isize = 115;
const EADDRINUSE: isize = 98;
const ENOPROTOOPT: isize = 92;
const EOPNOTSUPP: isize = 95;
const ENETUNREACH: isize = 101;
const EAFNOSUPPORT: isize = 97;

// Address families, socket types, and socket options.
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const SOCK_STREAM: usize = 1;
const SOCK_NONBLOCK: usize = 0x800;
const SOL_SOCKET: usize = 1;
const SO_ERROR: usize = 4;
const IPPROTO_IPV6: usize = 41;
const IPV6_V6ONLY: usize = 26;
const IPV6_MTU_DISCOVER: usize = 23;
const IPV6_MTU: usize = 24;

// What `struct pollfd` asks for, and the timeout of the test's polls.
const POLLIN: i16 = 0x001;
const POLLOUT: i16 = 0x004;
const TIMEOUT: usize = 3000;

// Message flags.
const MSG_NOSIGNAL: usize = 0x4000;
const MSG_DONTWAIT: usize = 0x40;

/// `htonl(INADDR_LOOPBACK)`: 127.0.0.1, in network byte order.
const INADDR_LOOPBACK: [u8; 4] = [127, 0, 0, 1];
/// `in6addr_loopback`: `::1`.
const IN6ADDR_LOOPBACK: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

/// `struct sockaddr`: `sa_family` at 0.
const SA_FAMILY: usize = 0;
/// `struct sockaddr_in`: `sin_port` at 2, `sin_addr` at 4, 16 bytes.
const SOCKADDR_IN: usize = 16;
const SIN_PORT: usize = 2;
const SIN_ADDR: usize = 4;
/// `struct sockaddr_in6`: `sin6_port` at 2, `sin6_flowinfo` at 4, `sin6_addr`
/// at 8, `sin6_scope_id` at 24, 28 bytes.
const SOCKADDR_IN6: usize = 28;
const SIN6_PORT: usize = 2;
const SIN6_ADDR: usize = 8;
/// `struct sockaddr_storage`: 128 bytes.
const SOCKADDR_STORAGE: usize = 128;
/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6.
const POLLFD_SIZE: usize = 8;
const FD: usize = 0;
const EVENTS: usize = 4;
const REVENTS: usize = 6;
/// `sizeof(int)`, which `getsockopt` reports for `IPV6_V6ONLY` and
/// `SO_ERROR`.
const INT_SIZE: u32 = 4;

/// `V4(port, loopback)`: `sockaddr_in a {}`, with the family, the port in
/// network byte order, and the loopback or the wildcard address.
fn v4_addr(m: &mut User, port: u16, loopback: bool) -> UPtr<u8> {
    let addr = m.bytes(&[0; SOCKADDR_IN]);
    addr.field::<u16>(SA_FAMILY).store(AF_INET as u16);
    addr.field::<u16>(SIN_PORT).store(port.to_be());
    if loopback {
        addr.at(SIN_ADDR).put(&INADDR_LOOPBACK);
    }
    addr
}

/// `V6(port, loopback)`: `sockaddr_in6 a {}`, with the family, the port in
/// network byte order, and `::1` or `::`.
fn v6_addr(m: &mut User, port: u16, loopback: bool) -> UPtr<u8> {
    let addr = m.bytes(&[0; SOCKADDR_IN6]);
    addr.field::<u16>(SA_FAMILY).store(AF_INET6 as u16);
    addr.field::<u16>(SIN6_PORT).store(port.to_be());
    if loopback {
        addr.at(SIN6_ADDR).put(&IN6ADDR_LOOPBACK);
    }
    addr
}

/// `Bind(fd, family, port)`.
fn bind_addr(m: &mut User, fd: isize, family: usize, port: u16) -> isize {
    if family == AF_INET {
        let addr = v4_addr(m, port, false);
        syscall(BIND, &[fd as usize, addr.0, SOCKADDR_IN])
    } else {
        let addr = v6_addr(m, port, false);
        syscall(BIND, &[fd as usize, addr.0, SOCKADDR_IN6])
    }
}

/// `Port(fd, family)`: the port that `getsockname` reports, in host byte
/// order.
fn bound_port(m: &mut User, fd: isize, family: usize) -> u16 {
    // `sockaddr_storage a {}; socklen_t len = sizeof(a);`
    let addr = m.bytes(&[0; SOCKADDR_STORAGE]);
    let len = m.value(SOCKADDR_STORAGE as u32);
    assert_eq!(syscall(GETSOCKNAME, &[fd as usize, addr.0, len.0]), 0);
    assert_eq!(addr.field::<u16>(SA_FAMILY).load(), family as u16);
    if family == AF_INET {
        u16::from_be(addr.field::<u16>(SIN_PORT).load())
    } else {
        u16::from_be(addr.field::<u16>(SIN6_PORT).load())
    }
}

/// `Only(fd, value)`: sets `IPV6_V6ONLY`.
fn only(m: &mut User, fd: isize, value: i32) -> isize {
    let value = m.value(value);
    syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            IPPROTO_IPV6,
            IPV6_V6ONLY,
            value.0,
            INT_SIZE as usize,
        ],
    )
}

/// `GetOnly(fd)`: the value of `IPV6_V6ONLY`.
fn get_only(m: &mut User, fd: isize) -> i32 {
    let value = m.value(-1i32);
    let len = m.value(INT_SIZE);
    assert_eq!(
        syscall(
            GETSOCKOPT,
            &[fd as usize, IPPROTO_IPV6, IPV6_V6ONLY, value.0, len.0]
        ),
        0
    );
    assert_eq!(len.load(), INT_SIZE);
    value.load()
}

/// `Connect(fd, family, port)`: a nonblocking connect to the loopback address,
/// then a bounded `poll` for `POLLOUT` and `SO_ERROR`. A broken demultiplexer
/// cannot hang the test.
fn connect(m: &mut User, fd: isize, family: usize, port: u16) -> bool {
    let (addr, len) = if family == AF_INET {
        (v4_addr(m, port, true), SOCKADDR_IN)
    } else {
        (v6_addr(m, port, true), SOCKADDR_IN6)
    };
    let rc = syscall(CONNECT, &[fd as usize, addr.0, len]);
    if rc == 0 {
        return true;
    }
    if rc != -EINPROGRESS {
        return false;
    }
    // `pollfd p {fd, POLLOUT, 0};`
    let p = m.bytes(&[0; POLLFD_SIZE]);
    p.field::<i32>(FD).store(fd as i32);
    p.field::<i16>(EVENTS).store(POLLOUT);
    if syscall(POLL, &[p.0, 1, TIMEOUT]) != 1 {
        return false;
    }
    // `int error = -1; socklen_t len = sizeof(error);`
    let error = m.value(-1i32);
    let len = m.value(INT_SIZE);
    syscall(
        GETSOCKOPT,
        &[fd as usize, SOL_SOCKET, SO_ERROR, error.0, len.0],
    ) == 0
        && error.load() == 0
}

/// `IN6_IS_ADDR_V4MAPPED(addr)`: ten zero bytes, then `0xff 0xff`.
fn is_v4_mapped(addr: UPtr<u8>) -> bool {
    (0..10).all(|i| addr.at(i).load() == 0)
        && addr.at(10).load() == 0xff
        && addr.at(11).load() == 0xff
}

/// `CheckName(fd, peer, family, mapped)`: `getsockname` or `getpeername`
/// reports the family, and for IPv6 the length and whether the address is
/// v4-mapped.
fn check_name(m: &mut User, fd: isize, peer: bool, family: usize, mapped: bool) {
    // `sockaddr_storage a {}; socklen_t len = sizeof(a);`
    let addr = m.bytes(&[0; SOCKADDR_STORAGE]);
    let len = m.value(SOCKADDR_STORAGE as u32);
    let name = if peer { GETPEERNAME } else { GETSOCKNAME };
    assert_eq!(syscall(name, &[fd as usize, addr.0, len.0]), 0);
    assert_eq!(addr.field::<u16>(SA_FAMILY).load(), family as u16);
    if family == AF_INET6 {
        assert_eq!(len.load(), SOCKADDR_IN6 as u32);
        assert_eq!(is_v4_mapped(addr.at(SIN6_ADDR)), mapped);
    }
}

/// `inet_pton(AF_INET6, text, addr)`: 1 when `text` is `::ffff:` and a
/// dotted quad, which is then at `addr` in network byte order.
fn inet_pton_v4_mapped(dst: UPtr<u8>, text: &[u8]) -> i32 {
    let prefix: &[u8] = b"::ffff:";
    let Some(rest) = text.strip_prefix(prefix) else {
        return 0;
    };
    let mut bytes = [0u8; 16];
    bytes[10] = 0xff;
    bytes[11] = 0xff;
    let mut at = 0;
    for i in 0..4 {
        if i > 0 {
            if rest.get(at) != Some(&b'.') {
                return 0;
            }
            at += 1;
        }
        let mut value = 0usize;
        let mut digits = 0;
        while matches!(rest.get(at), Some(digit) if digit.is_ascii_digit()) {
            value = value * 10 + (rest[at] - b'0') as usize;
            digits += 1;
            at += 1;
        }
        if digits == 0 || digits > 3 || value > 255 {
            return 0;
        }
        bytes[12 + i] = value as u8;
    }
    if at != rest.len() {
        return 0;
    }
    dst.put(&bytes);
    1
}

/// `TcpDualStack.V6OnlyOptionAndBoundImmutability`.
fn v6only_option_and_bound_immutability(m: &mut User) {
    let s = syscall(SOCKET, &[AF_INET6, SOCK_STREAM, 0]);
    assert!(s >= 0, "socket() failed: errno={}", -s);
    assert_eq!(get_only(m, s), 0);
    assert_eq!(only(m, s, 7), 0);
    assert_eq!(get_only(m, s), 1);
    // `int zero = 0;`
    let zero = m.value(0u8);
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[s as usize, IPPROTO_IPV6, IPV6_V6ONLY, zero.0, 1]
        ),
        -EINVAL
    );
    assert_eq!(get_only(m, s), 1);
    assert_eq!(bind_addr(m, s, AF_INET6, 0), 0);
    assert_eq!(only(m, s, 0), -EINVAL);
    assert_eq!(get_only(m, s), 1);
    // `~Fd s`.
    syscall(CLOSE, &[s as usize]);
}

/// `TcpDualStack.IndependentBindingsInBothOrdersAndCloseIsolation`.
fn independent_bindings_in_both_orders_and_close_isolation(m: &mut User) {
    for v6_first in [false, true] {
        let v4 = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
        let v6 = syscall(SOCKET, &[AF_INET6, SOCK_STREAM, 0]);
        assert!(v4 >= 0, "socket(v4) failed: errno={}", -v4);
        assert!(v6 >= 0, "socket(v6) failed: errno={}", -v6);
        assert_eq!(only(m, v6, 1), 0);
        let (first, second, first_family, second_family) = if v6_first {
            (v6, v4, AF_INET6, AF_INET)
        } else {
            (v4, v6, AF_INET, AF_INET6)
        };
        assert_eq!(bind_addr(m, first, first_family, 0), 0);
        let port = bound_port(m, first, first_family);
        assert_ne!(port, 0);
        assert_eq!(bind_addr(m, second, second_family, port), 0);
        assert_eq!(bound_port(m, second, second_family), port);
        // Exercise both release directions, not merely IPv4 followed by IPv6.
        let (v4, v6) = if v6_first {
            syscall(CLOSE, &[v6 as usize]);
            (v4, -1)
        } else {
            syscall(CLOSE, &[v4 as usize]);
            (-1, v6)
        };
        let remaining_family = if v6_first { AF_INET } else { AF_INET6 };
        let duplicate = syscall(SOCKET, &[remaining_family, SOCK_STREAM, 0]);
        assert!(
            duplicate >= 0,
            "socket(duplicate) failed: errno={}",
            -duplicate
        );
        if remaining_family == AF_INET6 {
            assert_eq!(only(m, duplicate, 1), 0);
        }
        assert_eq!(bind_addr(m, duplicate, remaining_family, port), -EADDRINUSE);
        // `v4.Reset(); v6.Reset();`
        if v4 >= 0 {
            syscall(CLOSE, &[v4 as usize]);
        }
        if v6 >= 0 {
            syscall(CLOSE, &[v6 as usize]);
        }
        assert_eq!(bind_addr(m, duplicate, remaining_family, port), 0);
        // `~Fd duplicate`, then `~Fd v6`, then `~Fd v4`.
        syscall(CLOSE, &[duplicate as usize]);
    }
}

/// `TcpDualStack.DefaultDualStackConflictsInBothOrders`.
fn default_dual_stack_conflicts_in_both_orders(m: &mut User) {
    for v6_first in [false, true] {
        let v4 = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
        let v6 = syscall(SOCKET, &[AF_INET6, SOCK_STREAM, 0]);
        assert!(v4 >= 0, "socket(v4) failed: errno={}", -v4);
        assert!(v6 >= 0, "socket(v6) failed: errno={}", -v6);
        assert_eq!(only(m, v6, 0), 0);
        let (first, second, first_family, second_family) = if v6_first {
            (v6, v4, AF_INET6, AF_INET)
        } else {
            (v4, v6, AF_INET, AF_INET6)
        };
        assert_eq!(bind_addr(m, first, first_family, 0), 0);
        let port = bound_port(m, first, first_family);
        assert_eq!(bind_addr(m, second, second_family, port), -EADDRINUSE);
        // Failure must not poison the socket or leak a reservation.
        assert_eq!(bind_addr(m, second, second_family, 0), 0);
        // `~Fd v6`, then `~Fd v4`.
        syscall(CLOSE, &[v6 as usize]);
        syscall(CLOSE, &[v4 as usize]);
    }
}

/// `TcpDualStack.SeparateListenersDispatchAndRefill`.
fn separate_listeners_dispatch_and_refill(m: &mut User) {
    let v4 = syscall(SOCKET, &[AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0]);
    let v6 = syscall(SOCKET, &[AF_INET6, SOCK_STREAM | SOCK_NONBLOCK, 0]);
    assert!(v4 >= 0, "socket(v4) failed: errno={}", -v4);
    assert!(v6 >= 0, "socket(v6) failed: errno={}", -v6);
    assert_eq!(only(m, v6, 1), 0);
    assert_eq!(bind_addr(m, v4, AF_INET, 0), 0);
    let port = bound_port(m, v4, AF_INET);
    assert_eq!(bind_addr(m, v6, AF_INET6, port), 0);
    assert_eq!(syscall(LISTEN, &[v4 as usize, 2]), 0);
    assert_eq!(syscall(LISTEN, &[v6 as usize, 2]), 0);
    assert_eq!(bound_port(m, v6, AF_INET6), port);
    // Exceed both requested backlog and DragonOS's current eight-slot cap.
    for i in 0..12 {
        for family in [AF_INET, AF_INET6] {
            let client = syscall(SOCKET, &[family, SOCK_STREAM | SOCK_NONBLOCK, 0]);
            assert!(connect(m, client, family, port), "connect failed");
            // `pollfd p[2] {{v4.Get(), POLLIN, 0}, {v6.Get(), POLLIN, 0}};`
            let p = m.bytes(&[0; 2 * POLLFD_SIZE]);
            p.field::<i32>(FD).store(v4 as i32);
            p.field::<i16>(EVENTS).store(POLLIN);
            p.field::<i32>(POLLFD_SIZE + FD).store(v6 as i32);
            p.field::<i16>(POLLFD_SIZE + EVENTS).store(POLLIN);
            assert_eq!(syscall(POLL, &[p.0, 2, TIMEOUT]), 1);
            let index = if family == AF_INET { 0 } else { 1 };
            assert_eq!(
                p.field::<i16>((1 - index) * POLLFD_SIZE + REVENTS).load() & POLLIN,
                0
            );
            assert_ne!(
                p.field::<i16>(index * POLLFD_SIZE + REVENTS).load() & POLLIN,
                0
            );
            let listener = p.field::<i32>(index * POLLFD_SIZE + FD).load();
            let child = syscall(ACCEPT, &[listener as usize, 0, 0]);
            assert!(child >= 0, "accept() failed: errno={}", -child);
            check_name(m, child, false, family, false);
            check_name(m, child, true, family, false);
            if family == AF_INET6 {
                assert_eq!(get_only(m, child), 1);
            }
            // `const char marker = static_cast<char>(i + 1);`
            let marker = m.value((i + 1) as u8);
            assert_eq!(
                syscall(SENDTO, &[client as usize, marker.0, 1, MSG_NOSIGNAL, 0, 0]),
                1
            );
            // `pollfd readable {child.Get(), POLLIN, 0};`
            let readable = m.bytes(&[0; POLLFD_SIZE]);
            readable.field::<i32>(FD).store(child as i32);
            readable.field::<i16>(EVENTS).store(POLLIN);
            assert_eq!(syscall(POLL, &[readable.0, 1, TIMEOUT]), 1);
            // `char received = 0;`
            let received = m.value(0u8);
            assert_eq!(
                syscall(
                    RECVFROM,
                    &[child as usize, received.0, 1, MSG_DONTWAIT, 0, 0]
                ),
                1
            );
            assert_eq!(received.load(), (i + 1) as u8);
            // `~Fd child`, then `~Fd client`.
            syscall(CLOSE, &[child as usize]);
            syscall(CLOSE, &[client as usize]);
        }
    }
    // `~Fd v6`, then `~Fd v4`.
    syscall(CLOSE, &[v6 as usize]);
    syscall(CLOSE, &[v4 as usize]);
}

/// `TcpDualStack.DualStackAcceptedIpv4UsesMappedNames`.
fn dual_stack_accepted_ipv4_uses_mapped_names(m: &mut User) {
    let listener = syscall(SOCKET, &[AF_INET6, SOCK_STREAM | SOCK_NONBLOCK, 0]);
    assert!(
        listener >= 0,
        "socket(listener) failed: errno={}",
        -listener
    );
    assert_eq!(only(m, listener, 0), 0);
    assert_eq!(bind_addr(m, listener, AF_INET6, 0), 0);
    let port = bound_port(m, listener, AF_INET6);
    assert_eq!(syscall(LISTEN, &[listener as usize, 2]), 0);
    let client = syscall(SOCKET, &[AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0]);
    assert!(connect(m, client, AF_INET, port), "connect failed");
    // `pollfd p {listener.Get(), POLLIN, 0};`
    let p = m.bytes(&[0; POLLFD_SIZE]);
    p.field::<i32>(FD).store(listener as i32);
    p.field::<i16>(EVENTS).store(POLLIN);
    assert_eq!(syscall(POLL, &[p.0, 1, TIMEOUT]), 1);
    // `sockaddr_in6 peer {}; socklen_t len = sizeof(peer);`
    let peer = m.bytes(&[0; SOCKADDR_IN6]);
    let len = m.value(SOCKADDR_IN6 as u32);
    let child = syscall(ACCEPT, &[listener as usize, peer.0, len.0]);
    assert!(child >= 0, "accept() failed: errno={}", -child);
    assert_eq!(len.load(), SOCKADDR_IN6 as u32);
    assert_eq!(peer.field::<u16>(SA_FAMILY).load(), AF_INET6 as u16);
    assert!(is_v4_mapped(peer.at(SIN6_ADDR)));
    check_name(m, child, false, AF_INET6, true);
    check_name(m, child, true, AF_INET6, true);
    assert_eq!(get_only(m, child), 0);
    // `~Fd child`, then `~Fd client`, then `~Fd listener`.
    syscall(CLOSE, &[child as usize]);
    syscall(CLOSE, &[client as usize]);
    syscall(CLOSE, &[listener as usize]);
}

/// `TcpDualStack.NativeBindSetsV6OnlyOnlyAfterSuccess`.
fn native_bind_sets_v6only_only_after_success(m: &mut User) {
    let owner = syscall(SOCKET, &[AF_INET6, SOCK_STREAM, 0]);
    assert!(owner >= 0, "socket(owner) failed: errno={}", -owner);
    assert_eq!(only(m, owner, 0), 0);
    // `auto addr = V6(0, true);`
    let addr = v6_addr(m, 0, true);
    assert_eq!(syscall(BIND, &[owner as usize, addr.0, SOCKADDR_IN6]), 0);
    assert_eq!(get_only(m, owner), 1);
    let port = bound_port(m, owner, AF_INET6);
    assert_ne!(port, 0);

    let retry = syscall(SOCKET, &[AF_INET6, SOCK_STREAM, 0]);
    assert!(retry >= 0, "socket(retry) failed: errno={}", -retry);
    assert_eq!(only(m, retry, 0), 0);
    // `addr.sin6_port = htons(port);`
    addr.field::<u16>(SIN6_PORT).store(port.to_be());
    assert_eq!(
        syscall(BIND, &[retry as usize, addr.0, SOCKADDR_IN6]),
        -EADDRINUSE
    );
    assert_eq!(get_only(m, retry), 0);
    // `owner.Reset();`
    syscall(CLOSE, &[owner as usize]);
    assert_eq!(syscall(BIND, &[retry as usize, addr.0, SOCKADDR_IN6]), 0);
    assert_eq!(get_only(m, retry), 1);
    // `~Fd retry`; `owner` is already `-1`.
    syscall(CLOSE, &[retry as usize]);
}

/// `TcpDualStack.Ipv4RejectsIpv6OnlyOption`.
fn ipv4_rejects_ipv6only_option(m: &mut User) {
    let v4 = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
    assert!(v4 >= 0, "socket() failed: errno={}", -v4);
    // `int value = 1; socklen_t len = sizeof(value);`
    let value = m.value(1i32);
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                v4 as usize,
                IPPROTO_IPV6,
                IPV6_V6ONLY,
                value.0,
                INT_SIZE as usize
            ]
        ),
        -ENOPROTOOPT
    );
    // Linux rejects the IPv6 level before decoding the option on IPv4 TCP.
    // PMTU option dispatch must not change the existing V6ONLY errno.
    for option in [IPV6_V6ONLY, IPV6_MTU_DISCOVER, IPV6_MTU] {
        let value = m.value(1i32);
        let len = m.value(INT_SIZE);
        assert_eq!(
            syscall(
                GETSOCKOPT,
                &[v4 as usize, IPPROTO_IPV6, option, value.0, len.0]
            ),
            -EOPNOTSUPP
        );
    }
    // `~Fd v4`.
    syscall(CLOSE, &[v4 as usize]);
}

/// `TcpDualStack.MappedBindSharesIpv4DomainAndPreservesSockaddr`.
fn mapped_bind_shares_ipv4_domain_and_preserves_sockaddr(m: &mut User) {
    let mapped = syscall(SOCKET, &[AF_INET6, SOCK_STREAM, 0]);
    assert!(mapped >= 0, "socket(mapped) failed: errno={}", -mapped);
    assert_eq!(only(m, mapped, 0), 0);
    // `auto addr = V6(0);`
    let addr = v6_addr(m, 0, false);
    assert_eq!(
        inet_pton_v4_mapped(addr.at(SIN6_ADDR), b"::ffff:127.0.0.1"),
        1
    );
    assert_eq!(syscall(BIND, &[mapped as usize, addr.0, SOCKADDR_IN6]), 0);
    check_name(m, mapped, false, AF_INET6, true);
    assert_eq!(get_only(m, mapped), 0);
    let port = bound_port(m, mapped, AF_INET6);
    assert_ne!(port, 0);
    let v4 = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
    assert!(v4 >= 0, "socket(v4) failed: errno={}", -v4);
    // `auto addr4 = V4(port, true);`
    let addr4 = v4_addr(m, port, true);
    assert_eq!(
        syscall(BIND, &[v4 as usize, addr4.0, SOCKADDR_IN]),
        -EADDRINUSE
    );

    let only_fd = syscall(SOCKET, &[AF_INET6, SOCK_STREAM | SOCK_NONBLOCK, 0]);
    assert!(only_fd >= 0, "socket(only) failed: errno={}", -only_fd);
    assert_eq!(only(m, only_fd, 1), 0);
    // Port zero avoids conflating V6ONLY rejection with a port collision.
    assert_eq!(
        syscall(BIND, &[only_fd as usize, addr.0, SOCKADDR_IN6]),
        -EINVAL
    );
    assert_eq!(get_only(m, only_fd), 1);
    // `addr.sin6_port = htons(port);`
    addr.field::<u16>(SIN6_PORT).store(port.to_be());
    assert_eq!(
        syscall(CONNECT, &[only_fd as usize, addr.0, SOCKADDR_IN6]),
        -ENETUNREACH
    );
    assert_eq!(bind_addr(m, only_fd, AF_INET6, 0), 0);
    // `~Fd only`, then `~Fd v4`, then `~Fd mapped`.
    syscall(CLOSE, &[only_fd as usize]);
    syscall(CLOSE, &[v4 as usize]);
    syscall(CLOSE, &[mapped as usize]);
}

/// `TcpDualStack.ImplicitListenPreservesIpv6OnlyAndFamily`.
fn implicit_listen_preserves_ipv6only_and_family(m: &mut User) {
    let listener = syscall(SOCKET, &[AF_INET6, SOCK_STREAM | SOCK_NONBLOCK, 0]);
    assert!(
        listener >= 0,
        "socket(listener) failed: errno={}",
        -listener
    );
    assert_eq!(only(m, listener, 1), 0);
    assert_eq!(syscall(LISTEN, &[listener as usize, 2]), 0);
    let port = bound_port(m, listener, AF_INET6);
    assert_ne!(port, 0);
    assert_eq!(get_only(m, listener), 1);
    let v4 = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
    assert!(v4 >= 0, "socket(v4) failed: errno={}", -v4);
    assert_eq!(bind_addr(m, v4, AF_INET, port), 0);
    let client = syscall(SOCKET, &[AF_INET6, SOCK_STREAM | SOCK_NONBLOCK, 0]);
    assert!(connect(m, client, AF_INET6, port), "connect failed");
    // `pollfd p {listener.Get(), POLLIN, 0};`
    let p = m.bytes(&[0; POLLFD_SIZE]);
    p.field::<i32>(FD).store(listener as i32);
    p.field::<i16>(EVENTS).store(POLLIN);
    assert_eq!(syscall(POLL, &[p.0, 1, TIMEOUT]), 1);
    let child = syscall(ACCEPT, &[listener as usize, 0, 0]);
    assert!(child >= 0, "accept() failed: errno={}", -child);
    check_name(m, child, false, AF_INET6, false);
    assert_eq!(get_only(m, child), 1);
    // `~Fd child`, then `~Fd client`, then `~Fd v4`, then `~Fd listener`.
    syscall(CLOSE, &[child as usize]);
    syscall(CLOSE, &[client as usize]);
    syscall(CLOSE, &[v4 as usize]);
    syscall(CLOSE, &[listener as usize]);
}

// What `getifaddrs` of the C library asks of rtnetlink.
const AF_NETLINK: usize = 16;
const SOCK_RAW: usize = 3;
const SOCK_CLOEXEC: usize = 0x8_0000;
const NETLINK_ROUTE: usize = 0;
const NLMSG_ERROR: u16 = 2;
const NLMSG_DONE: u16 = 3;
const RTM_GETLINK: u16 = 18;
const RTM_NEWADDR: u16 = 20;
const RTM_GETADDR: u16 = 22;
/// `NLM_F_REQUEST | NLM_F_DUMP`.
const NLM_DUMP_REQUEST: u16 = 0x301;
const IFA_ADDRESS: u16 = 1;
const IFA_LOCAL: u16 = 2;
const SOCKADDR_NL: usize = 12;
const NLMSGHDR_SIZE: usize = 16;
const IFADDRMSG_SIZE: usize = 8;
const RTATTR_SIZE: usize = 4;
const DUMP_BUFFER: usize = 8192;

/// `getifaddrs`, as far as the test reads it: a dump of the links and then of
/// the addresses. Puts in `found` the first two distinct nonzero `AF_INET`
/// addresses and returns how many there are, or a negative value where
/// `getifaddrs` would fail.
fn assigned_ipv4_addresses(m: &mut User, found: &mut [[u8; 4]; 2]) -> isize {
    let fd = syscall(
        SOCKET,
        &[AF_NETLINK, SOCK_RAW | SOCK_CLOEXEC, NETLINK_ROUTE],
    );
    if fd < 0 {
        return fd;
    }
    let fd = fd as usize;
    // `sockaddr_nl`: the family, and a zero `nl_pid` and `nl_groups`.
    let name = m.bytes(&[0; SOCKADDR_NL]);
    name.field::<u16>(0).store(AF_NETLINK as u16);
    let name_len = m.value(SOCKADDR_NL as u32);
    let mut result = syscall(BIND, &[fd, name.0, SOCKADDR_NL]);
    if result == 0 {
        result = syscall(GETSOCKNAME, &[fd, name.0, name_len.0]);
    }
    let buffer: UPtr<u8> = m.room(DUMP_BUFFER);
    // `struct iovec` and `struct msghdr`.
    let iov = m.value([buffer.0, DUMP_BUFFER]);
    let msg = m.bytes(&[0; 56]);
    let mut count = 0;
    for (seq, request_type) in [(1u32, RTM_GETLINK), (2, RTM_GETADDR)] {
        if result != 0 {
            break;
        }
        let request = m.bytes(&[0; NLMSGHDR_SIZE + 4]);
        request.field::<u32>(0).store((NLMSGHDR_SIZE + 4) as u32);
        request.field::<u16>(4).store(request_type);
        request.field::<u16>(6).store(NLM_DUMP_REQUEST);
        request.field::<u32>(8).store(seq);
        let kernel = m.bytes(&[0; SOCKADDR_NL]);
        kernel.field::<u16>(0).store(AF_NETLINK as u16);
        let sent = syscall(
            SENDTO,
            &[fd, request.0, NLMSGHDR_SIZE + 4, 0, kernel.0, SOCKADDR_NL],
        );
        if sent < 0 {
            result = sent;
            break;
        }
        let mut done = false;
        while !done && result == 0 {
            msg.field::<usize>(0).store(name.0);
            msg.field::<u32>(8).store(SOCKADDR_NL as u32);
            msg.field::<usize>(16).store(iov.0);
            msg.field::<usize>(24).store(1);
            let got = syscall(RECVMSG, &[fd, msg.0, 0]);
            if got <= 0 {
                result = -1;
                break;
            }
            let got = got as usize;
            let mut at = 0;
            while at + NLMSGHDR_SIZE <= got {
                let header = buffer.at(at);
                let len = header.field::<u32>(0).load() as usize;
                if len < NLMSGHDR_SIZE || at + len > got {
                    break;
                }
                let kind = header.field::<u16>(4).load();
                if header.field::<u32>(8).load() == seq {
                    if kind == NLMSG_DONE {
                        done = true;
                        break;
                    }
                    if kind == NLMSG_ERROR {
                        result = -1;
                        break;
                    }
                    if kind == RTM_NEWADDR
                        && len >= NLMSGHDR_SIZE + IFADDRMSG_SIZE
                        && header.at(NLMSGHDR_SIZE).load() == AF_INET as u8
                    {
                        // `ifa_addr` is `IFA_LOCAL`, or else `IFA_ADDRESS`.
                        let mut address: Option<[u8; 4]> = None;
                        let mut attr = NLMSGHDR_SIZE + IFADDRMSG_SIZE;
                        while attr + RTATTR_SIZE <= len {
                            let attr_len = header.field::<u16>(attr).load() as usize;
                            let attr_type = header.field::<u16>(attr + 2).load();
                            if attr_len < RTATTR_SIZE || attr + attr_len > len {
                                break;
                            }
                            if attr_len >= RTATTR_SIZE + 4
                                && (attr_type == IFA_LOCAL
                                    || attr_type == IFA_ADDRESS && address.is_none())
                            {
                                let mut bytes = [0; 4];
                                header.at(attr + RTATTR_SIZE).get(&mut bytes);
                                address = Some(bytes);
                            }
                            attr += (attr_len + 3) & !3;
                        }
                        if let Some(address) = address {
                            if count < 2 && address != [0; 4] && (count == 0 || address != found[0])
                            {
                                found[count] = address;
                                count += 1;
                            }
                        }
                    }
                }
                at += (len + 3) & !3;
            }
        }
    }
    syscall(CLOSE, &[fd]);
    if result != 0 {
        return -1;
    }
    count as isize
}

/// `TcpDualStack.DistinctAssignedIpv4AddressesSharePortButWildcardConflicts`.
fn distinct_assigned_ipv4_addresses_share_port_but_wildcard_conflicts(m: &mut User) {
    // Use real interface addresses, not an assumption that all of 127/8 is local.
    let mut found = [[0u8; 4]; 2];
    let count = assigned_ipv4_addresses(m, &mut found);
    assert!(count >= 0, "getifaddrs() failed");
    if count != 2 {
        // `GTEST_SKIP() << "Requires two assigned IPv4 addresses";`
        skip("there are not two assigned IPv4 addresses");
        return;
    }
    let addresses = [v4_addr(m, 0, false), v4_addr(m, 0, false)];
    addresses[0].at(SIN_ADDR).put(&found[0]);
    addresses[1].at(SIN_ADDR).put(&found[1]);
    let first = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
    let second = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
    let wildcard = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
    assert!(first >= 0, "socket(first) failed: errno={}", -first);
    assert!(second >= 0, "socket(second) failed: errno={}", -second);
    assert!(
        wildcard >= 0,
        "socket(wildcard) failed: errno={}",
        -wildcard
    );
    assert_eq!(
        syscall(BIND, &[first as usize, addresses[0].0, SOCKADDR_IN]),
        0
    );
    let port = bound_port(m, first, AF_INET);
    assert_ne!(port, 0);
    addresses[1].field::<u16>(SIN_PORT).store(port.to_be());
    assert_eq!(
        syscall(BIND, &[second as usize, addresses[1].0, SOCKADDR_IN]),
        0
    );
    assert_eq!(bind_addr(m, wildcard, AF_INET, port), -EADDRINUSE);
    // `first.Reset();`
    syscall(CLOSE, &[first as usize]);
    assert_eq!(bind_addr(m, wildcard, AF_INET, port), -EADDRINUSE);
    // `second.Reset();`
    syscall(CLOSE, &[second as usize]);
    assert_eq!(bind_addr(m, wildcard, AF_INET, port), 0);
    // `~Fd wildcard`.
    syscall(CLOSE, &[wildcard as usize]);
}

/// `TcpDualStack.NativeIpv4SockaddrIsNotMappedIpv6Input`.
fn native_ipv4_sockaddr_is_not_mapped_ipv6_input(m: &mut User) {
    // Supply enough bytes for sockaddr_in6 so Linux reaches its family check,
    // rather than rejecting a short sockaddr_in with EINVAL first.
    // `sockaddr_storage address {};`
    let address = m.bytes(&[0; SOCKADDR_STORAGE]);
    let v4 = v4_addr(m, 12345, true);
    // `memcpy(&address, &v4, sizeof(v4));`
    let mut bytes = [0u8; SOCKADDR_IN];
    v4.get(&mut bytes);
    address.put(&bytes);
    let binder = syscall(SOCKET, &[AF_INET6, SOCK_STREAM, 0]);
    let connector = syscall(SOCKET, &[AF_INET6, SOCK_STREAM | SOCK_NONBLOCK, 0]);
    assert!(binder >= 0, "socket(binder) failed: errno={}", -binder);
    assert!(
        connector >= 0,
        "socket(connector) failed: errno={}",
        -connector
    );
    assert_eq!(
        syscall(BIND, &[binder as usize, address.0, SOCKADDR_IN6]),
        -EAFNOSUPPORT
    );
    assert_eq!(
        syscall(CONNECT, &[connector as usize, address.0, SOCKADDR_IN6]),
        -EAFNOSUPPORT
    );
    // `~Fd connector`, then `~Fd binder`.
    syscall(CLOSE, &[connector as usize]);
    syscall(CLOSE, &[binder as usize]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    v6only_option_and_bound_immutability(&mut m);
    independent_bindings_in_both_orders_and_close_isolation(&mut m);
    default_dual_stack_conflicts_in_both_orders(&mut m);
    separate_listeners_dispatch_and_refill(&mut m);
    dual_stack_accepted_ipv4_uses_mapped_names(&mut m);
    native_bind_sets_v6only_only_after_success(&mut m);
    ipv4_rejects_ipv6only_option(&mut m);
    mapped_bind_shares_ipv4_domain_and_preserves_sockaddr(&mut m);
    implicit_listen_preserves_ipv6only_and_family(&mut m);
    // Its own memory, for the buffer of the netlink dump.
    distinct_assigned_ipv4_addresses_share_port_but_wildcard_conflicts(&mut User::new(0x4000));
    native_ipv4_sockaddr_is_not_mapped_ipv6_input(&mut m);
    exit_group(0)
}
