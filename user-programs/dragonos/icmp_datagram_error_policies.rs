//! DragonOS, `icmp_datagram_error_policies.cc`: what a datagram socket and a
//! raw socket report when an ICMP error arrives for them. The PMTU policy of a
//! connected UDP socket does not suppress the `ECONNREFUSED` of a closed port;
//! a raw socket reports a hard error only when it is connected or has
//! `IP_RECVERR` set, and with `IP_RECVERR` has the quoted bytes on its error
//! queue; a
//! parameter problem keeps its pointer; a quote that does not match the socket
//! is dropped while its valid counterpart is reported; an unknown type of IPv6
//! error becomes `EPROTO` and keeps its raw information; turning `IP_RECVERR`
//! off empties the queue but keeps the pending `SO_ERROR`; and ordinary data
//! and the extended error stay independent, for `AF_INET` and `AF_INET6`.
//! From `icmp_datagram_error_policies.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const POLL: usize = 7;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const RECVMSG: usize = 47;
const BIND: usize = 49;
const GETSOCKNAME: usize = 51;
const SETSOCKOPT: usize = 54;
const GETSOCKOPT: usize = 55;

// Errors, as a system call returns them.
const EAGAIN: i32 = 11;
const EPROTO: i32 = 71;
const ECONNREFUSED: i32 = 111;
const EHOSTUNREACH: i32 = 113;

// Address families, socket types, protocols and socket options.
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const SOCK_DGRAM: usize = 2;
const SOCK_RAW: usize = 3;
const SOCK_NONBLOCK: usize = 0x800;
const SOL_SOCKET: usize = 1;
const SO_ERROR: usize = 4;
const IPPROTO_IP: usize = 0;
const IPPROTO_ICMP: usize = 1;
const IPPROTO_UDP: usize = 17;
const IPPROTO_IPV6: usize = 41;
const IPPROTO_FRAGMENT: usize = 44;
const IPPROTO_ICMPV6: usize = 58;
const IP_RECVERR: usize = 11;
const IPV6_RECVERR: usize = 25;
const IP_MTU_DISCOVER: usize = 10;
const IPV6_MTU_DISCOVER: usize = 23;
const IPV6_HDRINCL: usize = 36;
/// `IP_PMTUDISC_DONT` and `IPV6_PMTUDISC_DONT`, which are both 0.
const PMTUDISC_DONT: i32 = 0;
/// The protocol of the raw receiver of `RawIcmpPolicy` and of the raw case of
/// `IcmpBoundary`.
const POLICY_PROTOCOL: usize = 253;

// Message flags and `poll` events.
const MSG_DONTWAIT: usize = 0x40;
const MSG_ERRQUEUE: usize = 0x2000;
const POLLIN: u16 = 0x001;
const POLLERR: u16 = 0x008;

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
const MSG_NAME: usize = 0;
const MSG_NAMELEN: usize = 8;
const MSG_IOV: usize = 16;
const MSG_IOVLEN: usize = 24;
const MSG_CONTROL: usize = 32;
const MSG_CONTROLLEN: usize = 40;
const MSG_FLAGS: usize = 48;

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
const EE_INFO: usize = 8;

/// `CMSG_LEN(sizeof(struct sock_extended_err))`.
const CMSG_LEN_EXTENDED_ERR: usize = CMSHDR_SIZE + SOCK_EXTENDED_ERR_SIZE;

/// The length of an IPv4 header and of an IPv6 header.
const IPV4_HEADER: usize = 20;
const IPV6_HEADER: usize = 40;
/// The ICMP error header that quotes a packet, and the eight bytes of
/// `0xa0` upwards that `QuotedRawError` puts after the quoted header.
const ICMP_ERROR: usize = 8;

/// `std::vector<uint8_t> packet`: the largest is `UdpError` of IPv6 with the
/// IPv6 fragment of `InvalidQuotes` inserted.
const PACKET_CAP: usize = ICMP_ERROR + IPV6_HEADER + 16 + 8;
/// The pseudo header and the outer IPv6 header of `InjectError`.
const PSEUDO_CAP: usize = IPV6_HEADER + PACKET_CAP;

/// `alignas(cmsghdr) std::array<uint8_t, 256> control`.
const CONTROL_CAP: usize = 256;
/// `std::array<uint8_t, 128> payload` of `ReadExtendedError`.
const PAYLOAD_CAP: usize = 128;
/// `std::array<uint8_t, 64> payload` of `RawIcmpPolicy`.
const RAW_PAYLOAD_CAP: usize = 64;
/// `std::array<char, 64> bytes` of `OrdinaryDataAndExtendedErrorRemainIndependent`.
const BYTES_CAP: usize = 64;

/// `constexpr char payload[] = "icmp-policy"`.
const POLICY_PAYLOAD: &[u8] = b"icmp-policy\0";
/// `constexpr char payload[] = "ordinary-data"`.
const ORDINARY_DATA: &[u8] = b"ordinary-data\0";

/// The memory that the C program has on its stack, for one case at a time.
struct Buffers {
    /// `sockaddr_storage destination`, `loopback` or `address`.
    address: UPtr<u8>,
    /// `sockaddr_storage remote` and `local` of `IcmpBoundary`.
    remote: UPtr<u8>,
    local: UPtr<u8>,
    /// `Loopback(family)` of `InjectError`.
    destination: UPtr<u8>,
    /// `std::vector<uint8_t> packet`, the `valid` it is copied from, and the
    /// `pseudo` and `outer` of `InjectError`.
    packet: UPtr<u8>,
    valid: UPtr<u8>,
    pseudo: UPtr<u8>,
    outer: UPtr<u8>,
    /// The payload of `recvmsg`, and the `char bytes[64]` of `recv`.
    payload: UPtr<u8>,
    bytes: UPtr<u8>,
    control: UPtr<u8>,
    iovec: UPtr<u8>,
    msghdr: UPtr<u8>,
    pollfd: UPtr<u8>,
    /// The `int` and the `socklen_t` that the calls take.
    value: UPtr<i32>,
    length: UPtr<u32>,
    /// `sock_extended_err error` and `empty`.
    error: UPtr<u8>,
    /// `errno`.
    errno: UPtr<i32>,
}

impl Buffers {
    fn new(m: &mut User) -> Self {
        Buffers {
            address: m.room::<u8>(SOCKADDR_STORAGE),
            remote: m.room::<u8>(SOCKADDR_STORAGE),
            local: m.room::<u8>(SOCKADDR_STORAGE),
            destination: m.room::<u8>(SOCKADDR_STORAGE),
            packet: m.room::<u8>(PACKET_CAP),
            valid: m.room::<u8>(PACKET_CAP),
            pseudo: m.room::<u8>(PSEUDO_CAP),
            outer: m.room::<u8>(PSEUDO_CAP),
            payload: m.room::<u8>(PAYLOAD_CAP),
            bytes: m.room::<u8>(BYTES_CAP),
            control: m.room::<u8>(CONTROL_CAP),
            iovec: m.room::<u8>(16),
            msghdr: m.room::<u8>(MSGHDR_SIZE),
            pollfd: m.room::<u8>(8),
            value: m.room::<i32>(1),
            length: m.room::<u32>(1),
            error: m.room::<u8>(SOCK_EXTENDED_ERR_SIZE),
            errno: m.room::<i32>(1),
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

/// `Loopback(family)`: a zeroed `sockaddr_storage` with the loopback address
/// of `family` and no port in it.
fn loopback(dst: UPtr<u8>, family: usize) {
    dst.put(&[0u8; SOCKADDR_STORAGE]);
    dst.field::<u16>(SA_FAMILY).store(family as u16);
    if family == AF_INET {
        // `htonl(INADDR_LOOPBACK)`: the bytes of `127.0.0.1`.
        dst.field::<u32>(SIN_ADDR).store(0x0100_007f);
    } else {
        // `in6addr_loopback`: the last byte of `::1`.
        dst.at(SIN6_ADDR + 15).store(1);
    }
}

/// `Checksum(bytes, length)`: the one's complement of the sum of the
/// big-endian words.
fn checksum(bytes: UPtr<u8>, length: usize) -> u16 {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i < length {
        sum += (bytes.at(i).load() as u32) << 8;
        if i + 1 < length {
            sum += bytes.at(i + 1).load() as u32;
        }
        i += 2;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// `Write16(output, value)`: a big-endian word.
fn write16(output: UPtr<u8>, value: u16) {
    output.store((value >> 8) as u8);
    output.at(1).store((value & 0xff) as u8);
}

/// `memcpy(dst, src, size)`.
fn copy(dst: UPtr<u8>, src: UPtr<u8>, size: usize) {
    for i in 0..size {
        dst.at(i).store(src.at(i).load());
    }
}

/// `packet.insert(at, count, 0)`: `count` zero bytes at `at`, in a packet of
/// `size` bytes.
fn insert_zeroes(packet: UPtr<u8>, at: usize, count: usize, size: usize) {
    for i in (at..size).rev() {
        packet.at(i + count).store(packet.at(i).load());
    }
    for i in 0..count {
        packet.at(at + i).store(0);
    }
}

/// `QuotedRawError(family, hard)`: an ICMP error whose quote is an IP packet
/// with the eight bytes `0xa0` upwards after its header, at `packet`; its
/// length.
fn quoted_raw_error(packet: UPtr<u8>, family: usize, hard: bool) -> usize {
    let header_length = if family == AF_INET {
        IPV4_HEADER
    } else {
        IPV6_HEADER
    };
    let size = ICMP_ERROR + header_length + 8;
    for i in 0..size {
        packet.at(i).store(0);
    }
    packet.at(0).store(match (family, hard) {
        (AF_INET, true) => 3,
        (AF_INET, false) => 11,
        (_, true) => 1,
        (_, false) => 3,
    });
    packet.at(1).store(match (family, hard) {
        (AF_INET, true) => 3,
        (_, true) => 4,
        (_, false) => 0,
    });
    let quote = packet.at(ICMP_ERROR);
    if family == AF_INET {
        quote.at(0).store(0x45);
        write16(quote.at(2), (header_length + 8) as u16);
        quote.at(8).store(64);
        quote.at(9).store(253);
        quote.at(12).store(127);
        quote.at(16).store(127);
        quote.at(15).store(1);
        quote.at(19).store(1);
        write16(quote.at(10), checksum(quote, header_length));
    } else {
        quote.at(0).store(0x60);
        write16(quote.at(4), 8);
        quote.at(6).store(253);
        quote.at(7).store(64);
        quote.at(23).store(1);
        quote.at(39).store(1);
    }
    for i in 0..8 {
        quote.at(header_length + i).store((0xa0 + i) as u8);
    }
    if family == AF_INET {
        write16(packet.at(2), checksum(packet, size));
    }
    size
}

/// `FixChecksums(family, packet)`: the two checksums of an IPv4 error, which
/// `Checksum` computes with its own fields zeroed first.
fn fix_checksums(family: usize, packet: UPtr<u8>, size: usize) {
    if family != AF_INET {
        return; // The ICMPv6 raw sender supplies its checksum.
    }
    let quote = packet.at(ICMP_ERROR);
    write16(quote.at(10), 0);
    write16(quote.at(10), checksum(quote, IPV4_HEADER));
    write16(packet.at(2), 0);
    write16(packet.at(2), checksum(packet, size));
}

/// `UdpError()`: `QuotedRawError(family, true)` with the UDP datagram from the
/// local port to the remote port of the fixture in its quote, at `packet`;
/// its length.
fn udp_error(b: &Buffers, packet: UPtr<u8>, family: usize) -> usize {
    let size = quoted_raw_error(packet, family, true);
    let header_length = if family == AF_INET {
        IPV4_HEADER
    } else {
        IPV6_HEADER
    };
    // `packet.resize(packet.size() + 8, 0)`: eight zero bytes of payload.
    for i in 0..8 {
        packet.at(size + i).store(0);
    }
    let quote = packet.at(ICMP_ERROR);
    if family == AF_INET {
        quote.at(9).store(IPPROTO_UDP as u8);
        write16(quote.at(2), (header_length + 16) as u16);
    } else {
        quote.at(6).store(IPPROTO_UDP as u8);
        write16(quote.at(4), 16);
    }
    // `ntohs(..)` of a port, written back big-endian, is the two bytes that
    // are already there.
    copy(quote.at(header_length), b.local.at(SIN_PORT), 2);
    copy(quote.at(header_length + 2), b.remote.at(SIN_PORT), 2);
    write16(quote.at(header_length + 4), 16);
    fix_checksums(family, packet, size + 8);
    size + 8
}

/// `InjectError(family, packet, bad_checksum)`: the ICMP error, from a raw
/// socket of its family to the loopback address; what `sendto` returned, or
/// -1 when the socket or its option failed.
fn inject_error(
    b: &Buffers,
    family: usize,
    packet: UPtr<u8>,
    size: usize,
    bad_checksum: bool,
) -> isize {
    let protocol = if family == AF_INET {
        IPPROTO_ICMP
    } else {
        IPPROTO_ICMPV6
    };
    let injector = syscall(SOCKET, &[family, SOCK_RAW, protocol]);
    if injector < 0 {
        return -1;
    }
    fix_checksums(family, packet, size);
    let mut sent_from = packet;
    let mut sent_size = size;
    if bad_checksum && family == AF_INET {
        packet.at(2).store(packet.at(2).load() ^ 1);
    }
    if bad_checksum && family == AF_INET6 {
        // The kernel computes the checksum of an ICMPv6 message itself, so a
        // wrong one goes out with an IPv6 header of the packet's own.
        b.value.store(1);
        let set = syscall(
            SETSOCKOPT,
            &[injector as usize, IPPROTO_IPV6, IPV6_HDRINCL, b.value.0, 4],
        );
        if set < 0 {
            syscall(CLOSE, &[injector as usize]);
            return -1;
        }
        let pseudo_size = IPV6_HEADER + size;
        for i in 0..pseudo_size {
            b.pseudo.at(i).store(0);
        }
        b.pseudo.at(15).store(1);
        b.pseudo.at(31).store(1);
        write16(b.pseudo.at(34), size as u16);
        b.pseudo.at(39).store(IPPROTO_ICMPV6 as u8);
        copy(b.pseudo.at(IPV6_HEADER), packet, size);
        // Corrupt the actual checksum, not a guessed value which might be
        // correct for an unlucky pair of automatically allocated UDP ports.
        write16(packet.at(2), checksum(b.pseudo, pseudo_size) ^ 1);
        for i in 0..pseudo_size {
            b.outer.at(i).store(0);
        }
        b.outer.at(0).store(0x60);
        write16(b.outer.at(4), size as u16);
        b.outer.at(6).store(IPPROTO_ICMPV6 as u8);
        b.outer.at(7).store(64);
        b.outer.at(23).store(1);
        b.outer.at(39).store(1);
        copy(b.outer.at(IPV6_HEADER), packet, size);
        // HDRINCL preserves the supplied invalid checksum.
        sent_from = b.outer;
        sent_size = pseudo_size;
    }
    loopback(b.destination, family);
    let sent = syscall(
        SENDTO,
        &[
            injector as usize,
            sent_from.0,
            sent_size,
            0,
            b.destination.0,
            address_length(family),
        ],
    );
    // `~Fd` of the injector.
    syscall(CLOSE, &[injector as usize]);
    sent
}

/// `pollfd{fd, events, 0}`.
fn set_pollfd(b: &Buffers, fd: isize, events: u16) {
    b.pollfd.field::<i32>(POLLFD_FD).store(fd as i32);
    b.pollfd.field::<u16>(POLLFD_EVENTS).store(events);
    b.pollfd.field::<u16>(POLLFD_REVENTS).store(0);
}

/// The `revents` that the kernel wrote.
fn revents(b: &Buffers) -> u16 {
    b.pollfd.field::<u16>(POLLFD_REVENTS).load()
}

/// `SocketError(fd)`: `SO_ERROR`, with the `int error = -1` and the
/// `socklen_t size = sizeof(error)` that the test sets first.
fn socket_error(b: &Buffers, fd: usize) -> i32 {
    b.value.store(-1);
    b.length.store(4);
    let got = syscall(
        GETSOCKOPT,
        &[fd, SOL_SOCKET, SO_ERROR, b.value.0, b.length.0],
    );
    assert_eq!(got, 0, "getsockopt(SO_ERROR) failed: errno={}", -got);
    b.value.load()
}

/// The level and the name of `IP_RECVERR`, or of `IPV6_RECVERR`.
fn error_option(family: usize) -> (usize, usize) {
    if family == AF_INET {
        (IPPROTO_IP, IP_RECVERR)
    } else {
        (IPPROTO_IPV6, IPV6_RECVERR)
    }
}

/// `SetErrorReporting(fd, family, enabled)`: what `setsockopt` returned.
fn set_error_reporting(b: &Buffers, fd: usize, family: usize, enabled: bool) -> isize {
    let (level, option) = error_option(family);
    b.value.store(enabled as i32);
    syscall(SETSOCKOPT, &[fd, level, option, b.value.0, 4])
}

/// The `msghdr` of `ReadExtendedError` and of `RawIcmpPolicy`: `payload_len`
/// bytes of zeroed payload and the zeroed control buffer.
fn error_message(b: &Buffers, payload_len: usize) {
    for i in 0..payload_len {
        b.payload.at(i).store(0);
    }
    b.control.put(&[0u8; CONTROL_CAP]);
    b.iovec.field::<usize>(IOV_BASE).store(b.payload.0);
    b.iovec.field::<usize>(IOV_LEN).store(payload_len);
    b.msghdr.field::<usize>(MSG_NAME).store(0);
    b.msghdr.field::<u32>(MSG_NAMELEN).store(0);
    b.msghdr.field::<usize>(MSG_IOV).store(b.iovec.0);
    b.msghdr.field::<usize>(MSG_IOVLEN).store(1);
    b.msghdr.field::<usize>(MSG_CONTROL).store(b.control.0);
    b.msghdr.field::<usize>(MSG_CONTROLLEN).store(CONTROL_CAP);
    b.msghdr.field::<i32>(MSG_FLAGS).store(0);
}

/// `CMSG_FIRSTHDR(&message)`.
fn cmsg_firsthdr(control: UPtr<u8>, control_len: usize) -> Option<UPtr<u8>> {
    if control_len < CMSHDR_SIZE {
        None
    } else {
        Some(control)
    }
}

/// `CMSG_NXTHDR(&message, header)`: the header after `header`, or `None` when
/// it would not lie whole in the control buffer.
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

/// `ReadExtendedError(fd, family, result)`: what `recvmsg` returned, with the
/// `sock_extended_err` of the control message copied to `result`, or -1 with
/// `errno` set.
fn read_extended_error(b: &Buffers, fd: usize, family: usize, result: UPtr<u8>) -> isize {
    error_message(b, PAYLOAD_CAP);
    let size = syscall(RECVMSG, &[fd, b.msghdr.0, MSG_ERRQUEUE | MSG_DONTWAIT]);
    if size < 0 {
        // The call returned -1 and set `errno`.
        b.errno.store(-size as i32);
        return -1;
    }
    let (level, option) = error_option(family);
    let control_len = b.msghdr.field::<usize>(MSG_CONTROLLEN).load();
    let mut header = cmsg_firsthdr(b.control, control_len);
    while let Some(cmsg) = header {
        if cmsg.field::<i32>(CMSG_LEVEL).load() as usize == level
            && cmsg.field::<i32>(CMSG_TYPE).load() as usize == option
            && cmsg.field::<usize>(CMSG_LEN).load() >= CMSG_LEN_EXTENDED_ERR
        {
            copy(result, cmsg.at(CMSG_DATA), SOCK_EXTENDED_ERR_SIZE);
            return size;
        }
        header = cmsg_nxthdr(b.control, control_len, cmsg);
    }
    // `errno = EPROTO; return -1;`
    b.errno.store(EPROTO);
    -1
}

/// `AwaitError(fd, expected_errno, expected_info)`: the error queue reports
/// `expected_errno`, with `expected_info` in its `sock_extended_err`.
fn await_error(b: &Buffers, fd: usize, family: usize, expected_errno: i32, expected_info: u32) {
    set_pollfd(b, fd as isize, POLLERR);
    let polled = syscall(POLL, &[b.pollfd.0, 1, 1000]);
    assert_eq!(polled, 1, "poll(..) failed: errno={}", -polled);
    assert_eq!(socket_error(b, fd), expected_errno);
    // `sock_extended_err error{}`.
    b.error.put(&[0u8; SOCK_EXTENDED_ERR_SIZE]);
    let size = read_extended_error(b, fd, family, b.error);
    assert!(size >= 0, "recvmsg(..) failed: errno={}", -size);
    assert_eq!(b.error.field::<u32>(EE_ERRNO).load(), expected_errno as u32);
    assert_eq!(b.error.field::<u32>(EE_INFO).load(), expected_info);
    assert_eq!(socket_error(b, fd), 0);
}

/// `UdpIcmpPolicy.PmtuPolicyDoesNotSuppressConnectedPortUnreachable`.
fn pmtu_policy_does_not_suppress_connected_port_unreachable(
    b: &Buffers,
    m: &mut User,
    family: usize,
    policy: i32,
) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM | SOCK_NONBLOCK, 0]);
    assert!(
        receiver >= 0,
        "socket(SOCK_DGRAM | SOCK_NONBLOCK) failed: errno={}",
        -receiver
    );
    let destination = b.address;
    loopback(destination, family);
    let length = address_length(family);

    // Reserve a port, then release it: no fixed host port or external network.
    let reservation = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(
        reservation >= 0,
        "socket(SOCK_DGRAM) failed: errno={}",
        -reservation
    );
    let bound = syscall(BIND, &[reservation as usize, destination.0, length]);
    assert_eq!(bound, 0, "bind(..) failed: errno={}", -bound);
    b.length.store(SOCKADDR_STORAGE as u32);
    let named = syscall(
        GETSOCKNAME,
        &[reservation as usize, destination.0, b.length.0],
    );
    assert_eq!(named, 0, "getsockname(..) failed: errno={}", -named);
    let closed = syscall(CLOSE, &[reservation as usize]);
    assert_eq!(closed, 0, "close(reservation) failed: errno={}", -closed);

    let level = if family == AF_INET {
        IPPROTO_IP
    } else {
        IPPROTO_IPV6
    };
    let discover = if family == AF_INET {
        IP_MTU_DISCOVER
    } else {
        IPV6_MTU_DISCOVER
    };
    b.value.store(policy);
    let set = syscall(
        SETSOCKOPT,
        &[receiver as usize, level, discover, b.value.0, 4],
    );
    assert_eq!(set, 0, "setsockopt(IP_MTU_DISCOVER) failed: errno={}", -set);
    let connected = syscall(CONNECT, &[receiver as usize, destination.0, length]);
    assert_eq!(connected, 0, "connect(..) failed: errno={}", -connected);

    let payload = m.bytes(POLICY_PAYLOAD);
    let sent = syscall(
        SENDTO,
        &[receiver as usize, payload.0, POLICY_PAYLOAD.len(), 0, 0, 0],
    );
    assert_eq!(
        sent,
        POLICY_PAYLOAD.len() as isize,
        "sendto(..) failed: errno={}",
        -sent
    );

    set_pollfd(b, receiver, POLLERR);
    let polled = syscall(POLL, &[b.pollfd.0, 1, 1000]);
    assert_eq!(polled, 1, "poll(..) failed: errno={}", -polled);
    assert_ne!(revents(b) & POLLERR, 0);
    assert_eq!(socket_error(b, receiver as usize), ECONNREFUSED);
    assert_eq!(socket_error(b, receiver as usize), 0);
    b.pollfd.field::<u16>(POLLFD_REVENTS).store(0);
    assert_eq!(syscall(POLL, &[b.pollfd.0, 1, 0]), 0);

    // `~Fd`.
    syscall(CLOSE, &[receiver as usize]);
}

/// `RawIcmpPolicy.ExtendedAndPendingErrorsFollowProtocolPolicy`.
fn extended_and_pending_errors_follow_protocol_policy(
    b: &Buffers,
    family: usize,
    connected: bool,
    recverr: bool,
    hard: bool,
) {
    let receiver = syscall(SOCKET, &[family, SOCK_RAW | SOCK_NONBLOCK, POLICY_PROTOCOL]);
    assert!(
        receiver >= 0,
        "socket(SOCK_RAW | SOCK_NONBLOCK) failed: errno={}",
        -receiver
    );
    let address = b.address;
    loopback(address, family);
    let length = address_length(family);
    let bound = syscall(BIND, &[receiver as usize, address.0, length]);
    assert_eq!(bound, 0, "bind(..) failed: errno={}", -bound);
    if connected {
        let connected_to = syscall(CONNECT, &[receiver as usize, address.0, length]);
        assert_eq!(
            connected_to, 0,
            "connect(..) failed: errno={}",
            -connected_to
        );
    }
    let set = set_error_reporting(b, receiver as usize, family, recverr);
    assert_eq!(set, 0, "setsockopt(IP_RECVERR) failed: errno={}", -set);
    // Non-MTU errors must not inherit the socket's PMTU policy.
    let level = if family == AF_INET {
        IPPROTO_IP
    } else {
        IPPROTO_IPV6
    };
    let discover = if family == AF_INET {
        IP_MTU_DISCOVER
    } else {
        IPV6_MTU_DISCOVER
    };
    b.value.store(PMTUDISC_DONT);
    let set = syscall(
        SETSOCKOPT,
        &[receiver as usize, level, discover, b.value.0, 4],
    );
    assert_eq!(set, 0, "setsockopt(IP_MTU_DISCOVER) failed: errno={}", -set);

    let protocol = if family == AF_INET {
        IPPROTO_ICMP
    } else {
        IPPROTO_ICMPV6
    };
    let injector = syscall(SOCKET, &[family, SOCK_RAW, protocol]);
    assert!(
        injector >= 0,
        "socket(SOCK_RAW, protocol) failed: errno={}",
        -injector
    );
    let size = quoted_raw_error(b.packet, family, hard);
    let sent = syscall(
        SENDTO,
        &[injector as usize, b.packet.0, size, 0, address.0, length],
    );
    assert_eq!(sent, size as isize, "sendto(..) failed: errno={}", -sent);

    set_pollfd(b, receiver, POLLERR);
    let reported = recverr || (connected && hard);
    let polled = syscall(POLL, &[b.pollfd.0, 1, if reported { 1000 } else { 50 }]);
    assert_eq!(
        polled,
        if reported { 1 } else { 0 },
        "poll(..) failed: errno={}",
        -polled
    );
    if !reported {
        assert_eq!(socket_error(b, receiver as usize), 0);
        // `~Fd` of the injector, then of the receiver.
        syscall(CLOSE, &[injector as usize]);
        syscall(CLOSE, &[receiver as usize]);
        return;
    }
    assert_ne!(revents(b) & POLLERR, 0);
    assert_eq!(
        socket_error(b, receiver as usize),
        if hard { ECONNREFUSED } else { EHOSTUNREACH }
    );
    assert_eq!(socket_error(b, receiver as usize), 0);
    if !recverr {
        syscall(CLOSE, &[injector as usize]);
        syscall(CLOSE, &[receiver as usize]);
        return;
    }
    error_message(b, RAW_PAYLOAD_CAP);
    let received = syscall(
        RECVMSG,
        &[receiver as usize, b.msghdr.0, MSG_ERRQUEUE | MSG_DONTWAIT],
    );
    assert_eq!(received, 8, "recvmsg(..) failed: errno={}", -received);
    for i in 0..8 {
        assert_eq!(b.payload.at(i).load(), 0xa0 + i as u8);
    }
    let mut found = false;
    let (level, option) = error_option(family);
    let control_len = b.msghdr.field::<usize>(MSG_CONTROLLEN).load();
    let mut header = cmsg_firsthdr(b.control, control_len);
    while let Some(cmsg) = header {
        if cmsg.field::<i32>(CMSG_LEVEL).load() as usize == level
            && cmsg.field::<i32>(CMSG_TYPE).load() as usize == option
        {
            assert!(cmsg.field::<usize>(CMSG_LEN).load() >= CMSG_LEN_EXTENDED_ERR);
            let error = cmsg.at(CMSG_DATA);
            assert_eq!(
                error.field::<u32>(EE_ERRNO).load(),
                (if hard { ECONNREFUSED } else { EHOSTUNREACH }) as u32
            );
            assert_eq!(error.field::<u8>(EE_TYPE).load(), b.packet.at(0).load());
            assert_eq!(error.field::<u8>(EE_CODE).load(), b.packet.at(1).load());
            assert_eq!(error.field::<u32>(EE_INFO).load(), 0);
            found = true;
        }
        header = cmsg_nxthdr(b.control, control_len, cmsg);
    }
    assert!(found);

    syscall(CLOSE, &[injector as usize]);
    syscall(CLOSE, &[receiver as usize]);
}

/// `IcmpBoundary::SetUp()`: `receiver` and `peer`, with `peer` bound to a port
/// of the loopback address and `receiver` connected to it; `(receiver, peer)`.
fn boundary_setup(b: &Buffers, family: usize) -> (usize, usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM | SOCK_NONBLOCK, 0]);
    assert!(
        receiver >= 0,
        "socket(SOCK_DGRAM | SOCK_NONBLOCK) failed: errno={}",
        -receiver
    );
    let peer = syscall(SOCKET, &[family, SOCK_DGRAM | SOCK_NONBLOCK, 0]);
    assert!(
        peer >= 0,
        "socket(SOCK_DGRAM | SOCK_NONBLOCK) failed: errno={}",
        -peer
    );
    loopback(b.remote, family);
    let bound = syscall(BIND, &[peer as usize, b.remote.0, address_length(family)]);
    assert_eq!(bound, 0, "bind(..) failed: errno={}", -bound);
    b.length.store(SOCKADDR_STORAGE as u32);
    let named = syscall(GETSOCKNAME, &[peer as usize, b.remote.0, b.length.0]);
    assert_eq!(named, 0, "getsockname(..) failed: errno={}", -named);
    let connected = syscall(
        CONNECT,
        &[receiver as usize, b.remote.0, address_length(family)],
    );
    assert_eq!(connected, 0, "connect(..) failed: errno={}", -connected);
    b.local.put(&[0u8; SOCKADDR_STORAGE]);
    b.length.store(SOCKADDR_STORAGE as u32);
    let named = syscall(GETSOCKNAME, &[receiver as usize, b.local.0, b.length.0]);
    assert_eq!(named, 0, "getsockname(..) failed: errno={}", -named);
    let set = set_error_reporting(b, receiver as usize, family, true);
    assert_eq!(set, 0, "setsockopt(IP_RECVERR) failed: errno={}", -set);
    (receiver as usize, peer as usize)
}

/// `IcmpBoundary::TearDown()`: `close(receiver)`, then `close(peer)`.
fn boundary_teardown(receiver: usize, peer: usize) {
    syscall(CLOSE, &[receiver]);
    syscall(CLOSE, &[peer]);
}

/// `IcmpBoundary.ParameterProblemPreservesPointerForUdpAndRaw`.
fn parameter_problem_preserves_pointer(b: &Buffers, family: usize, receiver: usize) {
    for raw in [false, true] {
        let raw_socket = if raw {
            syscall(SOCKET, &[family, SOCK_RAW | SOCK_NONBLOCK, POLICY_PROTOCOL])
        } else {
            -1
        };
        let fd = if raw { raw_socket } else { receiver as isize };
        assert!(
            fd >= 0,
            "socket(SOCK_RAW | SOCK_NONBLOCK) failed: errno={}",
            -fd
        );
        if raw {
            let address = b.address;
            loopback(address, family);
            let bound = syscall(BIND, &[fd as usize, address.0, address_length(family)]);
            assert_eq!(bound, 0, "bind(..) failed: errno={}", -bound);
            let set = set_error_reporting(b, fd as usize, family, true);
            assert_eq!(set, 0, "setsockopt(IP_RECVERR) failed: errno={}", -set);
        }
        let size = if raw {
            quoted_raw_error(b.packet, family, true)
        } else {
            udp_error(b, b.packet, family)
        };
        b.packet.at(0).store(if family == AF_INET { 12 } else { 4 });
        b.packet.at(1).store(0);
        let pointer: u32 = if family == AF_INET { 7 } else { 0x010203 };
        if family == AF_INET {
            b.packet.at(4).store(pointer as u8);
        } else {
            b.packet.at(5).store(1);
            b.packet.at(6).store(2);
            b.packet.at(7).store(3);
        }
        let sent = inject_error(b, family, b.packet, size, false);
        assert!(sent > 0, "InjectError(..) failed: errno={}", -sent);
        await_error(b, fd as usize, family, EPROTO, pointer);

        // `~Fd` of `raw_socket`.
        if raw {
            syscall(CLOSE, &[fd as usize]);
        }
    }
}

/// `IcmpBoundary.InvalidQuotesDoNotReportAndValidCounterpartDoes`.
fn invalid_quotes_do_not_report(b: &Buffers, family: usize, receiver: usize) {
    let valid_size = udp_error(b, b.valid, family);
    let header_length = if family == AF_INET {
        IPV4_HEADER
    } else {
        IPV6_HEADER
    };
    // Source, destination, local port, remote port, malformed IHL/noninitial
    // IPv6 fragment, truncated quote, corrupt outer checksum. Every rejection
    // is followed by a valid positive. Linux accepts a synthetic IPv4 fragment
    // quote containing UDP-looking bytes, so it is not a rejection oracle.
    for mutation in 0..7 {
        copy(b.packet, b.valid, valid_size);
        let mut size = valid_size;
        let quote = b.packet.at(ICMP_ERROR);
        match mutation {
            0 => quote.at(if family == AF_INET { 15 } else { 23 }).store(2),
            1 => quote.at(if family == AF_INET { 19 } else { 39 }).store(2),
            2 => {
                let at = quote.at(header_length + 1);
                at.store(at.load() ^ 1);
            }
            3 => {
                let at = quote.at(header_length + 3);
                at.store(at.load() ^ 1);
            }
            4 => {
                if family == AF_INET {
                    quote.at(0).store(0x44);
                } else {
                    insert_zeroes(b.packet, ICMP_ERROR + IPV6_HEADER, 8, size);
                    size += 8;
                    let quote = b.packet.at(ICMP_ERROR);
                    quote.at(6).store(IPPROTO_FRAGMENT as u8);
                    quote.at(IPV6_HEADER).store(IPPROTO_UDP as u8);
                    write16(quote.at(IPV6_HEADER + 2), 8);
                    write16(quote.at(4), 24);
                }
            }
            5 => size = ICMP_ERROR + header_length + 7,
            _ => {}
        }
        let sent = inject_error(b, family, b.packet, size, mutation == 6);
        assert!(sent > 0, "InjectError(..) failed: errno={}", -sent);
        set_pollfd(b, receiver as isize, POLLERR);
        let polled = syscall(POLL, &[b.pollfd.0, 1, 50]);
        assert_eq!(polled, 0, "poll(..) failed: errno={}", -polled);
        assert_eq!(socket_error(b, receiver), 0);
        let sent = inject_error(b, family, b.valid, valid_size, false);
        assert!(sent > 0, "InjectError(..) failed: errno={}", -sent);
        await_error(b, receiver, family, ECONNREFUSED, 0);
    }
}

/// `IcmpBoundary.FamilySpecificUnknownCodesAndReassemblyTimeout`.
fn family_specific_unknown_codes_and_reassembly_timeout(
    b: &Buffers,
    family: usize,
    receiver: usize,
) {
    let size = udp_error(b, b.packet, family);
    b.packet.at(1).store(31);
    let sent = inject_error(b, family, b.packet, size, false);
    assert!(sent > 0, "InjectError(..) failed: errno={}", -sent);
    if family == AF_INET6 {
        await_error(b, receiver, family, EPROTO, 0);
        let raw_socket = syscall(SOCKET, &[family, SOCK_RAW | SOCK_NONBLOCK, POLICY_PROTOCOL]);
        assert!(
            raw_socket >= 0,
            "socket(SOCK_RAW | SOCK_NONBLOCK) failed: errno={}",
            -raw_socket
        );
        let set = set_error_reporting(b, raw_socket as usize, family, true);
        assert_eq!(set, 0, "setsockopt(IP_RECVERR) failed: errno={}", -set);
        // Linux forwards unknown error types (<128), not informational types.
        // They use the default soft EPROTO conversion and preserve raw info.
        for kind in [0u8, 5, 127] {
            for raw in [false, true] {
                let size = if raw {
                    quoted_raw_error(b.packet, family, true)
                } else {
                    udp_error(b, b.packet, family)
                };
                b.packet.at(0).store(kind);
                b.packet.at(1).store(17);
                b.packet.at(4).store(1);
                b.packet.at(5).store(2);
                b.packet.at(6).store(3);
                b.packet.at(7).store(4);
                let sent = inject_error(b, family, b.packet, size, false);
                assert!(sent > 0, "InjectError(..) failed: errno={}", -sent);
                let fd = if raw { raw_socket as usize } else { receiver };
                await_error(b, fd, family, EPROTO, 0x0102_0304);
                let got = read_extended_error(b, fd, family, b.error);
                assert_eq!(got, -1);
                assert_eq!(b.errno.load(), EAGAIN);
            }
        }
        let size = udp_error(b, b.packet, family);
        b.packet.at(0).store(128);
        let sent = inject_error(b, family, b.packet, size, false);
        assert!(sent > 0, "InjectError(..) failed: errno={}", -sent);
        set_pollfd(b, receiver as isize, POLLERR);
        assert_eq!(syscall(POLL, &[b.pollfd.0, 1, 50]), 0);
        let size = udp_error(b, b.packet, family);
        b.packet.at(0).store(5);
        let sent = inject_error(b, family, b.packet, size, false);
        assert!(sent > 0, "InjectError(..) failed: errno={}", -sent);
        await_error(b, receiver, family, EPROTO, 0);
        // `~Fd` of `raw_socket`.
        syscall(CLOSE, &[raw_socket as usize]);
        return;
    }
    set_pollfd(b, receiver as isize, POLLERR);
    assert_eq!(syscall(POLL, &[b.pollfd.0, 1, 50]), 0);
    b.packet.at(0).store(11);
    b.packet.at(1).store(1);
    let sent = inject_error(b, family, b.packet, size, false);
    assert!(sent > 0, "InjectError(..) failed: errno={}", -sent);
    assert_eq!(syscall(POLL, &[b.pollfd.0, 1, 50]), 0);
    let size = udp_error(b, b.packet, family);
    let sent = inject_error(b, family, b.packet, size, false);
    assert!(sent > 0, "InjectError(..) failed: errno={}", -sent);
    await_error(b, receiver, family, ECONNREFUSED, 0);
}

/// `IcmpBoundary.DisablingRecvErrorPurgesQueueButPreservesPendingError`.
fn disabling_recv_error_purges_queue(b: &Buffers, family: usize, receiver: usize) {
    for raw in [false, true] {
        let raw_socket = if raw {
            syscall(SOCKET, &[family, SOCK_RAW | SOCK_NONBLOCK, POLICY_PROTOCOL])
        } else {
            -1
        };
        let fd = if raw { raw_socket } else { receiver as isize };
        assert!(
            fd >= 0,
            "socket(SOCK_RAW | SOCK_NONBLOCK) failed: errno={}",
            -fd
        );
        if raw {
            let address = b.address;
            loopback(address, family);
            let bound = syscall(BIND, &[fd as usize, address.0, address_length(family)]);
            assert_eq!(bound, 0, "bind(..) failed: errno={}", -bound);
            let set = set_error_reporting(b, fd as usize, family, true);
            assert_eq!(set, 0, "setsockopt(IP_RECVERR) failed: errno={}", -set);
        }
        let size = if raw {
            quoted_raw_error(b.packet, family, true)
        } else {
            udp_error(b, b.packet, family)
        };
        let sent = inject_error(b, family, b.packet, size, false);
        assert!(sent > 0, "InjectError(..) failed: errno={}", -sent);
        set_pollfd(b, fd, POLLERR);
        assert_eq!(syscall(POLL, &[b.pollfd.0, 1, 1000]), 1);
        let set = set_error_reporting(b, fd as usize, family, false);
        assert_eq!(set, 0, "setsockopt(IP_RECVERR) failed: errno={}", -set);
        let got = read_extended_error(b, fd as usize, family, b.error);
        assert_eq!(got, -1);
        assert_eq!(b.errno.load(), EAGAIN);
        assert_eq!(socket_error(b, fd as usize), ECONNREFUSED);
        assert_eq!(socket_error(b, fd as usize), 0);
        let set = set_error_reporting(b, fd as usize, family, true);
        assert_eq!(set, 0, "setsockopt(IP_RECVERR) failed: errno={}", -set);
        let got = read_extended_error(b, fd as usize, family, b.error);
        assert_eq!(got, -1);
        assert_eq!(b.errno.load(), EAGAIN);

        // `~Fd` of `raw_socket`.
        if raw {
            syscall(CLOSE, &[fd as usize]);
        }
    }
}

/// `IcmpBoundary.OrdinaryDataAndExtendedErrorRemainIndependent`.
fn ordinary_data_and_extended_error_remain_independent(
    b: &Buffers,
    m: &mut User,
    family: usize,
    receiver: usize,
    peer: usize,
) {
    let payload = m.bytes(ORDINARY_DATA);
    let sent = syscall(
        SENDTO,
        &[
            peer,
            payload.0,
            ORDINARY_DATA.len(),
            0,
            b.local.0,
            address_length(family),
        ],
    );
    assert_eq!(
        sent,
        ORDINARY_DATA.len() as isize,
        "sendto(..) failed: errno={}",
        -sent
    );
    set_pollfd(b, receiver as isize, POLLIN);
    assert_eq!(syscall(POLL, &[b.pollfd.0, 1, 1000]), 1);
    assert_ne!(revents(b) & POLLIN, 0);
    let size = udp_error(b, b.packet, family);
    let sent = inject_error(b, family, b.packet, size, false);
    assert!(sent > 0, "InjectError(..) failed: errno={}", -sent);
    set_pollfd(b, receiver as isize, POLLIN | POLLERR);
    assert_eq!(syscall(POLL, &[b.pollfd.0, 1, 1000]), 1);
    assert_ne!(revents(b) & POLLIN, 0);
    assert_ne!(revents(b) & POLLERR, 0);
    assert_eq!(socket_error(b, receiver), ECONNREFUSED);
    // `std::array<char, 64> bytes{}`.
    b.bytes.put(&[0u8; BYTES_CAP]);
    let got = syscall(
        RECVFROM,
        &[receiver, b.bytes.0, BYTES_CAP, MSG_DONTWAIT, 0, 0],
    );
    assert_eq!(
        got,
        ORDINARY_DATA.len() as isize,
        "recv(..) failed: errno={}",
        -got
    );
    assert!(b.bytes.holds(ORDINARY_DATA));
    let got = read_extended_error(b, receiver, family, b.error);
    assert_eq!(got, 8);
    assert_eq!(b.error.field::<u32>(EE_ERRNO).load(), ECONNREFUSED as u32);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let b = Buffers::new(&mut m);

    // `INSTANTIATE_TEST_SUITE_P(DualStack, UdpIcmpPolicy,
    //                           testing::Combine(testing::Values(AF_INET, AF_INET6),
    //                                            testing::Range(0, 6)))`.
    for family in [AF_INET, AF_INET6] {
        for policy in 0..6 {
            pmtu_policy_does_not_suppress_connected_port_unreachable(&b, &mut m, family, policy);
        }
    }

    // `INSTANTIATE_TEST_SUITE_P(DualStack, RawIcmpPolicy,
    //                           testing::Combine(testing::Values(AF_INET, AF_INET6),
    //                                            testing::Bool(), testing::Bool(),
    //                                            testing::Bool()))`.
    for family in [AF_INET, AF_INET6] {
        for connected in [false, true] {
            for recverr in [false, true] {
                for hard in [false, true] {
                    extended_and_pending_errors_follow_protocol_policy(
                        &b, family, connected, recverr, hard,
                    );
                }
            }
        }
    }

    // `INSTANTIATE_TEST_SUITE_P(DualStack, IcmpBoundary,
    //                           testing::Values(AF_INET, AF_INET6))`, with the
    // tests in the order in which gtest registers them.
    for family in [AF_INET, AF_INET6] {
        let (receiver, peer) = boundary_setup(&b, family);
        parameter_problem_preserves_pointer(&b, family, receiver);
        boundary_teardown(receiver, peer);
    }
    for family in [AF_INET, AF_INET6] {
        let (receiver, peer) = boundary_setup(&b, family);
        invalid_quotes_do_not_report(&b, family, receiver);
        boundary_teardown(receiver, peer);
    }
    for family in [AF_INET, AF_INET6] {
        let (receiver, peer) = boundary_setup(&b, family);
        family_specific_unknown_codes_and_reassembly_timeout(&b, family, receiver);
        boundary_teardown(receiver, peer);
    }
    for family in [AF_INET, AF_INET6] {
        let (receiver, peer) = boundary_setup(&b, family);
        disabling_recv_error_purges_queue(&b, family, receiver);
        boundary_teardown(receiver, peer);
    }
    for family in [AF_INET, AF_INET6] {
        let (receiver, peer) = boundary_setup(&b, family);
        ordinary_data_and_extended_error_remain_independent(&b, &mut m, family, receiver, peer);
        boundary_teardown(receiver, peer);
    }
    exit_group(0)
}
