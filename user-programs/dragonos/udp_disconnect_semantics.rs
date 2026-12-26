//! DragonOS, `udp_disconnect_semantics.cc`: an `AF_UNSPEC` `connect` on a UDP
//! socket removes its peer, its auto-bound port and its `SO_BINDTODEVICE`,
//! while the datagrams that are already queued stay readable; a later `bind`,
//! a failed `bind` or a different peer does not refilter them; an explicit
//! nonzero port survives the disconnect; `FIONREAD`, `MSG_PEEK` and
//! `MSG_TRUNC` keep the queue readable until it is consumed; a zero-length
//! receive consumes a datagram; and the original destination of a received
//! datagram is still reported after the disconnect and after a rebind to
//! another port. The parameterized cases run for `AF_INET` and `AF_INET6`;
//! the ancillary, send-address-family and receive-address-binding cases are
//! IPv4 only.
//! From `udp_disconnect_semantics.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const POLL: usize = 7;
const IOCTL: usize = 16;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const SENDMSG: usize = 46;
const RECVMSG: usize = 47;
const BIND: usize = 49;
const GETSOCKNAME: usize = 51;
const GETPEERNAME: usize = 52;
const SETSOCKOPT: usize = 54;
const GETSOCKOPT: usize = 55;

// Errors.
const EAGAIN: isize = 11;
const EAFNOSUPPORT: isize = 97;
const EADDRINUSE: isize = 98;
const ENOTCONN: isize = 107;

// Address families, socket types and socket options.
const AF_UNSPEC: usize = 0;
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const SOCK_DGRAM: usize = 2;
const SOCK_NONBLOCK: usize = 0x800;
const SOL_SOCKET: usize = 1;
const SO_REUSEADDR: usize = 2;
const SO_BROADCAST: usize = 6;
const SO_BINDTODEVICE: usize = 25;
const IPPROTO_IP: usize = 0;
const IP_ORIGDSTADDR: usize = 20;
const IP_RECVORIGDSTADDR: usize = IP_ORIGDSTADDR;

// Message flags, `poll` events and `ioctl` requests.
const POLLIN: usize = 1;
const MSG_PEEK: usize = 2;
const MSG_CTRUNC: usize = 8;
const MSG_TRUNC: usize = 0x20;
const MSG_DONTWAIT: usize = 0x40;
const FIONREAD: usize = 0x541b;

// `struct sockaddr`: `sa_family` at 0; 16 bytes.
const SA_FAMILY: usize = 0;
// `struct sockaddr_in`: `sin_port` at 2, `sin_addr` at 4; 16 bytes.
const SOCKADDR_IN: usize = 16;
const SIN_PORT: usize = 2;
const SIN_ADDR: usize = 4;
// `struct sockaddr_in6`: `sin6_port` at 2, `sin6_flowinfo` at 4, `sin6_addr`
// at 8, `sin6_scope_id` at 24; 28 bytes.
const SOCKADDR_IN6: usize = 28;
const SIN6_ADDR: usize = 8;
/// `sizeof(sockaddr_storage)`.
const SOCKADDR_STORAGE: usize = 128;

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6; 8 bytes.
const POLLFD_SIZE: usize = 8;
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;

/// `struct iovec`: `iov_base` at 0, `iov_len` at 8; 16 bytes.
const IOVEC_SIZE: usize = 16;
const IOV_BASE: usize = 0;
const IOV_LEN: usize = 8;

/// `struct msghdr`: `msg_name` at 0, `msg_namelen` at 8, `msg_iov` at 16,
/// `msg_iovlen` at 24, `msg_control` at 32, `msg_controllen` at 40 and
/// `msg_flags` at 48; 56 bytes.
const MSGHDR_SIZE: usize = 56;
const MSG_NAME: usize = 0;
const MSG_NAMELEN: usize = 8;
const MSG_IOV: usize = 16;
const MSG_IOVLEN: usize = 24;
const MSG_CONTROL: usize = 32;
const MSG_CONTROLLEN: usize = 40;
const MSG_FLAGS: usize = 48;

/// `struct cmsghdr`: `cmsg_len` at 0, `cmsg_level` at 8, `cmsg_type` at 12;
/// 16 bytes. `CMSG_SPACE(sizeof(sockaddr_in))` and
/// `CMSG_LEN(sizeof(sockaddr_in))` are both 32.
const CMSHDR_SIZE: usize = 16;
const CMSG_LEN: usize = 0;
const CMSG_LEVEL: usize = 8;
const CMSG_TYPE: usize = 12;
const CMSG_DATA: usize = 16;
const CONTROL_LEN: usize = 32;

/// `htonl(INADDR_LOOPBACK)`: the bytes of `127.0.0.1`.
const INADDR_LOOPBACK: [u8; 4] = [127, 0, 0, 1];

/// `length()`: `sizeof(sockaddr_in)` or `sizeof(sockaddr_in6)`.
fn length(family: usize) -> usize {
    if family == AF_INET {
        SOCKADDR_IN
    } else {
        SOCKADDR_IN6
    }
}

/// `loopback(port)`: a zeroed `sockaddr_storage` with the loopback address of
/// `family` and `port` in network byte order.
fn loopback(family: usize, port: u16) -> [u8; SOCKADDR_STORAGE] {
    let mut address = [0u8; SOCKADDR_STORAGE];
    address[SA_FAMILY..SA_FAMILY + 2].copy_from_slice(&(family as u16).to_ne_bytes());
    address[SIN_PORT..SIN_PORT + 2].copy_from_slice(&port.to_be_bytes());
    if family == AF_INET {
        address[SIN_ADDR..SIN_ADDR + 4].copy_from_slice(&INADDR_LOOPBACK);
    } else {
        // `in6addr_loopback`: the last byte of `::1`.
        address[SIN6_ADDR + 15] = 1;
    }
    address
}

/// `any(port)`: the same with `INADDR_ANY` or `in6addr_any`.
fn any(family: usize, port: u16) -> [u8; SOCKADDR_STORAGE] {
    let mut address = loopback(family, port);
    if family == AF_INET {
        address[SIN_ADDR..SIN_ADDR + 4].copy_from_slice(&[0; 4]);
    } else {
        address[SIN6_ADDR..SIN6_ADDR + 16].copy_from_slice(&[0; 16]);
    }
    address
}

/// `port(address)`: `sin_port` or `sin6_port`, in host byte order. Both lie at
/// offset 2.
fn port(address: &[u8; SOCKADDR_STORAGE]) -> u16 {
    u16::from_be_bytes([address[SIN_PORT], address[SIN_PORT + 1]])
}

/// One to four hexadecimal digits, as one group of an IPv6 address: the group
/// and the offset after it, or `None` when `text` does not start with one.
fn hex_group(text: &[u8], at: usize) -> Option<(u16, usize)> {
    let mut value = 0u16;
    let mut end = at;
    while end < text.len() && end < at + 4 && text[end].is_ascii_hexdigit() {
        let digit = match text[end] {
            b'0'..=b'9' => text[end] - b'0',
            b'a'..=b'f' => text[end] - b'a' + 10,
            _ => text[end] - b'A' + 10,
        };
        value = value * 16 + digit as u16;
        end += 1;
    }
    if end == at {
        None
    } else {
        Some((value, end))
    }
}

/// A dotted quad that ends `text`, as the last two groups of an IPv6 address:
/// its four bytes, or `None` when `text` does not end with one at `at`.
fn dotted_quad(text: &[u8], at: usize) -> Option<[u8; 4]> {
    let mut bytes = [0u8; 4];
    let mut at = at;
    for (i, byte) in bytes.iter_mut().enumerate() {
        if i > 0 {
            if text.get(at) != Some(&b'.') {
                return None;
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
            return None;
        }
        *byte = value as u8;
    }
    if at == text.len() {
        Some(bytes)
    } else {
        None
    }
}

/// `inet_pton(AF_INET, text, dst)`: 1 when `text` is a dotted-quad address,
/// which is then at `dst` in network byte order; 0 when it is not one.
fn inet_pton4(dst: UPtr<u8>, text: &[u8]) -> i32 {
    let Some(bytes) = dotted_quad(text, 0) else {
        return 0;
    };
    dst.put(&bytes);
    1
}

/// `inet_pton(AF_INET6, text, dst)`: 1 when `text` is an IPv6 address, which
/// is then at `dst` in network byte order, with a `::` for one run of zero
/// groups and a dotted quad for the last two groups; 0 when it is not one.
fn inet_pton6(dst: UPtr<u8>, text: &[u8]) -> i32 {
    // The groups before `::`, then those after it.
    let mut head = [0u16; 8];
    let mut tail = [0u16; 8];
    let (mut before, mut after) = (0, 0);
    let mut at = 0;
    let mut gap = text.starts_with(b"::");
    if gap {
        at = 2;
    }
    while at < text.len() {
        // The IPv4 address of `::ffff:127.0.0.1`: two groups at the end.
        if let Some(quad) = dotted_quad(text, at) {
            if (if gap { 8 - after } else { 8 - before }) < 2 {
                return 0;
            }
            let groups = [
                u16::from_be_bytes([quad[0], quad[1]]),
                u16::from_be_bytes([quad[2], quad[3]]),
            ];
            for (i, group) in groups.iter().enumerate() {
                if gap {
                    tail[after + i] = *group;
                } else {
                    head[before + i] = *group;
                }
            }
            if gap {
                after += 2;
            } else {
                before += 2;
            }
            break;
        }
        let Some((value, next)) = hex_group(text, at) else {
            return 0;
        };
        if gap {
            if after == 8 {
                return 0;
            }
            tail[after] = value;
            after += 1;
        } else {
            if before == 8 {
                return 0;
            }
            head[before] = value;
            before += 1;
        }
        at = next;
        if at == text.len() {
            break;
        }
        if text[at] != b':' {
            return 0;
        }
        at += 1;
        // A trailing `:` is not an address.
        if at == text.len() {
            return 0;
        }
        // A second `:` is the gap, which ends the groups before it.
        if text[at] == b':' {
            if gap {
                return 0;
            }
            gap = true;
            at += 1;
        }
    }
    if gap {
        if before + after > 7 {
            return 0;
        }
    } else if before != 8 {
        return 0;
    }
    let mut bytes = [0u8; 16];
    for (i, group) in head[..before].iter().enumerate() {
        bytes[i * 2..i * 2 + 2].copy_from_slice(&group.to_be_bytes());
    }
    for (i, group) in tail[..after].iter().enumerate() {
        let at = (8 - after + i) * 2;
        bytes[at..at + 2].copy_from_slice(&group.to_be_bytes());
    }
    dst.put(&bytes);
    1
}

/// `local(fd)`: the `sockaddr_storage` that `getsockname` reports for `fd`.
fn local(m: &mut User, fd: usize, family: usize) -> [u8; SOCKADDR_STORAGE] {
    let result = m.room::<[u8; SOCKADDR_STORAGE]>(1);
    result.store([0; SOCKADDR_STORAGE]);
    let size = m.value(SOCKADDR_STORAGE as u32);
    let named = syscall(GETSOCKNAME, &[fd, result.0, size.0]);
    assert_eq!(named, 0, "getsockname({fd}) failed: errno={}", -named);
    assert_eq!(size.load(), length(family) as u32);
    let address = result.load();
    assert_eq!(u16::from_ne_bytes([address[0], address[1]]), family as u16);
    address
}

/// `bind_at(fd, address)`: `bind(fd, &address, length())`.
fn bind_at(m: &mut User, fd: usize, address: &[u8; SOCKADDR_STORAGE], family: usize) -> isize {
    let at = m.room::<u8>(length(family));
    at.put(&address[..length(family)]);
    syscall(BIND, &[fd, at.0, length(family)])
}

/// `connect_to(fd, address)`: `connect(fd, &address, length())`.
fn connect_to(m: &mut User, fd: usize, address: &[u8; SOCKADDR_STORAGE], family: usize) -> isize {
    let at = m.room::<u8>(length(family));
    at.put(&address[..length(family)]);
    syscall(CONNECT, &[fd, at.0, length(family)])
}

/// `disconnect(fd)`: `connect(fd, &{AF_UNSPEC}, sizeof(sa_family))`.
fn disconnect(m: &mut User, fd: usize) {
    let address = m.room::<[u8; SOCKADDR_IN]>(1);
    address.store([0; SOCKADDR_IN]);
    address.field::<u16>(SA_FAMILY).store(AF_UNSPEC as u16);
    let connected = syscall(CONNECT, &[fd, address.0, 2]);
    assert_eq!(
        connected, 0,
        "connect(AF_UNSPEC) failed: errno={}",
        -connected
    );
}

/// `expect_no_peer(fd)`: `getpeername` is `ENOTCONN`.
fn expect_no_peer(m: &mut User, fd: usize) {
    let address = m.room::<[u8; SOCKADDR_STORAGE]>(1);
    address.store([0; SOCKADDR_STORAGE]);
    let size = m.value(SOCKADDR_STORAGE as u32);
    let named = syscall(GETPEERNAME, &[fd, address.0, size.0]);
    assert_eq!(named, -ENOTCONN);
}

/// `expect_address(actual, expected)`: the family, the port and the address.
fn expect_address(
    actual: &[u8; SOCKADDR_STORAGE],
    expected: &[u8; SOCKADDR_STORAGE],
    family: usize,
) {
    assert_eq!(
        u16::from_ne_bytes([actual[0], actual[1]]),
        u16::from_ne_bytes([expected[0], expected[1]])
    );
    assert_eq!(port(actual), port(expected));
    if family == AF_INET {
        assert_eq!(
            &actual[SIN_ADDR..SIN_ADDR + 4],
            &expected[SIN_ADDR..SIN_ADDR + 4]
        );
    } else {
        assert_eq!(
            &actual[SIN6_ADDR..SIN6_ADDR + 16],
            &expected[SIN6_ADDR..SIN6_ADDR + 16]
        );
    }
}

/// `send_packet(sender, destination, data)`: one `sendto`, with its result.
fn send_packet(
    m: &mut User,
    sender: usize,
    destination: &[u8; SOCKADDR_STORAGE],
    family: usize,
    data: &[u8],
) {
    let at = m.room::<u8>(length(family));
    at.put(&destination[..length(family)]);
    let payload = m.bytes(data);
    let sent = syscall(
        SENDTO,
        &[sender, payload.0, data.len(), 0, at.0, length(family)],
    );
    assert_eq!(
        sent,
        data.len() as isize,
        "sendto(..) failed: errno={}",
        -sent
    );
}

/// `expect_packet(receiver, data, sender, peek)`: wait with `poll`, then one
/// `recvfrom` with `MSG_DONTWAIT`, and check its bytes and its source.
fn expect_packet(
    m: &mut User,
    receiver: usize,
    data: &[u8],
    sender: &[u8; SOCKADDR_STORAGE],
    family: usize,
    peek: bool,
) {
    let ready = m.room::<u8>(POLLFD_SIZE);
    ready.field::<i32>(POLLFD_FD).store(receiver as i32);
    ready.field::<u16>(POLLFD_EVENTS).store(POLLIN as u16);
    ready.field::<u16>(POLLFD_REVENTS).store(0);
    let polled = syscall(POLL, &[ready.0, 1, 2000]);
    assert_eq!(polled, 1, "poll(..) failed: errno={}", -polled);
    assert_ne!(ready.field::<u16>(POLLFD_REVENTS).load() & POLLIN as u16, 0);

    let buffer = m.room::<[u8; 64]>(1);
    buffer.store([0; 64]);
    let source = m.room::<[u8; SOCKADDR_STORAGE]>(1);
    source.store([0; SOCKADDR_STORAGE]);
    let size = m.value(SOCKADDR_STORAGE as u32);
    let flags = MSG_DONTWAIT | (if peek { MSG_PEEK } else { 0 });
    let received = syscall(RECVFROM, &[receiver, buffer.0, 64, flags, source.0, size.0]);
    assert_eq!(
        received,
        data.len() as isize,
        "recvfrom(..) failed: errno={}",
        -received
    );
    assert_eq!(&buffer.load()[..data.len()], data);
    assert_eq!(size.load(), length(family) as u32);
    expect_address(&source.load(), sender, family);
}

/// `queue_packet(receiver, sender, destination)`: send `queued`, then peek it
/// once, so that it is known to be in the queue.
fn queue_packet(
    m: &mut User,
    receiver: usize,
    sender: usize,
    destination: &[u8; SOCKADDR_STORAGE],
    family: usize,
) {
    send_packet(m, sender, destination, family, b"queued");
    let source = local(m, sender, family);
    expect_packet(m, receiver, b"queued", &source, family, true);
}

/// `drain_packet(receiver, sender)`: peek, consume, then `EAGAIN`.
fn drain_packet(m: &mut User, receiver: usize, sender: &[u8; SOCKADDR_STORAGE], family: usize) {
    expect_packet(m, receiver, b"queued", sender, family, true);
    expect_packet(m, receiver, b"queued", sender, family, false);
    let byte = m.room::<u8>(1);
    byte.store(0);
    let received = syscall(RECVFROM, &[receiver, byte.0, 1, MSG_DONTWAIT, 0, 0]);
    assert_eq!(received, -EAGAIN);
}

/// `CMSG_FIRSTHDR(&message)`: the first header of the control buffer, or
/// `None` when it cannot hold one.
fn cmsg_firsthdr(control: UPtr<u8>, control_len: usize) -> Option<UPtr<u8>> {
    if control_len < CMSHDR_SIZE {
        None
    } else {
        Some(control)
    }
}

/// `UdpDisconnectSemantics.ImplicitDisconnectPreservesQueuedDatagrams`.
fn implicit_disconnect_preserves_queued_datagrams(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);
    let (receiver, sender) = (receiver as usize, sender as usize);

    let sender_address = loopback(family, 0);
    assert_eq!(bind_at(m, sender, &sender_address, family), 0);
    let sender_address = local(m, sender, family);
    assert_eq!(connect_to(m, receiver, &sender_address, family), 0);
    let destination = local(m, receiver, family);
    assert_ne!(port(&destination), 0);
    queue_packet(m, receiver, sender, &destination, family);
    disconnect(m, receiver);
    expect_no_peer(m, receiver);
    assert_eq!(port(&local(m, receiver, family)), 0);
    let sender_address = local(m, sender, family);
    drain_packet(m, receiver, &sender_address, family);

    // `~Fd sender`, then `~Fd receiver`.
    syscall(CLOSE, &[sender]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.RebindAndDifferentPeerDoNotRefilterQueuedDatagrams`.
fn rebind_and_different_peer_do_not_refilter_queued_datagrams(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);
    let other = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(other >= 0, "socket(other) failed: errno={}", -other);
    let (receiver, sender, other) = (receiver as usize, sender as usize, other as usize);

    assert_eq!(bind_at(m, sender, &loopback(family, 0), family), 0);
    assert_eq!(bind_at(m, other, &loopback(family, 0), family), 0);
    let sender_address = local(m, sender, family);
    assert_eq!(connect_to(m, receiver, &sender_address, family), 0);
    let old = local(m, receiver, family);
    queue_packet(m, receiver, sender, &old, family);
    disconnect(m, receiver);

    // Reserve the released port so the new bind must choose a different one.
    let reserve = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(reserve >= 0, "socket(reserve) failed: errno={}", -reserve);
    let reserve = reserve as usize;
    let reserved = bind_at(m, reserve, &old, family);
    assert_eq!(reserved, 0, "bind(reserve) failed: errno={}", -reserved);
    let rebound = bind_at(m, receiver, &loopback(family, 0), family);
    assert_eq!(rebound, 0, "bind(receiver) failed: errno={}", -rebound);
    assert_ne!(port(&local(m, receiver, family)), port(&old));
    let other_address = local(m, other, family);
    assert_eq!(connect_to(m, receiver, &other_address, family), 0);
    let sender_address = local(m, sender, family);
    drain_packet(m, receiver, &sender_address, family);
    let receiver_address = local(m, receiver, family);
    send_packet(m, other, &receiver_address, family, b"new-peer");
    let other_address = local(m, other, family);
    expect_packet(m, receiver, b"new-peer", &other_address, family, false);

    syscall(CLOSE, &[reserve]);
    syscall(CLOSE, &[other]);
    syscall(CLOSE, &[sender]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.ExplicitNonzeroPortSurvivesDisconnect`.
fn explicit_nonzero_port_survives_disconnect(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let probe = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(probe >= 0, "socket(probe) failed: errno={}", -probe);
    let (receiver, probe) = (receiver as usize, probe as usize);

    assert_eq!(bind_at(m, probe, &loopback(family, 0), family), 0);
    let fixed = local(m, probe, family);
    disconnect(m, probe);
    let bound = bind_at(m, receiver, &fixed, family);
    assert_eq!(bound, 0, "bind(receiver) failed: errno={}", -bound);
    assert_eq!(bind_at(m, probe, &loopback(family, 0), family), 0);
    let probe_address = local(m, probe, family);
    assert_eq!(connect_to(m, receiver, &probe_address, family), 0);
    disconnect(m, receiver);
    expect_address(&local(m, receiver, family), &fixed, family);
    expect_no_peer(m, receiver);
    send_packet(m, probe, &fixed, family, b"still-bound");
    let probe_address = local(m, probe, family);
    expect_packet(m, receiver, b"still-bound", &probe_address, family, false);

    syscall(CLOSE, &[probe]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.BindPortZeroReleasesPortButRetainsExplicitAddress`.
fn bind_port_zero_releases_port_but_retains_explicit_address(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let probe = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(probe >= 0, "socket(probe) failed: errno={}", -probe);
    let (receiver, probe) = (receiver as usize, probe as usize);

    assert_eq!(bind_at(m, receiver, &loopback(family, 0), family), 0);
    let old = local(m, receiver, family);
    assert_ne!(port(&old), 0);
    disconnect(m, receiver);
    expect_address(&local(m, receiver, family), &loopback(family, 0), family);
    let bound = bind_at(m, probe, &old, family);
    assert_eq!(bound, 0, "bind(probe) failed: errno={}", -bound);

    syscall(CLOSE, &[probe]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.ConnectPortZeroIsNotUnspecDisconnect`.
fn connect_port_zero_is_not_unspec_disconnect(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let receiver = receiver as usize;

    let connected = connect_to(m, receiver, &loopback(family, 0), family);
    assert_eq!(connected, 0, "connect(..) failed: errno={}", -connected);
    let bound = local(m, receiver, family);
    assert_ne!(port(&bound), 0);
    let expected = loopback(family, port(&bound));
    expect_address(&bound, &expected, family);
    expect_no_peer(m, receiver);
    let payload = m.value(b'x');
    let sent = syscall(SENDTO, &[receiver, payload.0, 1, MSG_DONTWAIT, 0, 0]);
    assert_eq!(sent, 1, "send(..) failed: errno={}", -sent);
    disconnect(m, receiver);
    assert_eq!(port(&local(m, receiver, family)), 0);

    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.DisconnectClearsBindToDevice`.
fn disconnect_clears_bind_to_device(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let receiver = receiver as usize;

    let device = m.bytes(b"lo\0");
    let set = syscall(
        SETSOCKOPT,
        &[receiver, SOL_SOCKET, SO_BINDTODEVICE, device.0, 3],
    );
    assert_eq!(set, 0, "setsockopt(SO_BINDTODEVICE) failed: errno={}", -set);
    let actual = m.room::<u8>(SOCKADDR_IN);
    actual.put(&[0; SOCKADDR_IN]);
    let size = m.value(SOCKADDR_IN as u32);
    let got = syscall(
        GETSOCKOPT,
        &[receiver, SOL_SOCKET, SO_BINDTODEVICE, actual.0, size.0],
    );
    assert_eq!(got, 0, "getsockopt(SO_BINDTODEVICE) failed: errno={}", -got);
    assert!(actual.holds(b"lo\0"));
    disconnect(m, receiver);
    size.store(SOCKADDR_IN as u32);
    let got = syscall(
        GETSOCKOPT,
        &[receiver, SOL_SOCKET, SO_BINDTODEVICE, actual.0, size.0],
    );
    assert_eq!(got, 0);
    assert_eq!(size.load(), 0);

    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.PortZeroPeerMatchesEverySourcePortInSharedPortLookup`.
fn port_zero_peer_matches_every_source_port_in_shared_port_lookup(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let other = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(other >= 0, "socket(other) failed: errno={}", -other);
    let first_sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        first_sender >= 0,
        "socket(first_sender) failed: errno={}",
        -first_sender
    );
    let second_sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        second_sender >= 0,
        "socket(second_sender) failed: errno={}",
        -second_sender
    );
    let (receiver, other, first_sender, second_sender) = (
        receiver as usize,
        other as usize,
        first_sender as usize,
        second_sender as usize,
    );

    let enabled = m.value(1i32);
    let set = syscall(
        SETSOCKOPT,
        &[receiver, SOL_SOCKET, SO_REUSEADDR, enabled.0, 4],
    );
    assert_eq!(set, 0);
    let set = syscall(SETSOCKOPT, &[other, SOL_SOCKET, SO_REUSEADDR, enabled.0, 4]);
    assert_eq!(set, 0);
    assert_eq!(bind_at(m, receiver, &loopback(family, 0), family), 0);
    let destination = local(m, receiver, family);
    assert_ne!(port(&destination), 0);
    let bound = bind_at(m, other, &destination, family);
    assert_eq!(bound, 0, "bind(other) failed: errno={}", -bound);
    assert_eq!(bind_at(m, first_sender, &loopback(family, 0), family), 0);
    assert_eq!(bind_at(m, second_sender, &loopback(family, 0), family), 0);
    let second = local(m, second_sender, family);
    let first = local(m, first_sender, family);
    assert_ne!(port(&first), port(&second));
    let connected = connect_to(m, receiver, &loopback(family, 0), family);
    assert_eq!(connected, 0, "connect(..) failed: errno={}", -connected);
    expect_no_peer(m, receiver);

    send_packet(m, first_sender, &destination, family, b"first-source");
    let first_address = local(m, first_sender, family);
    expect_packet(m, receiver, b"first-source", &first_address, family, false);
    send_packet(m, second_sender, &destination, family, b"second-source");
    let second_address = local(m, second_sender, family);
    expect_packet(
        m,
        receiver,
        b"second-source",
        &second_address,
        family,
        false,
    );
    let byte = m.room::<u8>(1);
    byte.store(0);
    let received = syscall(RECVFROM, &[other, byte.0, 1, MSG_DONTWAIT, 0, 0]);
    assert_eq!(received, -EAGAIN);

    syscall(CLOSE, &[second_sender]);
    syscall(CLOSE, &[first_sender]);
    syscall(CLOSE, &[other]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.RepeatedUnconnectedDisconnectPreservesQueue`.
fn repeated_unconnected_disconnect_preserves_queue(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);
    let (receiver, sender) = (receiver as usize, sender as usize);

    assert_eq!(bind_at(m, receiver, &loopback(family, 0), family), 0);
    assert_eq!(bind_at(m, sender, &loopback(family, 0), family), 0);
    let destination = local(m, receiver, family);
    queue_packet(m, receiver, sender, &destination, family);
    for _ in 0..3 {
        disconnect(m, receiver);
        expect_no_peer(m, receiver);
    }
    let sender_address = local(m, sender, family);
    drain_packet(m, receiver, &sender_address, family);

    syscall(CLOSE, &[sender]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.FailedRebindDoesNotDiscardQueue`.
fn failed_rebind_does_not_discard_queue(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);
    let occupied = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        occupied >= 0,
        "socket(occupied) failed: errno={}",
        -occupied
    );
    let (receiver, sender, occupied) = (receiver as usize, sender as usize, occupied as usize);

    assert_eq!(bind_at(m, sender, &loopback(family, 0), family), 0);
    assert_eq!(bind_at(m, occupied, &loopback(family, 0), family), 0);
    let sender_address = local(m, sender, family);
    assert_eq!(connect_to(m, receiver, &sender_address, family), 0);
    let destination = local(m, receiver, family);
    queue_packet(m, receiver, sender, &destination, family);
    disconnect(m, receiver);
    let occupied_address = local(m, occupied, family);
    assert_eq!(bind_at(m, receiver, &occupied_address, family), -EADDRINUSE);
    assert_eq!(port(&local(m, receiver, family)), 0);
    let sender_address = local(m, sender, family);
    drain_packet(m, receiver, &sender_address, family);

    syscall(CLOSE, &[occupied]);
    syscall(CLOSE, &[sender]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.WildcardPortZeroDisconnectClearsSelectedAddressAndPort`.
fn wildcard_port_zero_disconnect_clears_selected_address_and_port(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let peer = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(peer >= 0, "socket(peer) failed: errno={}", -peer);
    let (receiver, peer) = (receiver as usize, peer as usize);

    assert_eq!(bind_at(m, peer, &loopback(family, 0), family), 0);
    assert_eq!(bind_at(m, receiver, &any(family, 0), family), 0);
    let peer_address = local(m, peer, family);
    assert_eq!(connect_to(m, receiver, &peer_address, family), 0);
    let selected = local(m, receiver, family);
    assert_ne!(port(&selected), 0);
    expect_address(&selected, &loopback(family, port(&selected)), family);
    disconnect(m, receiver);
    expect_address(&local(m, receiver, family), &any(family, 0), family);
    expect_no_peer(m, receiver);

    syscall(CLOSE, &[peer]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.WildcardFixedPortDisconnectClearsOnlySelectedAddress`.
fn wildcard_fixed_port_disconnect_clears_only_selected_address(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let peer = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(peer >= 0, "socket(peer) failed: errno={}", -peer);
    let (receiver, peer) = (receiver as usize, peer as usize);

    assert_eq!(bind_at(m, peer, &any(family, 0), family), 0);
    let fixed = local(m, peer, family);
    disconnect(m, peer);
    assert_eq!(bind_at(m, receiver, &fixed, family), 0);
    assert_eq!(bind_at(m, peer, &loopback(family, 0), family), 0);
    let peer_address = local(m, peer, family);
    assert_eq!(connect_to(m, receiver, &peer_address, family), 0);
    expect_address(
        &local(m, receiver, family),
        &loopback(family, port(&fixed)),
        family,
    );
    disconnect(m, receiver);
    expect_address(&local(m, receiver, family), &fixed, family);
    expect_no_peer(m, receiver);
    send_packet(
        m,
        peer,
        &loopback(family, port(&fixed)),
        family,
        b"wildcard",
    );
    let peer_address = local(m, peer, family);
    expect_packet(m, receiver, b"wildcard", &peer_address, family, false);

    syscall(CLOSE, &[peer]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.PeekInqAndPollRetainReadinessUntilConsumption`.
fn peek_inq_and_poll_retain_readiness_until_consumption(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);
    let (receiver, sender) = (receiver as usize, sender as usize);

    assert_eq!(bind_at(m, sender, &loopback(family, 0), family), 0);
    let sender_address = local(m, sender, family);
    assert_eq!(connect_to(m, receiver, &sender_address, family), 0);
    let destination = local(m, receiver, family);
    send_packet(m, sender, &destination, family, b"old-readable");
    let sender_address = local(m, sender, family);
    expect_packet(m, receiver, b"old-readable", &sender_address, family, true);
    disconnect(m, receiver);
    let available = m.value(-1i32);
    let got = syscall(IOCTL, &[receiver, FIONREAD, available.0]);
    assert_eq!(got, 0, "ioctl(FIONREAD) failed: errno={}", -got);
    assert_eq!(available.load(), 12);
    let sender_address = local(m, sender, family);
    expect_packet(m, receiver, b"old-readable", &sender_address, family, true);
    assert_eq!(syscall(IOCTL, &[receiver, FIONREAD, available.0]), 0);
    assert_eq!(available.load(), 12);
    let sender_address = local(m, sender, family);
    expect_packet(m, receiver, b"old-readable", &sender_address, family, false);
    assert_eq!(syscall(IOCTL, &[receiver, FIONREAD, available.0]), 0);
    assert_eq!(available.load(), 0);
    let ready = m.room::<u8>(POLLFD_SIZE);
    ready.field::<i32>(POLLFD_FD).store(receiver as i32);
    ready.field::<u16>(POLLFD_EVENTS).store(POLLIN as u16);
    ready.field::<u16>(POLLFD_REVENTS).store(0);
    assert_eq!(syscall(POLL, &[ready.0, 1, 0]), 0);
    assert_eq!(ready.field::<u16>(POLLFD_REVENTS).load() & POLLIN as u16, 0);

    syscall(CLOSE, &[sender]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.FirstConnectDoesNotRefilterPreviouslyQueuedDatagrams`.
fn first_connect_does_not_refilter_previously_queued_datagrams(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);
    let other = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(other >= 0, "socket(other) failed: errno={}", -other);
    let (receiver, sender, other) = (receiver as usize, sender as usize, other as usize);

    assert_eq!(bind_at(m, receiver, &loopback(family, 0), family), 0);
    assert_eq!(bind_at(m, sender, &loopback(family, 0), family), 0);
    assert_eq!(bind_at(m, other, &loopback(family, 0), family), 0);
    let destination = local(m, receiver, family);
    queue_packet(m, receiver, sender, &destination, family);
    let other_address = local(m, other, family);
    assert_eq!(connect_to(m, receiver, &other_address, family), 0);
    let sender_address = local(m, sender, family);
    drain_packet(m, receiver, &sender_address, family);
    let receiver_address = local(m, receiver, family);
    send_packet(m, other, &receiver_address, family, b"current-peer");
    let other_address = local(m, other, family);
    expect_packet(m, receiver, b"current-peer", &other_address, family, false);

    syscall(CLOSE, &[other]);
    syscall(CLOSE, &[sender]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.ReleasedPortSendtoAutobindsAndPreservesExplicitAddress`.
fn released_port_sendto_autobinds_and_preserves_explicit_address(m: &mut User, family: usize) {
    let sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let reserve = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(reserve >= 0, "socket(reserve) failed: errno={}", -reserve);
    let (sender, receiver, reserve) = (sender as usize, receiver as usize, reserve as usize);

    assert_eq!(bind_at(m, receiver, &loopback(family, 0), family), 0);
    assert_eq!(bind_at(m, sender, &loopback(family, 0), family), 0);
    let old = local(m, sender, family);
    disconnect(m, sender);
    expect_address(&local(m, sender, family), &loopback(family, 0), family);
    let bound = bind_at(m, reserve, &old, family);
    assert_eq!(bound, 0, "bind(reserve) failed: errno={}", -bound);
    let receiver_address = local(m, receiver, family);
    send_packet(m, sender, &receiver_address, family, b"autobind");
    let rebound = local(m, sender, family);
    assert_ne!(port(&rebound), 0);
    assert_ne!(port(&rebound), port(&old));
    expect_address(&rebound, &loopback(family, port(&rebound)), family);
    expect_packet(m, receiver, b"autobind", &rebound, family, false);

    syscall(CLOSE, &[reserve]);
    syscall(CLOSE, &[receiver]);
    syscall(CLOSE, &[sender]);
}

/// `UdpDisconnectSemantics.ZeroLengthReceiveConsumesQueuedDatagramAfterDisconnect`.
fn zero_length_receive_consumes_queued_datagram_after_disconnect(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);
    let (receiver, sender) = (receiver as usize, sender as usize);

    assert_eq!(bind_at(m, sender, &loopback(family, 0), family), 0);
    let sender_address = local(m, sender, family);
    assert_eq!(connect_to(m, receiver, &sender_address, family), 0);
    let destination = local(m, receiver, family);
    send_packet(m, sender, &destination, family, b"consume-whole");
    let sender_address = local(m, sender, family);
    expect_packet(m, receiver, b"consume-whole", &sender_address, family, true);
    disconnect(m, receiver);
    let source = m.room::<[u8; SOCKADDR_STORAGE]>(1);
    source.store([0; SOCKADDR_STORAGE]);
    let size = m.value(SOCKADDR_STORAGE as u32);
    let received = syscall(RECVFROM, &[receiver, 0, 0, MSG_DONTWAIT, source.0, size.0]);
    assert_eq!(received, 0, "recvfrom(..) failed: errno={}", -received);
    assert_eq!(size.load(), length(family) as u32);
    expect_address(&source.load(), &local(m, sender, family), family);
    let ready = m.room::<u8>(POLLFD_SIZE);
    ready.field::<i32>(POLLFD_FD).store(receiver as i32);
    ready.field::<u16>(POLLFD_EVENTS).store(POLLIN as u16);
    ready.field::<u16>(POLLFD_REVENTS).store(0);
    assert_eq!(syscall(POLL, &[ready.0, 1, 0]), 0);
    let byte = m.room::<u8>(1);
    byte.store(0);
    let received = syscall(RECVFROM, &[receiver, byte.0, 1, MSG_DONTWAIT, 0, 0]);
    assert_eq!(received, -EAGAIN);

    syscall(CLOSE, &[sender]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.ZeroLengthPeekAndTruncPreserveQueuedDatagramAfterDisconnect`.
fn zero_length_peek_and_trunc_preserve_queued_datagram_after_disconnect(
    m: &mut User,
    family: usize,
) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);
    let (receiver, sender) = (receiver as usize, sender as usize);

    assert_eq!(bind_at(m, sender, &loopback(family, 0), family), 0);
    let sender_address = local(m, sender, family);
    assert_eq!(connect_to(m, receiver, &sender_address, family), 0);
    let destination = local(m, receiver, family);
    send_packet(m, sender, &destination, family, b"peek-whole");
    let sender_address = local(m, sender, family);
    expect_packet(m, receiver, b"peek-whole", &sender_address, family, true);
    disconnect(m, receiver);
    let source = m.room::<[u8; SOCKADDR_STORAGE]>(1);
    source.store([0; SOCKADDR_STORAGE]);
    let size = m.value(SOCKADDR_STORAGE as u32);
    let received = syscall(
        RECVFROM,
        &[receiver, 0, 0, MSG_PEEK | MSG_DONTWAIT, source.0, size.0],
    );
    assert_eq!(received, 0);
    expect_address(&source.load(), &local(m, sender, family), family);
    assert_eq!(size.load(), length(family) as u32);
    let received = syscall(
        RECVFROM,
        &[receiver, 0, 0, MSG_PEEK | MSG_TRUNC | MSG_DONTWAIT, 0, 0],
    );
    assert_eq!(received, 10, "recv(..) failed: errno={}", -received);
    let sender_address = local(m, sender, family);
    expect_packet(m, receiver, b"peek-whole", &sender_address, family, false);

    syscall(CLOSE, &[sender]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpDisconnectSemantics.EmptyDatagramRemainsReadableAfterDisconnect`.
fn empty_datagram_remains_readable_after_disconnect(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);
    let (receiver, sender) = (receiver as usize, sender as usize);

    assert_eq!(bind_at(m, sender, &loopback(family, 0), family), 0);
    let sender_address = local(m, sender, family);
    assert_eq!(connect_to(m, receiver, &sender_address, family), 0);
    let destination = local(m, receiver, family);
    send_packet(m, sender, &destination, family, b"");
    let sender_address = local(m, sender, family);
    expect_packet(m, receiver, b"", &sender_address, family, true);
    disconnect(m, receiver);
    let available = m.value(-1i32);
    assert_eq!(syscall(IOCTL, &[receiver, FIONREAD, available.0]), 0);
    assert_eq!(available.load(), 0);
    let sender_address = local(m, sender, family);
    expect_packet(m, receiver, b"", &sender_address, family, true);
    let sender_address = local(m, sender, family);
    expect_packet(m, receiver, b"", &sender_address, family, false);
    let ready = m.room::<u8>(POLLFD_SIZE);
    ready.field::<i32>(POLLFD_FD).store(receiver as i32);
    ready.field::<u16>(POLLFD_EVENTS).store(POLLIN as u16);
    ready.field::<u16>(POLLFD_REVENTS).store(0);
    assert_eq!(syscall(POLL, &[ready.0, 1, 0]), 0);

    syscall(CLOSE, &[sender]);
    syscall(CLOSE, &[receiver]);
}

/// The `receive_original(peek_only)` lambda of the ancillary test.
fn receive_original(
    m: &mut User,
    receiver: usize,
    peer: &[u8; SOCKADDR_IN],
    original: &[u8; SOCKADDR_IN],
    peek_only: bool,
) {
    let data = m.room::<u8>(16);
    data.put(&[0; 16]);
    let control = m.room::<u8>(CONTROL_LEN);
    control.put(&[0; CONTROL_LEN]);
    let source = m.room::<u8>(SOCKADDR_IN);
    source.put(&[0; SOCKADDR_IN]);
    let vector = m.room::<u8>(IOVEC_SIZE);
    vector.field::<usize>(IOV_BASE).store(data.0);
    vector.field::<usize>(IOV_LEN).store(16);
    let message = m.room::<u8>(MSGHDR_SIZE);
    message.put(&[0; MSGHDR_SIZE]);
    message.field::<usize>(MSG_NAME).store(source.0);
    message.field::<u32>(MSG_NAMELEN).store(SOCKADDR_IN as u32);
    message.field::<usize>(MSG_IOV).store(vector.0);
    message.field::<usize>(MSG_IOVLEN).store(1);
    message.field::<usize>(MSG_CONTROL).store(control.0);
    message.field::<usize>(MSG_CONTROLLEN).store(CONTROL_LEN);
    message.field::<i32>(MSG_FLAGS).store(0);

    let flags = MSG_DONTWAIT | (if peek_only { MSG_PEEK } else { 0 });
    let received = syscall(RECVMSG, &[receiver, message.0, flags]);
    assert_eq!(received, 16, "recvmsg(..) failed: errno={}", -received);

    assert!(data.holds(b"old-destination\0"));
    assert_eq!(
        source.field::<u16>(SIN_PORT).load(),
        u16::from_ne_bytes([peer[SIN_PORT], peer[SIN_PORT + 1]])
    );
    assert_eq!(
        source.field::<u32>(SIN_ADDR).load(),
        u32::from_ne_bytes([
            peer[SIN_ADDR],
            peer[SIN_ADDR + 1],
            peer[SIN_ADDR + 2],
            peer[SIN_ADDR + 3]
        ])
    );
    assert_eq!(
        message.field::<i32>(MSG_FLAGS).load() & MSG_CTRUNC as i32,
        0
    );
    let control_len = message.field::<usize>(MSG_CONTROLLEN).load();
    let header = cmsg_firsthdr(control, control_len);
    assert!(header.is_some(), "CMSG_FIRSTHDR(..) is null");
    let header = header.unwrap();
    assert_eq!(header.field::<i32>(CMSG_LEVEL).load(), IPPROTO_IP as i32);
    assert_eq!(header.field::<i32>(CMSG_TYPE).load(), IP_ORIGDSTADDR as i32);
    assert_eq!(header.field::<usize>(CMSG_LEN).load(), CONTROL_LEN);
    let destination = header.at(CMSG_DATA);
    assert_eq!(destination.field::<u16>(SA_FAMILY).load(), AF_INET as u16);
    assert_eq!(
        destination.field::<u16>(SIN_PORT).load(),
        u16::from_ne_bytes([original[SIN_PORT], original[SIN_PORT + 1]])
    );
    assert_eq!(
        destination.field::<u32>(SIN_ADDR).load(),
        u32::from_ne_bytes([
            original[SIN_ADDR],
            original[SIN_ADDR + 1],
            original[SIN_ADDR + 2],
            original[SIN_ADDR + 3]
        ])
    );
}

/// `UdpDisconnectAncillary.OriginalDestinationSurvivesDisconnectAndDifferentPortRebind`.
fn original_destination_survives_disconnect_and_different_port_rebind(m: &mut User) {
    let receiver = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let sender = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);
    let reserve = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    assert!(reserve >= 0, "socket(reserve) failed: errno={}", -reserve);
    let (receiver, sender, reserve) = (receiver as usize, sender as usize, reserve as usize);

    let peer = m.room::<[u8; SOCKADDR_IN]>(1);
    peer.store([0; SOCKADDR_IN]);
    peer.field::<u16>(SA_FAMILY).store(AF_INET as u16);
    peer.field::<u8>(SIN_ADDR).put(&INADDR_LOOPBACK);
    let bound = syscall(BIND, &[sender, peer.0, SOCKADDR_IN]);
    assert_eq!(bound, 0, "bind(sender) failed: errno={}", -bound);
    let size = m.value(SOCKADDR_IN as u32);
    let named = syscall(GETSOCKNAME, &[sender, peer.0, size.0]);
    assert_eq!(named, 0, "getsockname(sender) failed: errno={}", -named);
    let connected = syscall(CONNECT, &[receiver, peer.0, SOCKADDR_IN]);
    assert_eq!(connected, 0, "connect(..) failed: errno={}", -connected);
    let original = m.room::<[u8; SOCKADDR_IN]>(1);
    original.store([0; SOCKADDR_IN]);
    let size = m.value(SOCKADDR_IN as u32);
    let named = syscall(GETSOCKNAME, &[receiver, original.0, size.0]);
    assert_eq!(named, 0, "getsockname(receiver) failed: errno={}", -named);
    let enabled = m.value(1i32);
    let set = syscall(
        SETSOCKOPT,
        &[receiver, IPPROTO_IP, IP_RECVORIGDSTADDR, enabled.0, 4],
    );
    assert_eq!(
        set, 0,
        "setsockopt(IP_RECVORIGDSTADDR) failed: errno={}",
        -set
    );
    let payload = m.bytes(b"old-destination\0");
    let sent = syscall(SENDTO, &[sender, payload.0, 16, 0, original.0, SOCKADDR_IN]);
    assert_eq!(sent, 16, "sendto(..) failed: errno={}", -sent);
    let ready = m.room::<u8>(POLLFD_SIZE);
    ready.field::<i32>(POLLFD_FD).store(receiver as i32);
    ready.field::<u16>(POLLFD_EVENTS).store(POLLIN as u16);
    ready.field::<u16>(POLLFD_REVENTS).store(0);
    let polled = syscall(POLL, &[ready.0, 1, 2000]);
    assert_eq!(polled, 1, "poll(..) failed: errno={}", -polled);
    let peek = m.room::<u8>(16);
    peek.put(&[0; 16]);
    let received = syscall(
        RECVFROM,
        &[receiver, peek.0, 16, MSG_PEEK | MSG_DONTWAIT, 0, 0],
    );
    assert_eq!(received, 16, "recv(..) failed: errno={}", -received);
    disconnect(m, receiver);

    receive_original(m, receiver, &peer.load(), &original.load(), true);
    let bound = syscall(BIND, &[reserve, original.0, SOCKADDR_IN]);
    assert_eq!(bound, 0, "bind(reserve) failed: errno={}", -bound);
    let rebound = m.room::<[u8; SOCKADDR_IN]>(1);
    rebound.store(original.load());
    rebound.field::<u16>(SIN_PORT).store(0);
    let rebound_result = syscall(BIND, &[receiver, rebound.0, SOCKADDR_IN]);
    assert_eq!(
        rebound_result, 0,
        "bind(receiver) failed: errno={}",
        -rebound_result
    );
    let size = m.value(SOCKADDR_IN as u32);
    let named = syscall(GETSOCKNAME, &[receiver, rebound.0, size.0]);
    assert_eq!(named, 0, "getsockname(receiver) failed: errno={}", -named);
    let rebound_address = rebound.load();
    assert_ne!(
        &rebound_address[SIN_PORT..SIN_PORT + 2],
        &original.load()[SIN_PORT..SIN_PORT + 2]
    );
    receive_original(m, receiver, &peer.load(), &original.load(), false);

    syscall(CLOSE, &[reserve]);
    syscall(CLOSE, &[sender]);
    syscall(CLOSE, &[receiver]);
}

/// `UdpSendAddressFamily.IPv4RejectsIPv6Destination`.
fn ipv4_rejects_ipv6_destination(m: &mut User) {
    for mapped in [false, true] {
        for use_sendmsg in [false, true] {
            for port in [0u16, 12345] {
                let sender = syscall(SOCKET, &[AF_INET, SOCK_DGRAM | SOCK_NONBLOCK, 0]);
                assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);
                let sender = sender as usize;

                let destination = m.room::<u8>(SOCKADDR_IN6);
                destination.put(&[0; SOCKADDR_IN6]);
                destination.field::<u16>(SIN_PORT).store(port.to_be());
                destination.field::<u16>(SA_FAMILY).store(AF_INET6 as u16);
                let text: &[u8] = if mapped { b"::ffff:127.0.0.1" } else { b"::1" };
                assert_eq!(inet_pton6(destination.at(SIN6_ADDR), text), 1);
                let payload = m.value(b'x');
                let result = if use_sendmsg {
                    let vector = m.room::<u8>(IOVEC_SIZE);
                    vector.field::<usize>(IOV_BASE).store(payload.0);
                    vector.field::<usize>(IOV_LEN).store(1);
                    let message = m.room::<u8>(MSGHDR_SIZE);
                    message.put(&[0; MSGHDR_SIZE]);
                    message.field::<usize>(MSG_NAME).store(destination.0);
                    message.field::<u32>(MSG_NAMELEN).store(SOCKADDR_IN6 as u32);
                    message.field::<usize>(MSG_IOV).store(vector.0);
                    message.field::<usize>(MSG_IOVLEN).store(1);
                    message.field::<usize>(MSG_CONTROL).store(0);
                    message.field::<usize>(MSG_CONTROLLEN).store(0);
                    message.field::<i32>(MSG_FLAGS).store(0);
                    syscall(SENDMSG, &[sender, message.0, 0])
                } else {
                    syscall(
                        SENDTO,
                        &[sender, payload.0, 1, 0, destination.0, SOCKADDR_IN6],
                    )
                };
                assert_eq!(result, -EAFNOSUPPORT);

                let local_address = m.room::<u8>(SOCKADDR_IN);
                local_address.put(&[0; SOCKADDR_IN]);
                let address_length = m.value(SOCKADDR_IN as u32);
                let named = syscall(GETSOCKNAME, &[sender, local_address.0, address_length.0]);
                assert_eq!(named, 0, "getsockname(..) failed: errno={}", -named);
                assert_eq!(local_address.field::<u16>(SA_FAMILY).load(), AF_INET as u16);
                assert_eq!(local_address.field::<u32>(SIN_ADDR).load(), 0);

                syscall(CLOSE, &[sender]);
            }
        }
    }
}

/// `UdpReceiveAddressBinding.ExplicitUnicastBindRejectsBroadcast`.
fn explicit_unicast_bind_rejects_broadcast(m: &mut User) {
    let receiver = syscall(SOCKET, &[AF_INET, SOCK_DGRAM | SOCK_NONBLOCK, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let sender = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);
    let (receiver, sender) = (receiver as usize, sender as usize);

    let local_address = m.room::<u8>(SOCKADDR_IN);
    local_address.put(&[0; SOCKADDR_IN]);
    local_address.field::<u16>(SA_FAMILY).store(AF_INET as u16);
    local_address
        .field::<[u8; 4]>(SIN_ADDR)
        .store(INADDR_LOOPBACK);
    let bound = syscall(BIND, &[receiver, local_address.0, SOCKADDR_IN]);
    assert_eq!(bound, 0, "bind(receiver) failed: errno={}", -bound);
    let address_length = m.value(SOCKADDR_IN as u32);
    let named = syscall(GETSOCKNAME, &[receiver, local_address.0, address_length.0]);
    assert_eq!(named, 0, "getsockname(receiver) failed: errno={}", -named);
    let enabled = m.value(1i32);
    let set = syscall(
        SETSOCKOPT,
        &[sender, SOL_SOCKET, SO_BROADCAST, enabled.0, 4],
    );
    assert_eq!(set, 0, "setsockopt(SO_BROADCAST) failed: errno={}", -set);
    let broadcast = m.room::<u8>(SOCKADDR_IN);
    broadcast.put(&local_address.field::<[u8; SOCKADDR_IN]>(0).load());
    assert_eq!(inet_pton4(broadcast.at(SIN_ADDR), b"127.255.255.255"), 1);
    let b = m.bytes(b"B");
    let sent = syscall(SENDTO, &[sender, b.0, 1, 0, broadcast.0, SOCKADDR_IN]);
    assert_eq!(sent, 1, "sendto(..) failed: errno={}", -sent);
    let ready = m.room::<u8>(POLLFD_SIZE);
    ready.field::<i32>(POLLFD_FD).store(receiver as i32);
    ready.field::<u16>(POLLFD_EVENTS).store(POLLIN as u16);
    ready.field::<u16>(POLLFD_REVENTS).store(0);
    assert_eq!(syscall(POLL, &[ready.0, 1, 100]), 0);
    let u = m.bytes(b"U");
    let sent = syscall(SENDTO, &[sender, u.0, 1, 0, local_address.0, SOCKADDR_IN]);
    assert_eq!(sent, 1, "sendto(..) failed: errno={}", -sent);
    assert_eq!(syscall(POLL, &[ready.0, 1, 2000]), 1);
    let payload = m.value(0u8);
    let received = syscall(RECVFROM, &[receiver, payload.0, 1, MSG_DONTWAIT, 0, 0]);
    assert_eq!(received, 1);
    assert_eq!(payload.load(), b'U');
    let received = syscall(RECVFROM, &[receiver, payload.0, 1, MSG_DONTWAIT, 0, 0]);
    assert_eq!(received, -EAGAIN);

    syscall(CLOSE, &[sender]);
    syscall(CLOSE, &[receiver]);
}

pub fn main() {
    // The test has 37 cases and keeps every `sockaddr_storage` that it reads;
    // a quarter of a megabyte is enough for all of them.
    let mut m = User::new(0x40000);
    original_destination_survives_disconnect_and_different_port_rebind(&mut m);
    ipv4_rejects_ipv6_destination(&mut m);
    explicit_unicast_bind_rejects_broadcast(&mut m);

    for family in [AF_INET, AF_INET6] {
        implicit_disconnect_preserves_queued_datagrams(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        rebind_and_different_peer_do_not_refilter_queued_datagrams(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        explicit_nonzero_port_survives_disconnect(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        bind_port_zero_releases_port_but_retains_explicit_address(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        connect_port_zero_is_not_unspec_disconnect(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        disconnect_clears_bind_to_device(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        port_zero_peer_matches_every_source_port_in_shared_port_lookup(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        repeated_unconnected_disconnect_preserves_queue(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        failed_rebind_does_not_discard_queue(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        wildcard_port_zero_disconnect_clears_selected_address_and_port(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        wildcard_fixed_port_disconnect_clears_only_selected_address(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        peek_inq_and_poll_retain_readiness_until_consumption(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        first_connect_does_not_refilter_previously_queued_datagrams(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        released_port_sendto_autobinds_and_preserves_explicit_address(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        zero_length_receive_consumes_queued_datagram_after_disconnect(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        zero_length_peek_and_trunc_preserve_queued_datagram_after_disconnect(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        empty_datagram_remains_readable_after_disconnect(&mut m, family);
    }
    exit_group(0)
}
