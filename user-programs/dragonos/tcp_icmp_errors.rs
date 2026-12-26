//! DragonOS, `tcp_icmp_errors.cc`: an established TCP connection ignores an
//! ICMP error that quotes a segment it never sent, and keeps the error of its
//! own segment in `SO_ERROR`; a `connect` that is still sending its SYN ends
//! with `ECONNREFUSED` when an error quotes that SYN; and the error is then on
//! the socket's error queue, whichever call reads it, for `AF_INET` always and
//! for `AF_INET6` only with `IPV6_RECVERR` set.
//! From `tcp_icmp_errors.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const POLL: usize = 7;
const MMAP: usize = 9;
const MUNMAP: usize = 11;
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
const CLOCK_GETTIME: usize = 228;

// Errors, as a system call returns them.
const EAGAIN: isize = 11;
const EFAULT: isize = 14;
const EPROTO: isize = 71;
const ENOTCONN: isize = 107;
const ECONNREFUSED: isize = 111;
const EINPROGRESS: isize = 115;

// Address families, socket types, protocols and socket options.
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const SOCK_STREAM: usize = 1;
const SOCK_RAW: usize = 3;
const SOCK_NONBLOCK: usize = 0x800;
const SOL_IP: usize = 0;
const SOL_IPV6: usize = 41;
const SOL_SOCKET: usize = 1;
const SO_ERROR: usize = 4;
const IP_RECVERR: usize = 11;
const IPV6_RECVERR: usize = 25;
const IPPROTO_IP: usize = 0;
const IPPROTO_ICMP: usize = 1;
const IPPROTO_TCP: usize = 6;
const IPPROTO_ICMPV6: usize = 58;

// Message flags.
const MSG_OOB: usize = 0x1;
const MSG_PEEK: usize = 0x2;
const MSG_DONTWAIT: usize = 0x40;
const MSG_ERRQUEUE: usize = 0x2000;
const MSG_NOSIGNAL: usize = 0x4000;

// `poll` events.
const POLLIN: u16 = 0x001;
const POLLOUT: u16 = 0x004;
const POLLERR: u16 = 0x008;
const POLLHUP: u16 = 0x010;

// The `mmap` of `ScalarFaultStillConsumesQueuedError`.
const PROT_NONE: usize = 0;
const MAP_PRIVATE: usize = 2;
const MAP_ANONYMOUS: usize = 0x20;
const PAGE: usize = 0x1000;

/// The clock of `std::chrono::steady_clock`.
const CLOCK_MONOTONIC: usize = 1;

/// `struct sockaddr`: `sa_family` at 0.
const SA_FAMILY: usize = 0;
/// `struct sockaddr_in`: 16 bytes, `sin_port` at 2, `sin_addr` at 4.
const SOCKADDR_IN: usize = 16;
const SIN_PORT: usize = 2;
const SIN_ADDR: usize = 4;
/// `struct sockaddr_in6`: 28 bytes, `sin6_addr` at 8.
const SOCKADDR_IN6: usize = 28;
const SIN6_ADDR: usize = 8;
/// `sizeof(sockaddr_storage)`.
const SOCKADDR_STORAGE: usize = 128;

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6; 8 bytes.
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;

/// `struct iovec`: `iov_base` at 0, `iov_len` at 8; 16 bytes.
const IOV_BASE: usize = 0;
const IOV_LEN: usize = 8;

/// `struct msghdr`: `msg_name` at 0, `msg_namelen` at 8, `msg_iov` at 16,
/// `msg_iovlen` at 24, `msg_control` at 32, `msg_controllen` at 40 and
/// `msg_flags` at 48; 56 bytes.
const MSGHDR_SIZE: usize = 56;
const MSG_IOV: usize = 16;
const MSG_IOVLEN: usize = 24;
const MSG_CONTROL: usize = 32;
const MSG_CONTROLLEN: usize = 40;

/// `struct cmsghdr`: `cmsg_len` at 0, `cmsg_level` at 8, `cmsg_type` at 12;
/// 16 bytes.
const CMSHDR_SIZE: usize = 16;
const CMSG_LEN: usize = 0;
const CMSG_LEVEL: usize = 8;
const CMSG_TYPE: usize = 12;
const CMSG_DATA: usize = 16;

/// `struct sock_extended_err`: 16 bytes.
const SOCK_EXTENDED_ERR_SIZE: usize = 16;
const EE_ERRNO: usize = 0;
const EE_TYPE: usize = 5;
const EE_CODE: usize = 6;

/// `CMSG_LEN(sizeof(struct sock_extended_err))`.
const CMSG_LEN_EXTENDED_ERR: usize = CMSHDR_SIZE + SOCK_EXTENDED_ERR_SIZE;

/// `std::array<uint8_t, 2048> bytes` of `CaptureTcp`.
const CAPTURE_CAP: usize = 2048;
/// `std::vector<uint8_t> quote`: the 40 bytes of an IPv6 header and a packet.
const QUOTE_CAP: usize = 40 + CAPTURE_CAP;
/// `std::vector<uint8_t> bytes` of `InjectError`: the 8 bytes of an ICMP
/// message and the quote.
const ICMP_CAP: usize = 8 + QUOTE_CAP;
/// `std::array<char, 256> payload` and `control` of `CheckSynErrorQueue`.
const PAYLOAD_CAP: usize = 256;
const CONTROL_CAP: usize = 256;

/// The memory that the C program has on its stack, for one case at a time.
struct Buffers {
    capture: UPtr<u8>,
    /// The quote of `CaptureTcp`, and `future` or `wrong_port`, its copies.
    quote: UPtr<u8>,
    copy: UPtr<u8>,
    icmp: UPtr<u8>,
    payload: UPtr<u8>,
    control: UPtr<u8>,
    /// `sockaddr_storage address`, `source`, `destination` and `peer`.
    address: UPtr<u8>,
    source: UPtr<u8>,
    destination: UPtr<u8>,
    peer: UPtr<u8>,
    /// `sockaddr_storage error_destination`.
    error_destination: UPtr<u8>,
    pollfd: UPtr<u8>,
    iovec: UPtr<u8>,
    msghdr: UPtr<u8>,
    /// `char byte`, `char delivered` and the `"x"` of `send`.
    byte: UPtr<u8>,
    delivered: UPtr<u8>,
    x: UPtr<u8>,
    /// The `int` and the `socklen_t` that the calls fill.
    value: UPtr<i32>,
    length: UPtr<u32>,
    error_length: UPtr<u32>,
    /// The `struct timespec` of the clock.
    time: UPtr<[i64; 2]>,
}

impl Buffers {
    fn new(m: &mut User) -> Self {
        Buffers {
            capture: m.room::<u8>(CAPTURE_CAP),
            quote: m.room::<u8>(QUOTE_CAP),
            copy: m.room::<u8>(QUOTE_CAP),
            icmp: m.room::<u8>(ICMP_CAP),
            payload: m.room::<u8>(PAYLOAD_CAP),
            control: m.room::<u8>(CONTROL_CAP),
            address: m.room::<u8>(SOCKADDR_STORAGE),
            source: m.room::<u8>(SOCKADDR_STORAGE),
            destination: m.room::<u8>(SOCKADDR_STORAGE),
            peer: m.room::<u8>(SOCKADDR_STORAGE),
            error_destination: m.room::<u8>(SOCKADDR_STORAGE),
            pollfd: m.room::<u8>(8),
            iovec: m.room::<u8>(16),
            msghdr: m.room::<u8>(MSGHDR_SIZE),
            byte: m.room::<u8>(1),
            delivered: m.room::<u8>(1),
            x: m.room::<u8>(1),
            value: m.room::<i32>(1),
            length: m.room::<u32>(1),
            error_length: m.room::<u32>(1),
            time: m.room::<[i64; 2]>(1),
        }
    }
}

/// `AddressLength(family)`.
fn address_length(family: usize) -> usize {
    if family == AF_INET {
        SOCKADDR_IN
    } else {
        SOCKADDR_IN6
    }
}

/// `Loopback(family)`: a zeroed `sockaddr_storage` with the loopback address.
fn loopback(dst: UPtr<u8>, family: usize) {
    dst.put(&[0u8; SOCKADDR_STORAGE]);
    dst.field::<u16>(SA_FAMILY).store(family as u16);
    if family == AF_INET {
        // `htonl(INADDR_LOOPBACK)`: 127.0.0.1 in network byte order.
        dst.field::<u32>(SIN_ADDR).store(0x0100_007f);
    } else {
        // `in6addr_loopback`: `::1`.
        dst.at(SIN6_ADDR + 15).store(1);
    }
}

/// `Port(storage)`: the port at offset 2, as the two bytes that are there.
fn port(address: UPtr<u8>) -> u16 {
    address.field::<u16>(SIN_PORT).load()
}

/// `memcmp(data, &port, 2) == 0`: the two bytes of a port, in network order,
/// as they lie in a `sockaddr_in` or a `sockaddr_in6`.
fn has_port(data: UPtr<u8>, address: UPtr<u8>) -> bool {
    data.load() == address.field::<u8>(SIN_PORT).load()
        && data.at(1).load() == address.field::<u8>(SIN_PORT + 1).load()
}

/// `memcmp(data, other, size) == 0`.
fn holds_bytes(data: UPtr<u8>, other: UPtr<u8>, size: usize) -> bool {
    (0..size).all(|i| data.at(i).load() == other.at(i).load())
}

/// `SetErrorOption(fd, family, enabled)`.
fn set_error_option(b: &Buffers, fd: usize, family: usize, enabled: bool) {
    let level = if family == AF_INET { SOL_IP } else { SOL_IPV6 };
    let option = if family == AF_INET {
        IP_RECVERR
    } else {
        IPV6_RECVERR
    };
    b.value.store(enabled as i32);
    let set = syscall(SETSOCKOPT, &[fd, level, option, b.value.0, 4]);
    assert_eq!(set, 0, "setsockopt(..) failed: errno={}", -set);
}

/// `getsockopt(fd, SOL_SOCKET, SO_ERROR, &value, &length) == 0`, with `value`
/// set to `initial` and `length` to 4 first; the value that it returns.
fn so_error(b: &Buffers, fd: usize, initial: i32) -> i32 {
    b.value.store(initial);
    b.length.store(4);
    let got = syscall(
        GETSOCKOPT,
        &[fd, SOL_SOCKET, SO_ERROR, b.value.0, b.length.0],
    );
    assert_eq!(got, 0, "getsockopt(SO_ERROR) failed: errno={}", -got);
    b.value.load()
}

/// `Checksum(bytes, size)`: the one's complement of the sum of the big-endian
/// words.
fn checksum(bytes: UPtr<u8>, size: usize) -> u16 {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i < size {
        sum += (bytes.at(i).load() as u32) << 8;
        if i + 1 < size {
            sum += bytes.at(i + 1).load() as u32;
        }
        i += 2;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// `memcpy(dst, src, size)`.
fn copy(dst: UPtr<u8>, src: UPtr<u8>, size: usize) {
    for i in 0..size {
        dst.at(i).store(src.at(i).load());
    }
}

/// `pollfd{fd, events, 0}`.
fn set_pollfd(b: &Buffers, fd: isize, events: u16) {
    b.pollfd.field::<i32>(POLLFD_FD).store(fd as i32);
    b.pollfd.field::<u16>(POLLFD_EVENTS).store(events);
    b.pollfd.field::<u16>(POLLFD_REVENTS).store(0);
}

/// `poll(&ready, 1, timeout)`.
fn poll(b: &Buffers, timeout: usize) -> isize {
    syscall(POLL, &[b.pollfd.0, 1, timeout])
}

/// The `revents` that the kernel wrote.
fn revents(b: &Buffers) -> u16 {
    b.pollfd.field::<u16>(POLLFD_REVENTS).load()
}

/// `expect_no_peer()`: `getpeername` fails with `ENOTCONN`.
fn expect_no_peer(b: &Buffers, client: usize) {
    b.peer.put(&[0u8; SOCKADDR_STORAGE]);
    b.length.store(SOCKADDR_STORAGE as u32);
    let named = syscall(GETPEERNAME, &[client, b.peer.0, b.length.0]);
    assert_eq!(named, -ENOTCONN, "getpeername(..) failed: errno={}", -named);
}

/// `std::chrono::steady_clock::now()`, in nanoseconds.
fn now_ns(b: &Buffers) -> i64 {
    assert_eq!(syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, b.time.0]), 0);
    let [seconds, nanoseconds] = b.time.load();
    seconds * 1_000_000_000 + nanoseconds
}

/// `CaptureTcp(fd, family, source, destination, syn)`: the packet of the
/// handshake that has the two ports, as the C program's
/// `std::vector<uint8_t>`; its length, or 0 when the deadline passes.
fn capture_tcp(
    b: &Buffers,
    fd: isize,
    family: usize,
    source: UPtr<u8>,
    destination: UPtr<u8>,
    syn: bool,
) -> usize {
    b.capture.put(&[0u8; CAPTURE_CAP]);
    let deadline = now_ns(b) + 1_000_000_000;
    while now_ns(b) < deadline {
        set_pollfd(b, fd, POLLIN);
        if poll(b, 100) <= 0 {
            continue;
        }
        let got = syscall(
            RECVFROM,
            &[fd as usize, b.capture.0, CAPTURE_CAP, MSG_DONTWAIT, 0, 0],
        );
        if got <= 0 {
            continue;
        }
        let got = got as usize;
        let offset = if family == AF_INET {
            (b.capture.at(0).load() & 15) as usize * 4
        } else {
            0
        };
        if got < offset + 20 {
            continue;
        }
        let tcp = b.capture.at(offset);
        if !has_port(tcp, source) || !has_port(tcp.at(2), destination) {
            continue;
        }
        let wanted = if syn { 0x02 } else { 0x10 };
        if tcp.at(13).load() & 0x16 != wanted {
            continue;
        }
        if family == AF_INET {
            copy(b.quote, b.capture, got);
            return got;
        }
        // The IPv6 header that the error quotes, then the packet.
        b.quote.put(&[0u8; QUOTE_CAP]);
        b.quote.at(0).store(0x60);
        b.quote.at(4).store((got >> 8) as u8);
        b.quote.at(5).store(got as u8);
        b.quote.at(6).store(IPPROTO_TCP as u8);
        b.quote.at(7).store(64);
        b.quote.at(23).store(1);
        b.quote.at(39).store(1);
        copy(b.quote.at(40), b.capture, got);
        return 40 + got;
    }
    0
}

/// `InjectError(family, quote, type, code)`: an ICMP error that quotes the
/// packet, sent from a raw socket to the loopback address.
fn inject_error(b: &Buffers, family: usize, quote: UPtr<u8>, len: usize, kind: u8, code: u8) {
    let sender = syscall(
        SOCKET,
        &[
            family,
            SOCK_RAW,
            if family == AF_INET {
                IPPROTO_ICMP
            } else {
                IPPROTO_ICMPV6
            },
        ],
    );
    assert!(
        sender >= 0,
        "socket(SOCK_RAW, ..) failed: errno={}",
        -sender
    );
    let size = 8 + len;
    b.icmp.put(&[0u8; ICMP_CAP]);
    b.icmp.at(0).store(kind);
    b.icmp.at(1).store(code);
    copy(b.icmp.at(8), quote, len);
    if family == AF_INET {
        let sum = checksum(b.icmp, size);
        b.icmp.at(2).store((sum >> 8) as u8);
        b.icmp.at(3).store((sum & 0xff) as u8);
    }
    loopback(b.destination, family);
    let sent = syscall(
        SENDTO,
        &[
            sender as usize,
            b.icmp.0,
            size,
            0,
            b.destination.0,
            address_length(family),
        ],
    );
    assert_eq!(sent, size as isize, "sendto(..) failed: errno={}", -sent);
    // `~Fd`.
    syscall(CLOSE, &[sender as usize]);
}

/// `CMSG_FIRSTHDR(&message)`.
fn cmsg_firsthdr(control: UPtr<u8>, control_len: usize) -> Option<UPtr<u8>> {
    if control_len < CMSHDR_SIZE {
        None
    } else {
        Some(control)
    }
}

/// `CMSG_NXTHDR(&message, cmsg)`.
fn cmsg_nxthdr(control: UPtr<u8>, control_len: usize, header: UPtr<u8>) -> Option<UPtr<u8>> {
    let len = header.field::<usize>(CMSG_LEN).load();
    if len < CMSHDR_SIZE {
        return None;
    }
    let at = header.0 - control.0 + ((len + 7) & !7);
    if at + CMSHDR_SIZE > control_len {
        return None;
    }
    let next = control.at(at);
    let next_len = next.field::<usize>(CMSG_LEN).load();
    if at + ((next_len + 7) & !7) > control_len {
        return None;
    }
    Some(next)
}

/// `TcpIcmpErrors.EstablishedErrorPolicyPreservesConnection`.
fn established_error_policy_preserves_connection(b: &Buffers, family: usize, enabled: bool) {
    let capture = syscall(SOCKET, &[family, SOCK_RAW | SOCK_NONBLOCK, IPPROTO_TCP]);
    assert!(
        capture >= 0,
        "socket(SOCK_RAW | SOCK_NONBLOCK, IPPROTO_TCP) failed: errno={}",
        -capture
    );
    let listener = syscall(SOCKET, &[family, SOCK_STREAM, IPPROTO_IP]);
    assert!(
        listener >= 0,
        "socket(SOCK_STREAM) failed: errno={}",
        -listener
    );
    let client = syscall(SOCKET, &[family, SOCK_STREAM, IPPROTO_IP]);
    assert!(client >= 0, "socket(SOCK_STREAM) failed: errno={}", -client);
    set_error_option(b, client as usize, family, enabled);

    let length = address_length(family);
    loopback(b.address, family);
    let bound = syscall(BIND, &[listener as usize, b.address.0, length]);
    assert_eq!(bound, 0, "bind(..) failed: errno={}", -bound);
    b.length.store(length as u32);
    let named = syscall(GETSOCKNAME, &[listener as usize, b.address.0, b.length.0]);
    assert_eq!(named, 0, "getsockname(..) failed: errno={}", -named);
    assert_eq!(syscall(LISTEN, &[listener as usize, 1]), 0);
    let connected = syscall(CONNECT, &[client as usize, b.address.0, length]);
    assert_eq!(connected, 0, "connect(..) failed: errno={}", -connected);
    let accepted = syscall(ACCEPT, &[listener as usize, 0, 0]);
    assert!(accepted >= 0, "accept(..) failed: errno={}", -accepted);

    loopback(b.source, family);
    b.length.store(length as u32);
    let named = syscall(GETSOCKNAME, &[client as usize, b.source.0, b.length.0]);
    assert_eq!(named, 0, "getsockname(..) failed: errno={}", -named);
    let len = capture_tcp(b, capture, family, b.source, b.address, false);
    assert!(len != 0, "handshake ACK capture");

    let transport = if family == AF_INET {
        (b.quote.at(0).load() & 15) as usize * 4
    } else {
        40
    };
    // `auto future = quote;`, with the sequence number one on.
    copy(b.copy, b.quote, len);
    let seq = u32::from_be(b.copy.field::<u32>(transport + 4).load());
    b.copy
        .field::<u32>(transport + 4)
        .store(seq.wrapping_add(1).to_be());
    let kind = if family == AF_INET { 3 } else { 1 };
    let code = if family == AF_INET { 3 } else { 4 };
    inject_error(b, family, b.copy, len, kind, code);
    set_pollfd(b, client, POLLERR);
    assert_eq!(poll(b, 30), 0, "future quoted sequence must be ignored");
    assert_eq!(so_error(b, client as usize, -1), 0);

    // `auto wrong_port = quote;`, with the source port changed.
    copy(b.copy, b.quote, len);
    b.copy
        .at(transport)
        .store(b.copy.at(transport).load() ^ 0x40);
    inject_error(b, family, b.copy, len, kind, code);
    b.pollfd.field::<u16>(POLLFD_REVENTS).store(0);
    assert_eq!(poll(b, 30), 0, "different quoted tuple must be ignored");
    assert_eq!(so_error(b, client as usize, -1), 0);

    if family == AF_INET6 {
        inject_error(b, family, b.quote, len, 5, 17);
        b.pollfd.field::<u16>(POLLFD_REVENTS).store(0);
        assert_eq!(poll(b, 200), if enabled { 1 } else { 0 });
        assert_eq!(so_error(b, client as usize, -1), EPROTO as i32);
        assert_eq!(so_error(b, client as usize, -1), 0);
    }

    inject_error(b, family, b.quote, len, kind, code);
    set_pollfd(b, client, POLLERR);
    assert_eq!(poll(b, 200), if enabled { 1 } else { 0 });
    if enabled {
        assert_ne!(revents(b) & POLLERR, 0);
    }
    if !enabled {
        // An empty ordinary read neither fails for nor consumes a soft error.
        b.delivered.store(0);
        let got = syscall(
            RECVFROM,
            &[client as usize, b.delivered.0, 1, MSG_DONTWAIT, 0, 0],
        );
        assert_eq!(got, -EAGAIN);
    }
    assert_eq!(so_error(b, client as usize, 0), ECONNREFUSED as i32);
    assert_eq!(so_error(b, client as usize, -1), 0);

    // `char byte{}; iovec iov{&byte, 1}; msghdr message{};`
    b.byte.store(0);
    b.iovec.field::<usize>(IOV_BASE).store(b.byte.0);
    b.iovec.field::<usize>(IOV_LEN).store(1);
    b.msghdr.put(&[0u8; MSGHDR_SIZE]);
    b.msghdr.field::<usize>(MSG_IOV).store(b.iovec.0);
    b.msghdr.field::<usize>(MSG_IOVLEN).store(1);
    let got = syscall(
        RECVMSG,
        &[client as usize, b.msghdr.0, MSG_ERRQUEUE | MSG_DONTWAIT],
    );
    assert_eq!(got, -EAGAIN);

    b.x.store(b'x');
    let sent = syscall(SENDTO, &[client as usize, b.x.0, 1, MSG_NOSIGNAL, 0, 0]);
    assert_eq!(sent, 1);

    set_pollfd(b, accepted, POLLIN);
    assert_eq!(poll(b, 1000), 1);
    let got = syscall(
        RECVFROM,
        &[accepted as usize, b.byte.0, 1, MSG_DONTWAIT, 0, 0],
    );
    assert_eq!(got, 1);
    assert_eq!(b.byte.load(), b'x');

    // The `Fd`s close, in reverse order.
    for fd in [accepted, client, listener, capture] {
        syscall(CLOSE, &[fd as usize]);
    }
}

/// `TcpIcmpErrors.PassiveOpenInheritsAtSynNotAccept`.
fn passive_open_inherits_at_syn_not_accept(b: &Buffers, family: usize, enabled: bool) {
    let listener = syscall(SOCKET, &[family, SOCK_STREAM, IPPROTO_IP]);
    assert!(
        listener >= 0,
        "socket(SOCK_STREAM) failed: errno={}",
        -listener
    );
    let client = syscall(SOCKET, &[family, SOCK_STREAM, IPPROTO_IP]);
    assert!(client >= 0, "socket(SOCK_STREAM) failed: errno={}", -client);
    set_error_option(b, listener as usize, family, enabled);

    let length = address_length(family);
    loopback(b.address, family);
    let bound = syscall(BIND, &[listener as usize, b.address.0, length]);
    assert_eq!(bound, 0, "bind(..) failed: errno={}", -bound);
    b.length.store(length as u32);
    let named = syscall(GETSOCKNAME, &[listener as usize, b.address.0, b.length.0]);
    assert_eq!(named, 0, "getsockname(..) failed: errno={}", -named);
    assert_eq!(syscall(LISTEN, &[listener as usize, 1]), 0);
    let connected = syscall(CONNECT, &[client as usize, b.address.0, length]);
    assert_eq!(connected, 0, "connect(..) failed: errno={}", -connected);
    // The option of the listener changes, but the accepted socket keeps the
    // one that it inherited with its SYN.
    set_error_option(b, listener as usize, family, !enabled);

    let accepted = syscall(ACCEPT, &[listener as usize, 0, 0]);
    assert!(accepted >= 0, "accept(..) failed: errno={}", -accepted);
    let level = if family == AF_INET { SOL_IP } else { SOL_IPV6 };
    let option = if family == AF_INET {
        IP_RECVERR
    } else {
        IPV6_RECVERR
    };
    b.value.store(-1);
    b.length.store(4);
    let got = syscall(
        GETSOCKOPT,
        &[accepted as usize, level, option, b.value.0, b.length.0],
    );
    assert_eq!(got, 0, "getsockopt(..) failed: errno={}", -got);
    assert_eq!(b.value.load(), enabled as i32);

    for fd in [accepted, client, listener] {
        syscall(CLOSE, &[fd as usize]);
    }
}

/// `CheckSynErrorQueue(family, enabled, scalar_mode)`: the seven scalar
/// adapters of the test read the same error queue.
fn check_syn_error_queue(b: &Buffers, family: usize, enabled: bool, scalar_mode: usize) {
    let capture = syscall(SOCKET, &[family, SOCK_RAW | SOCK_NONBLOCK, IPPROTO_TCP]);
    assert!(
        capture >= 0,
        "socket(SOCK_RAW | SOCK_NONBLOCK, IPPROTO_TCP) failed: errno={}",
        -capture
    );
    let listener = syscall(SOCKET, &[family, SOCK_STREAM, IPPROTO_IP]);
    assert!(
        listener >= 0,
        "socket(SOCK_STREAM) failed: errno={}",
        -listener
    );
    let blocker = syscall(SOCKET, &[family, SOCK_STREAM, IPPROTO_IP]);
    assert!(
        blocker >= 0,
        "socket(SOCK_STREAM) failed: errno={}",
        -blocker
    );
    let client = syscall(SOCKET, &[family, SOCK_STREAM | SOCK_NONBLOCK, IPPROTO_IP]);
    assert!(
        client >= 0,
        "socket(SOCK_STREAM | SOCK_NONBLOCK) failed: errno={}",
        -client
    );

    let length = address_length(family);
    loopback(b.address, family);
    let bound = syscall(BIND, &[listener as usize, b.address.0, length]);
    assert_eq!(bound, 0, "bind(..) failed: errno={}", -bound);
    b.length.store(length as u32);
    let named = syscall(GETSOCKNAME, &[listener as usize, b.address.0, b.length.0]);
    assert_eq!(named, 0, "getsockname(..) failed: errno={}", -named);
    // A zero-backlog listener admits its first child, then silently leaves the
    // next SYN pending: a real SYN_SENT, without firewall helpers.
    assert_eq!(syscall(LISTEN, &[listener as usize, 0]), 0);
    let connected = syscall(CONNECT, &[blocker as usize, b.address.0, length]);
    assert_eq!(connected, 0, "connect(..) failed: errno={}", -connected);

    set_error_option(b, client as usize, family, enabled);
    let connecting = syscall(CONNECT, &[client as usize, b.address.0, length]);
    assert_eq!(connecting, -EINPROGRESS);
    set_pollfd(b, client, POLLOUT);
    assert_eq!(poll(b, 20), 0, "backlog did not hold SYN_SENT");

    loopback(b.source, family);
    b.length.store(length as u32);
    let named = syscall(GETSOCKNAME, &[client as usize, b.source.0, b.length.0]);
    assert_eq!(named, 0, "getsockname(..) failed: errno={}", -named);
    let len = capture_tcp(b, capture, family, b.source, b.address, true);
    assert!(len != 0, "real outstanding SYN");

    let kind = if family == AF_INET { 3 } else { 1 };
    let code = if family == AF_INET { 3 } else { 4 };
    inject_error(b, family, b.quote, len, kind, code);
    set_pollfd(b, client, POLLOUT);
    assert_eq!(poll(b, 1000), 1);
    assert_ne!(revents(b) & POLLERR, 0);
    assert_ne!(revents(b) & POLLHUP, 0);

    expect_no_peer(b, client as usize);
    assert_eq!(so_error(b, client as usize, 0), ECONNREFUSED as i32);
    expect_no_peer(b, client as usize);

    // `std::array<char, 256> payload{}, control{};`
    b.payload.put(&[0u8; PAYLOAD_CAP]);
    b.control.put(&[0u8; CONTROL_CAP]);
    b.iovec.field::<usize>(IOV_BASE).store(b.payload.0);
    b.iovec.field::<usize>(IOV_LEN).store(PAYLOAD_CAP);
    b.msghdr.put(&[0u8; MSGHDR_SIZE]);
    b.msghdr.field::<usize>(MSG_IOV).store(b.iovec.0);
    b.msghdr.field::<usize>(MSG_IOVLEN).store(1);
    b.msghdr.field::<usize>(MSG_CONTROL).store(b.control.0);
    b.msghdr.field::<usize>(MSG_CONTROLLEN).store(CONTROL_CAP);

    let queued = family == AF_INET || enabled;
    b.error_destination.put(&[0u8; SOCKADDR_STORAGE]);
    b.error_length.store(SOCKADDR_STORAGE as u32);
    let got: isize = match scalar_mode {
        0 => syscall(
            RECVMSG,
            &[client as usize, b.msghdr.0, MSG_ERRQUEUE | MSG_DONTWAIT],
        ),
        1 => syscall(
            RECVFROM,
            &[
                client as usize,
                b.payload.0,
                PAYLOAD_CAP,
                MSG_ERRQUEUE | MSG_OOB | MSG_PEEK,
                b.error_destination.0,
                b.error_length.0,
            ],
        ),
        2 => syscall(RECVFROM, &[client as usize, 0, 0, MSG_ERRQUEUE, 0, 0]),
        3 => {
            let at = ok(syscall(
                MMAP,
                &[
                    0,
                    PAGE,
                    PROT_NONE,
                    MAP_PRIVATE | MAP_ANONYMOUS,
                    usize::MAX,
                    0,
                ],
            ));
            let got = syscall(RECVFROM, &[client as usize, at, 20, MSG_ERRQUEUE, 0, 0]);
            assert_eq!(syscall(MUNMAP, &[at, PAGE]), 0);
            got
        }
        4 => syscall(
            RECVFROM,
            &[
                client as usize,
                b.payload.0,
                PAYLOAD_CAP,
                MSG_ERRQUEUE,
                usize::MAX,
                b.error_length.0,
            ],
        ),
        5 => syscall(
            RECVFROM,
            &[
                client as usize,
                b.payload.0,
                PAYLOAD_CAP,
                MSG_ERRQUEUE,
                b.error_destination.0,
                0,
            ],
        ),
        6 => syscall(
            RECVFROM,
            &[
                client as usize,
                b.payload.0,
                PAYLOAD_CAP,
                MSG_ERRQUEUE,
                0,
                usize::MAX,
            ],
        ),
        _ => unreachable!(),
    };

    if queued {
        if scalar_mode == 3 || scalar_mode == 4 || scalar_mode == 5 {
            assert_eq!(got, -EFAULT);
        } else if scalar_mode == 2 {
            assert_eq!(got, 0);
        } else {
            assert!(got >= 20);
            assert!(has_port(b.payload, b.source));
            assert!(has_port(b.payload.at(2), b.address));
        }
        if scalar_mode == 1 {
            assert_eq!(b.error_length.load(), address_length(family) as u32);
            assert_eq!(
                b.error_destination.field::<u16>(SA_FAMILY).load(),
                family as u16
            );
            assert_eq!(port(b.error_destination), port(b.address));
            if family == AF_INET {
                assert_eq!(
                    b.error_destination.field::<u32>(SIN_ADDR).load(),
                    b.address.field::<u32>(SIN_ADDR).load()
                );
            } else {
                assert!(holds_bytes(
                    b.error_destination.at(SIN6_ADDR),
                    b.address.at(SIN6_ADDR),
                    16
                ));
            }
        }
        if scalar_mode == 0 {
            let control_len = b.msghdr.field::<usize>(MSG_CONTROLLEN).load();
            let level = if family == AF_INET { SOL_IP } else { SOL_IPV6 };
            let option = if family == AF_INET {
                IP_RECVERR
            } else {
                IPV6_RECVERR
            };
            let mut found = false;
            let mut header = cmsg_firsthdr(b.control, control_len);
            while let Some(cmsg) = header {
                if cmsg.field::<i32>(CMSG_LEVEL).load() as usize == level
                    && cmsg.field::<i32>(CMSG_TYPE).load() as usize == option
                {
                    assert!(cmsg.field::<usize>(CMSG_LEN).load() >= CMSG_LEN_EXTENDED_ERR);
                    let error = cmsg.at(CMSG_DATA);
                    assert_eq!(error.field::<u32>(EE_ERRNO).load(), ECONNREFUSED as u32);
                    assert_eq!(error.field::<u8>(EE_TYPE).load(), kind);
                    assert_eq!(error.field::<u8>(EE_CODE).load(), code);
                    found = true;
                }
                header = cmsg_nxthdr(b.control, control_len, cmsg);
            }
            assert!(found);
        }
    } else {
        assert_eq!(got, -EAGAIN);
    }

    // PEEK and TRUNC are not requests to keep the error, and a fault or a zero
    // length consumes a dequeued error too.
    let got = syscall(
        RECVFROM,
        &[
            client as usize,
            b.payload.0,
            PAYLOAD_CAP,
            MSG_ERRQUEUE,
            0,
            0,
        ],
    );
    assert_eq!(got, -EAGAIN);
    assert_eq!(so_error(b, client as usize, -1), 0);
    expect_no_peer(b, client as usize);

    for fd in [client, blocker, listener, capture] {
        syscall(CLOSE, &[fd as usize]);
    }
}

pub fn main() {
    let mut m = User::new(0x8000);
    let b = Buffers::new(&mut m);
    // `INSTANTIATE_TEST_SUITE_P(DualStack, TcpIcmpErrors,
    //                           testing::Combine(testing::Values(AF_INET, AF_INET6),
    //                                           testing::Bool()))`.
    const PARAMETERS: [(usize, bool); 4] = [
        (AF_INET, false),
        (AF_INET, true),
        (AF_INET6, false),
        (AF_INET6, true),
    ];
    for &(family, enabled) in &PARAMETERS {
        established_error_policy_preserves_connection(&b, family, enabled);
    }
    for &(family, enabled) in &PARAMETERS {
        passive_open_inherits_at_syn_not_accept(&b, family, enabled);
    }
    // The seven tests that share `CheckSynErrorQueue`, in the order of gtest.
    for scalar_mode in 0..=6 {
        for &(family, enabled) in &PARAMETERS {
            check_syn_error_queue(&b, family, enabled, scalar_mode);
        }
    }
    exit_group(0)
}
