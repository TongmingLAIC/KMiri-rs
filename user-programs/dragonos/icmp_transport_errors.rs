//! DragonOS, `icmp_transport_errors.cc`: a UDP socket with `IP_RECVERR` (or
//! `IPV6_RECVERR`) reads from its error queue the datagram that it sent to a
//! closed port of the loopback address, with a `sock_extended_err` that reports
//! `ECONNREFUSED` from an ICMP port-unreachable message, for `AF_INET` and
//! `AF_INET6`.
//! From `icmp_transport_errors.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const POLL: usize = 7;
const SOCKET: usize = 41;
const SENDTO: usize = 44;
const RECVMSG: usize = 47;
const BIND: usize = 49;
const GETSOCKNAME: usize = 51;
const SETSOCKOPT: usize = 54;

// Addresses and socket types.
const AF_INET: u16 = 2;
const AF_INET6: u16 = 10;
const SOCK_DGRAM: usize = 2;
const SOCK_NONBLOCK: usize = 0x800;
/// `htonl(INADDR_LOOPBACK)`: the bytes of `127.0.0.1` as a little-endian word.
const INADDR_LOOPBACK: u32 = 0x0100_007f;

// Socket options.
const IPPROTO_IP: usize = 0;
const IPPROTO_IPV6: usize = 41;
const IP_RECVERR: usize = 11;
const IPV6_RECVERR: usize = 25;

// Flags.
const POLLERR: usize = 0x008;
const MSG_DONTWAIT: usize = 0x40;
const MSG_ERRQUEUE: usize = 0x2000;

// What the ICMP error says.
const ECONNREFUSED: u32 = 111;
const SO_EE_ORIGIN_ICMP: u8 = 2;
const SO_EE_ORIGIN_ICMP6: u8 = 3;

/// `sizeof(struct sockaddr_in)`.
const SOCKADDR_IN: usize = 16;
/// `sizeof(struct sockaddr_in6)`.
const SOCKADDR_IN6: usize = 28;
/// `sizeof(sockaddr_storage)`.
const SOCKADDR_STORAGE: usize = 128;
const SIN_FAMILY: usize = 0;
const SIN_PORT: usize = 2;
const SIN_ADDR: usize = 4;
const SIN6_ADDR: usize = 8;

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
/// 16 bytes.
const CMSHDR_SIZE: usize = 16;
const CMSG_LEN: usize = 0;
const CMSG_LEVEL: usize = 8;
const CMSG_TYPE: usize = 12;
const CMSG_DATA: usize = 16;

/// `struct sock_extended_err`: 16 bytes.
const SOCK_EXTENDED_ERR_SIZE: usize = 16;
const EE_ERRNO: usize = 0;
const EE_ORIGIN: usize = 4;
const EE_TYPE: usize = 5;
const EE_CODE: usize = 6;
const EE_INFO: usize = 8;

/// `CMSG_LEN(sizeof(struct sock_extended_err))`: the header and the error.
const CMSG_LEN_EXTENDED_ERR: usize = CMSHDR_SIZE + SOCK_EXTENDED_ERR_SIZE;

/// `std::array<char, 4> payload` of the test.
const PAYLOAD: &[u8] = b"DK93";
/// `std::array<char, 16> bytes`.
const BYTES_CAP: usize = 16;
/// `alignas(cmsghdr) std::array<unsigned char, 256> control`.
const CONTROL_CAP: usize = 256;

/// `Loopback(family, port)`: a zeroed `sockaddr_storage` with the loopback
/// address of `family` and `port` in it.
fn loopback(dst: UPtr<u8>, family: u16, port: u16) {
    dst.put(&[0u8; SOCKADDR_STORAGE]);
    dst.field::<u16>(SIN_FAMILY).store(family);
    dst.field::<u16>(SIN_PORT).store(port);
    if family == AF_INET {
        dst.field::<u32>(SIN_ADDR).store(INADDR_LOOPBACK);
    } else {
        // `in6addr_loopback`: the last byte of `::1`.
        dst.at(SIN6_ADDR + 15).store(1);
    }
}

/// `CMSG_FIRSTHDR(&message)`: the first header of the control buffer, or `None`
/// when the buffer cannot hold one.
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

/// `IcmpTransportErrors.ClosedUdpPortReportsExtendedError`.
fn closed_udp_port_reports_extended_error(m: &mut User, family: u16) {
    let length = if family == AF_INET {
        SOCKADDR_IN
    } else {
        SOCKADDR_IN6
    };

    let sender = syscall(SOCKET, &[family as usize, SOCK_DGRAM | SOCK_NONBLOCK, 0]);
    assert!(
        sender >= 0,
        "socket(SOCK_DGRAM | SOCK_NONBLOCK) failed: errno={}",
        -sender
    );

    let destination = m.room::<u8>(SOCKADDR_STORAGE);
    loopback(destination, family, 0);

    // Reserve a port, then release it: no fixed host port or external network.
    let reservation = syscall(SOCKET, &[family as usize, SOCK_DGRAM, 0]);
    assert!(
        reservation >= 0,
        "socket(SOCK_DGRAM) failed: errno={}",
        -reservation
    );
    let bound = syscall(BIND, &[reservation as usize, destination.0, length]);
    assert_eq!(bound, 0, "bind(..) failed: errno={}", -bound);

    let actual = m.value(SOCKADDR_STORAGE as u32);
    let named = syscall(
        GETSOCKNAME,
        &[reservation as usize, destination.0, actual.0],
    );
    assert_eq!(named, 0, "getsockname(..) failed: errno={}", -named);

    let closed = syscall(CLOSE, &[reservation as usize]);
    assert_eq!(closed, 0, "close(reservation) failed: errno={}", -closed);

    let level = if family == AF_INET {
        IPPROTO_IP
    } else {
        IPPROTO_IPV6
    };
    let optname = if family == AF_INET {
        IP_RECVERR
    } else {
        IPV6_RECVERR
    };
    let enabled = m.value(1i32);
    let set = syscall(SETSOCKOPT, &[sender as usize, level, optname, enabled.0, 4]);
    assert_eq!(set, 0, "setsockopt(..) failed: errno={}", -set);

    let payload = m.bytes(PAYLOAD);
    let sent = syscall(
        SENDTO,
        &[
            sender as usize,
            payload.0,
            PAYLOAD.len(),
            0,
            destination.0,
            length,
        ],
    );
    assert_eq!(
        sent,
        PAYLOAD.len() as isize,
        "sendto(..) failed: errno={}",
        -sent
    );

    let ready = m.room::<u8>(POLLFD_SIZE);
    ready.field::<i32>(POLLFD_FD).store(sender as i32);
    ready.field::<u16>(POLLFD_EVENTS).store(POLLERR as u16);
    ready.field::<u16>(POLLFD_REVENTS).store(0);

    let polled = syscall(POLL, &[ready.0, 1, 1000]);
    assert_eq!(polled, 1, "poll(..) failed: errno={}", -polled);
    assert_ne!(
        ready.field::<u16>(POLLFD_REVENTS).load() & POLLERR as u16,
        0
    );

    let bytes = m.room::<u8>(BYTES_CAP);
    let control = m.room::<u8>(CONTROL_CAP);
    let peer = m.room::<u8>(SOCKADDR_STORAGE);
    let vector = m.room::<u8>(IOVEC_SIZE);
    vector.field::<usize>(IOV_BASE).store(bytes.0);
    vector.field::<usize>(IOV_LEN).store(BYTES_CAP);

    let message = m.room::<u8>(MSGHDR_SIZE);
    message.field::<usize>(MSG_NAME).store(peer.0);
    message
        .field::<u32>(MSG_NAMELEN)
        .store(SOCKADDR_STORAGE as u32);
    message.field::<usize>(MSG_IOV).store(vector.0);
    message.field::<usize>(MSG_IOVLEN).store(1);
    message.field::<usize>(MSG_CONTROL).store(control.0);
    message.field::<usize>(MSG_CONTROLLEN).store(CONTROL_CAP);
    message.field::<i32>(MSG_FLAGS).store(0);

    let received = syscall(
        RECVMSG,
        &[sender as usize, message.0, MSG_ERRQUEUE | MSG_DONTWAIT],
    );
    assert_eq!(
        received,
        PAYLOAD.len() as isize,
        "recvmsg(..) failed: errno={}",
        -received
    );

    assert!(bytes.holds(PAYLOAD));

    let mut found = false;
    let control_len = message.field::<usize>(MSG_CONTROLLEN).load();
    let mut header = cmsg_firsthdr(control, control_len);
    while let Some(cmsg) = header {
        if cmsg.field::<i32>(CMSG_LEVEL).load() as usize == level
            && cmsg.field::<i32>(CMSG_TYPE).load() as usize == optname
        {
            assert!(cmsg.field::<usize>(CMSG_LEN).load() >= CMSG_LEN_EXTENDED_ERR);
            let error = cmsg.at(CMSG_DATA);
            assert_eq!(error.field::<u32>(EE_ERRNO).load(), ECONNREFUSED);
            assert_eq!(
                error.field::<u8>(EE_ORIGIN).load(),
                if family == AF_INET {
                    SO_EE_ORIGIN_ICMP
                } else {
                    SO_EE_ORIGIN_ICMP6
                }
            );
            assert_eq!(
                error.field::<u8>(EE_TYPE).load(),
                if family == AF_INET { 3 } else { 1 }
            );
            assert_eq!(
                error.field::<u8>(EE_CODE).load(),
                if family == AF_INET { 3 } else { 4 }
            );
            assert_eq!(error.field::<u32>(EE_INFO).load(), 0);
            found = true;
        }
        header = cmsg_nxthdr(control, control_len, cmsg);
    }
    assert!(found);

    // `~SocketFd`.
    syscall(CLOSE, &[sender as usize]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    // `INSTANTIATE_TEST_SUITE_P(DualStack, IcmpTransportErrors,
    //                           testing::Values(AF_INET, AF_INET6))`.
    closed_udp_port_reports_extended_error(&mut m, AF_INET);
    closed_udp_port_reports_extended_error(&mut m, AF_INET6);
    exit_group(0)
}
