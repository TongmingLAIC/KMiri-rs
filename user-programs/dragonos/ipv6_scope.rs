//! DragonOS, `ipv6_scope.cc`: an IPv6 socket that binds a link-local address
//! takes its scope from `sin6_scope_id`, or from the device of
//! `SO_BINDTODEVICE` when that is 0, and `getsockname` reports the scope that it
//! used; a link-local address with no scope is `EINVAL` and a scope that names
//! no device is `ENODEV`; a loopback, a wildcard or a wide multicast address
//! ignores a nonzero scope; and the kernel reads a `sockaddr_in6` only up to
//! the length that the caller declares, so that one which ends at a guard page
//! is read as far as it goes, while one that declares a byte beyond it is
//! `EFAULT`.
//! From `ipv6_scope.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const IOCTL: usize = 16;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const BIND: usize = 49;
const GETSOCKNAME: usize = 51;
const SETSOCKOPT: usize = 54;
const GETSOCKOPT: usize = 55;
const UNSHARE: usize = 272;

// Errors.
const EFAULT: isize = 14;
const ENODEV: isize = 19;
const EINVAL: isize = 22;
const EADDRNOTAVAIL: isize = 99;
const EPROTO: isize = 71;

// Address families, socket types and protocols.
const AF_UNIX: usize = 1;
const AF_INET6: usize = 10;
const AF_NETLINK: usize = 16;
const SOCK_STREAM: usize = 1;
const SOCK_DGRAM: usize = 2;
const SOCK_RAW: usize = 3;
const SOCK_CLOEXEC: usize = 0x8_0000;
const NETLINK_ROUTE: usize = 0;
const IPPROTO_ICMPV6: usize = 58;

// The socket options and the `ioctl` of the test.
const SOL_SOCKET: usize = 1;
const SO_BINDTODEVICE: usize = 25;
const SIOCGIFINDEX: usize = 0x8933;

// `unshare(CLONE_NEWNET)`.
const CLONE_NEWNET: usize = 0x4000_0000;

// `mmap`, `mprotect` and `munmap`.
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;

// Netlink: the types of the messages, their flags, and the attributes.
const NLMSG_ERROR: u16 = 2;
const NLM_F_REQUEST: u16 = 0x1;
const NLM_F_ACK: u16 = 0x4;
const NLM_F_CREATE: u16 = 0x400;
const NLM_F_EXCL: u16 = 0x200;
const RTM_SETLINK: u16 = 19;
const RTM_NEWADDR: u16 = 20;
const IFA_ADDRESS: u16 = 1;
const IFA_LOCAL: u16 = 2;
const IFA_F_NODAD: u8 = 0x02;
const IFF_UP: u32 = 1;

// `struct nlmsghdr`: 16 bytes.
const NLMSGHDR_SIZE: usize = 16;
const NLMSG_LEN: usize = 0;
const NLMSG_TYPE: usize = 4;
const NLMSG_FLAGS: usize = 6;
const NLMSG_SEQ: usize = 8;
const NLMSG_PID: usize = 12;
// `struct ifinfomsg`: 16 bytes.
const IFINFOMSG_SIZE: usize = 16;
const IFI_FAMILY: usize = 0;
const IFI_INDEX: usize = 4;
const IFI_FLAGS: usize = 8;
const IFI_CHANGE: usize = 12;
// `struct ifaddrmsg`: 8 bytes.
const IFADDRMSG_SIZE: usize = 8;
const IFA_FAMILY: usize = 0;
const IFA_PREFIXLEN: usize = 1;
const IFA_FLAGS: usize = 2;
const IFA_SCOPE: usize = 3;
const IFA_INDEX: usize = 4;
// `struct rtattr`: `rta_len` and `rta_type`, then the value.
const RTATTR_SIZE: usize = 4;
const RTA_LEN: usize = 0;
const RTA_TYPE: usize = 2;

// `struct sockaddr_nl`: the family, the pid and the groups; 12 bytes.
const SOCKADDR_NL: usize = 12;
// `struct ifreq`: `ifr_name` at 0, `ifr_ifindex` at 16; 40 bytes.
const IFREQ_SIZE: usize = 40;
const IFREQ_IFINDEX: usize = 16;
// `struct sockaddr_in6`: the family, the port, the flow label, the address and
// the scope id; 28 bytes.
const SOCKADDR_IN6: usize = 28;
const SIN6_FAMILY: usize = 0;
const SIN6_ADDR: usize = 8;
const SIN6_SCOPE_ID: usize = 24;
/// `IFNAMSIZ`.
const IFNAMSIZ: usize = 16;

/// The page size, which `sysconf(_SC_PAGESIZE)` gives on both kernels.
const PAGE: usize = 4096;
/// `char storage[128]`, in which a request is built.
const STORAGE: usize = 128;
/// `char buffer[4096]` of `RecvAck`.
const ACK_BUFFER: usize = 4096;

// The addresses of the test, as the C library's `inet_pton` reads them.
const FE80_92: &[u8] = b"fe80::92";
const FE80_DEAD: &[u8] = b"fe80::dead";
const LOOPBACK: &[u8] = b"::1";
const WILDCARD: &[u8] = b"::";
const FF11_92: &[u8] = b"ff11::92";
const FF05_92: &[u8] = b"ff05::92";
/// `0x7ffffffeU`: a scope id that names no device of the namespace.
const NO_DEVICE: u32 = 0x7fff_fffe;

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

/// `inet_pton(AF_INET6, text, dst)`: 1 when `text` is an IPv6 address, which
/// is then at `dst` in network byte order; 0 when it is not one. A `::` stands
/// for one run of zero groups, and comes at most once.
fn inet_pton(dst: UPtr<u8>, text: &[u8]) -> i32 {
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

/// `memcmp(a, b, len) == 0`.
fn same(a: UPtr<u8>, b: UPtr<u8>, len: usize) -> bool {
    (0..len).all(|i| a.at(i).load() == b.at(i).load())
}

/// `memcpy(at, &address, length)`: the first `length` bytes of the address.
fn copy_address(address: UPtr<u8>, at: UPtr<u8>, length: usize) {
    for i in 0..length {
        at.at(i).store(address.at(i).load());
    }
}

/// `Address(text, scope)`: `sockaddr_in6 address{}`, with the family and the
/// scope id set, and the address that `inet_pton` gives `text`.
fn address(m: &mut User, text: &[u8], scope: u32) -> UPtr<u8> {
    let address = m.room::<u8>(SOCKADDR_IN6);
    address.put(&[0; SOCKADDR_IN6]);
    address.field::<u16>(SIN6_FAMILY).store(AF_INET6 as u16);
    address.field::<u32>(SIN6_SCOPE_ID).store(scope);
    assert_eq!(inet_pton(address.at(SIN6_ADDR), text), 1);
    address
}

/// `Open`: `socket(AF_INET6, GetParam(), IPPROTO_ICMPV6)` for a raw socket.
fn open(kind: usize) -> isize {
    let protocol = if kind == SOCK_RAW { IPPROTO_ICMPV6 } else { 0 };
    syscall(SOCKET, &[AF_INET6, kind, protocol])
}

/// `BindName`: `Open`, `bind(text, scope)` and `getsockname`, whose scope id
/// must be `expected`.
fn bind_name(m: &mut User, kind: usize, text: &[u8], scope: u32, expected: u32, size: usize) {
    let fd = open(kind);
    assert!(fd >= 0, "Open() failed: errno={}", -fd);
    let fd = fd as usize;
    let address = address(m, text, scope);
    let rc = syscall(BIND, &[fd, address.0, size]);
    assert_eq!(rc, 0, "bind() failed: errno={}", -rc);
    let actual = m.room::<u8>(SOCKADDR_IN6);
    actual.put(&[0; SOCKADDR_IN6]);
    let length = m.value(SOCKADDR_IN6 as u32);
    let rc = syscall(GETSOCKNAME, &[fd, actual.0, length.0]);
    assert_eq!(rc, 0, "getsockname() failed: errno={}", -rc);
    assert_eq!(length.load(), SOCKADDR_IN6 as u32);
    assert_eq!(actual.field::<u32>(SIN6_SCOPE_ID).load(), expected);
    assert!(same(actual.at(SIN6_ADDR), address.at(SIN6_ADDR), 16));
    syscall(CLOSE, &[fd]);
}

/// The buffers of a route socket: `char storage[128]`, in which a request is
/// built, and `char buffer[4096]`, in which its reply is read.
struct Netlink {
    storage: UPtr<u8>,
    reply: UPtr<u8>,
}

impl Netlink {
    fn new(m: &mut User) -> Self {
        Netlink {
            storage: m.room::<u8>(STORAGE),
            reply: m.room::<u8>(ACK_BUFFER),
        }
    }

    /// `send(fd, header, header->nlmsg_len, 0)`, then `RecvAck(fd, seq)`.
    fn send_and_ack(&self, fd: usize, len: usize, seq: u32) -> isize {
        let sent = syscall(SENDTO, &[fd, self.storage.0, len, 0, 0, 0]);
        if sent != len as isize {
            return if sent < 0 { sent } else { -EPROTO };
        }
        self.recv_ack(fd, seq)
    }

    /// `RecvAck`: `recv`s until the `NLMSG_ERROR` of `seq` arrives, past any
    /// other message; returns its `error`, 0 for an acknowledgement.
    fn recv_ack(&self, fd: usize, seq: u32) -> isize {
        loop {
            let count = syscall(RECVFROM, &[fd, self.reply.0, ACK_BUFFER, 0, 0, 0]);
            if count < 0 {
                return count;
            }
            // `NLMSG_OK` and `NLMSG_NEXT` over the messages of the reply.
            let mut offset = 0;
            let mut left = count as usize;
            while left >= NLMSGHDR_SIZE {
                let message = self.reply.at(offset);
                let len = message.field::<u32>(NLMSG_LEN).load() as usize;
                if len < NLMSGHDR_SIZE || len > left {
                    break;
                }
                if message.field::<u32>(NLMSG_SEQ).load() == seq
                    && message.field::<u16>(NLMSG_TYPE).load() == NLMSG_ERROR
                {
                    return message.field::<i32>(NLMSGHDR_SIZE).load() as isize;
                }
                let step = len.next_multiple_of(4);
                offset += step;
                left = left.saturating_sub(step);
            }
        }
    }

    /// The `nlmsghdr` and the `ifinfomsg` of a `RTM_SETLINK`.
    fn set_link(&self, ifindex: u32, flags: u32, change: u32, seq: u32) {
        let s = self.storage;
        s.put(&[0; STORAGE]);
        let len = NLMSGHDR_SIZE + IFINFOMSG_SIZE;
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        s.field::<u16>(NLMSG_TYPE).store(RTM_SETLINK);
        s.field::<u16>(NLMSG_FLAGS).store(NLM_F_REQUEST | NLM_F_ACK);
        s.field::<u32>(NLMSG_SEQ).store(seq);
        s.field::<u32>(NLMSG_PID).store(0);
        s.at(NLMSGHDR_SIZE + IFI_FAMILY).store(0u8);
        s.field::<i32>(NLMSGHDR_SIZE + IFI_INDEX)
            .store(ifindex as i32);
        s.field::<u32>(NLMSGHDR_SIZE + IFI_FLAGS).store(flags);
        s.field::<u32>(NLMSGHDR_SIZE + IFI_CHANGE).store(change);
    }

    /// `SetLinkUp`: `RTM_SETLINK` with `IFF_UP` in `ifi_change`, and in
    /// `ifi_flags` if `up`.
    fn set_link_up(&self, fd: usize, ifindex: u32, up: bool, seq: u32) -> isize {
        let flags = if up { IFF_UP } else { 0 };
        self.set_link(ifindex, flags, IFF_UP, seq);
        self.send_and_ack(fd, NLMSGHDR_SIZE + IFINFOMSG_SIZE, seq)
    }

    /// `SendIpv6AddrRequest`: `RTM_NEWADDR` with `IFA_LOCAL` and
    /// `IFA_ADDRESS`, whose 16 bytes are the address that `inet_pton` gives
    /// `text`, and with `IFA_F_NODAD` so that the address is ready at once.
    fn send_ipv6_addr_request(
        &self,
        fd: usize,
        kind: u16,
        flags: u16,
        ifindex: u32,
        text: &[u8],
        prefix_len: u8,
        seq: u32,
    ) -> isize {
        let s = self.storage;
        s.put(&[0; STORAGE]);
        let mut len = NLMSGHDR_SIZE + IFADDRMSG_SIZE;
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        s.field::<u16>(NLMSG_TYPE).store(kind);
        s.field::<u16>(NLMSG_FLAGS).store(flags);
        s.field::<u32>(NLMSG_SEQ).store(seq);
        s.field::<u32>(NLMSG_PID).store(0);
        s.at(NLMSGHDR_SIZE + IFA_FAMILY).store(AF_INET6 as u8);
        s.at(NLMSGHDR_SIZE + IFA_PREFIXLEN).store(prefix_len);
        s.at(NLMSGHDR_SIZE + IFA_FLAGS).store(IFA_F_NODAD);
        s.at(NLMSGHDR_SIZE + IFA_SCOPE).store(0u8);
        s.field::<u32>(NLMSGHDR_SIZE + IFA_INDEX).store(ifindex);
        len = add_addr_attr(s, len, IFA_LOCAL, text);
        len = add_addr_attr(s, len, IFA_ADDRESS, text);
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        self.send_and_ack(fd, len, seq)
    }
}

/// `AddAttr` of an address: the attribute at the next multiple of 4, whose 16
/// bytes of value are the address that `inet_pton` gives `text`.
fn add_addr_attr(storage: UPtr<u8>, at: usize, kind: u16, text: &[u8]) -> usize {
    let at = at.next_multiple_of(4);
    let len = RTATTR_SIZE + 16;
    storage.field::<u16>(at + RTA_LEN).store(len as u16);
    storage.field::<u16>(at + RTA_TYPE).store(kind);
    assert_eq!(inet_pton(storage.at(at + RTATTR_SIZE), text), 1);
    at + len.next_multiple_of(4)
}

/// `OpenRouteSocket`: `socket(AF_NETLINK, SOCK_RAW, NETLINK_ROUTE)`, bound to
/// an address with no groups.
fn open_route_socket(m: &mut User) -> isize {
    let fd = syscall(SOCKET, &[AF_NETLINK, SOCK_RAW, NETLINK_ROUTE]);
    if fd < 0 {
        return fd;
    }
    // `sockaddr_nl address{}`.
    let address = m.room::<u8>(SOCKADDR_NL);
    address.put(&[0; SOCKADDR_NL]);
    address.field::<u16>(0).store(AF_NETLINK as u16);
    let bound = syscall(BIND, &[fd as usize, address.0, SOCKADDR_NL]);
    if bound < 0 {
        syscall(CLOSE, &[fd as usize]);
        return bound;
    }
    fd
}

/// `if_nametoindex`, as the C library makes it: an `AF_UNIX` datagram socket
/// and `SIOCGIFINDEX`.
fn if_nametoindex(m: &mut User, name: &[u8]) -> u32 {
    let fd = syscall(SOCKET, &[AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0]);
    if fd < 0 {
        return 0;
    }
    // `struct ifreq ifr{}`.
    let ifr = m.room::<u8>(IFREQ_SIZE);
    ifr.put(&[0; IFREQ_SIZE]);
    ifr.put(name);
    let index = if syscall(IOCTL, &[fd as usize, SIOCGIFINDEX, ifr.0]) == 0 {
        ifr.field::<i32>(IFREQ_IFINDEX).load()
    } else {
        0
    };
    syscall(CLOSE, &[fd as usize]);
    index as u32
}

/// `SetUp`: a new network namespace, with `lo` up and `fe80::92/64` on it.
fn set_up(m: &mut User, nl: &Netlink) -> u32 {
    let rc = syscall(UNSHARE, &[CLONE_NEWNET]);
    assert_eq!(rc, 0, "unshare(CLONE_NEWNET) failed: errno={}", -rc);

    let fd = open_route_socket(m);
    assert!(fd >= 0, "OpenRouteSocket() failed: errno={}", -fd);
    let fd = fd as usize;

    let loopback = if_nametoindex(m, b"lo\0");
    assert_ne!(loopback, 0, "if_nametoindex(\"lo\") failed");

    let rc = nl.set_link_up(fd, loopback, true, 1);
    assert_eq!(rc, 0, "SetLinkUp() failed: errno={}", -rc);

    let rc = nl.send_ipv6_addr_request(
        fd,
        RTM_NEWADDR,
        NLM_F_REQUEST | NLM_F_ACK | NLM_F_CREATE | NLM_F_EXCL,
        loopback,
        FE80_92,
        64,
        2,
    );
    assert_eq!(rc, 0, "SendIpv6AddrRequest() failed: errno={}", -rc);

    syscall(CLOSE, &[fd]);
    loopback
}

/// `mmap(nullptr, page * 2, PROT_READ | PROT_WRITE, MAP_PRIVATE |
/// MAP_ANONYMOUS, -1, 0)`: two pages, of which the second is made a guard
/// page.
fn two_pages() -> usize {
    ok(syscall(
        MMAP,
        &[
            0,
            PAGE * 2,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ))
}

/// `Ipv6Scope.LinkLocalBindReportsScope`.
fn link_local_bind_reports_scope(m: &mut User, kind: usize, loopback: u32) {
    bind_name(m, kind, FE80_92, loopback, loopback, SOCKADDR_IN6);
}

/// `Ipv6Scope.LinkLocalBindRequiresInterface`.
fn link_local_bind_requires_interface(m: &mut User, kind: usize, _loopback: u32) {
    let fd = open(kind);
    assert!(fd >= 0, "Open() failed: errno={}", -fd);
    let fd = fd as usize;
    let address = address(m, FE80_92, 0);
    assert_eq!(syscall(BIND, &[fd, address.0, SOCKADDR_IN6]), -EINVAL);
    syscall(CLOSE, &[fd]);
}

/// `Ipv6Scope.ScopedBindChecksNamespaceDevice`.
fn scoped_bind_checks_namespace_device(m: &mut User, kind: usize, _loopback: u32) {
    let fd = open(kind);
    assert!(fd >= 0, "Open() failed: errno={}", -fd);
    let fd = fd as usize;
    let address = address(m, FE80_92, NO_DEVICE);
    assert_eq!(syscall(BIND, &[fd, address.0, SOCKADDR_IN6]), -ENODEV);
    syscall(CLOSE, &[fd]);
}

/// `Ipv6Scope.BoundDeviceSuppliesMissingScope`.
fn bound_device_supplies_missing_scope(m: &mut User, kind: usize, loopback: u32) {
    let fd = open(kind);
    assert!(fd >= 0, "Open() failed: errno={}", -fd);
    let fd = fd as usize;
    let device = m.str("lo");
    assert_eq!(
        syscall(SETSOCKOPT, &[fd, SOL_SOCKET, SO_BINDTODEVICE, device, 3]),
        0
    );
    let address = address(m, FE80_92, 0);
    let rc = syscall(BIND, &[fd, address.0, SOCKADDR_IN6]);
    assert_eq!(rc, 0, "bind() failed: errno={}", -rc);
    let length = m.value(SOCKADDR_IN6 as u32);
    let rc = syscall(GETSOCKNAME, &[fd, address.0, length.0]);
    assert_eq!(rc, 0, "getsockname() failed: errno={}", -rc);
    assert_eq!(address.field::<u32>(SIN6_SCOPE_ID).load(), loopback);
    syscall(CLOSE, &[fd]);
}

/// `Ipv6Scope.LoopbackIgnoresNonzeroScope`.
fn loopback_ignores_nonzero_scope(m: &mut User, kind: usize, _loopback: u32) {
    bind_name(m, kind, LOOPBACK, NO_DEVICE, 0, SOCKADDR_IN6);
}

/// `Ipv6Scope.WildcardIgnoresNonzeroScope`.
fn wildcard_ignores_nonzero_scope(m: &mut User, kind: usize, _loopback: u32) {
    bind_name(m, kind, WILDCARD, NO_DEVICE, 0, SOCKADDR_IN6);
}

/// `Ipv6Scope.LegacyTwentyFourByteAddressHasNoScope`.
fn legacy_twenty_four_byte_address_has_no_scope(m: &mut User, kind: usize, _loopback: u32) {
    bind_name(m, kind, LOOPBACK, NO_DEVICE, 0, 24);
}

/// `Ipv6Scope.PartialScopeTailIsIgnored`.
fn partial_scope_tail_is_ignored(m: &mut User, kind: usize, loopback: u32) {
    for length in [24usize, 25, 26, 27] {
        let fd = open(kind);
        assert!(fd >= 0, "Open() failed: errno={}", -fd);
        let fd = fd as usize;
        let address = address(m, FE80_92, loopback);
        assert_eq!(syscall(BIND, &[fd, address.0, length]), -EINVAL);
        syscall(CLOSE, &[fd]);
    }
}

/// `Ipv6Scope.FailedBindRetainsNumericScope`.
fn failed_bind_retains_numeric_scope(m: &mut User, kind: usize, loopback: u32) {
    let fd = open(kind);
    assert!(fd >= 0, "Open() failed: errno={}", -fd);
    let fd = fd as usize;
    let address = address(m, FE80_DEAD, loopback);
    assert_eq!(
        syscall(BIND, &[fd, address.0, SOCKADDR_IN6]),
        -EADDRNOTAVAIL
    );
    let name = m.room::<u8>(IFNAMSIZ);
    name.put(&[0; IFNAMSIZ]);
    let length = m.value(IFNAMSIZ as u32);
    let rc = syscall(
        GETSOCKOPT,
        &[fd, SOL_SOCKET, SO_BINDTODEVICE, name.0, length.0],
    );
    assert_eq!(rc, 0, "getsockopt() failed: errno={}", -rc);
    assert!(name.holds(b"lo\0"), "SO_BINDTODEVICE is not \"lo\"");
    syscall(CLOSE, &[fd]);
}

/// `Ipv6Scope.InterfaceLocalFlagsMulticastUsesScope`.
fn interface_local_flags_multicast_uses_scope(m: &mut User, kind: usize, loopback: u32) {
    if kind == SOCK_STREAM {
        let fd = open(kind);
        let fd = fd as usize;
        let address = address(m, FF11_92, loopback);
        assert_eq!(syscall(BIND, &[fd, address.0, SOCKADDR_IN6]), -EINVAL);
        syscall(CLOSE, &[fd]);
    } else {
        bind_name(m, kind, FF11_92, loopback, loopback, SOCKADDR_IN6);
    }
}

/// `Ipv6Scope.WiderMulticastIgnoresScope`.
fn wider_multicast_ignores_scope(m: &mut User, kind: usize, _loopback: u32) {
    if kind == SOCK_STREAM {
        let fd = open(kind);
        let fd = fd as usize;
        let address = address(m, FF05_92, NO_DEVICE);
        assert_eq!(syscall(BIND, &[fd, address.0, SOCKADDR_IN6]), -EINVAL);
        syscall(CLOSE, &[fd]);
    } else {
        bind_name(m, kind, FF05_92, NO_DEVICE, 0, SOCKADDR_IN6);
    }
}

/// `Ipv6Scope.LegacyInputAndShortOutputRespectGuardPages`.
fn legacy_input_and_short_output_respect_guard_pages(m: &mut User, kind: usize, loopback: u32) {
    let bytes = two_pages();
    assert_eq!(syscall(MPROTECT, &[bytes + PAGE, PAGE, PROT_NONE]), 0);
    let device = m.str("lo");
    for length in [24usize, 25, 27, 28] {
        let fd = open(kind);
        assert!(fd >= 0, "Open() failed: errno={}", -fd);
        let fd = fd as usize;
        assert_eq!(
            syscall(SETSOCKOPT, &[fd, SOL_SOCKET, SO_BINDTODEVICE, device, 3]),
            0
        );
        let address = address(m, FE80_92, loopback);
        let at = UPtr::new(bytes + PAGE - length);
        copy_address(address, at, length);
        let rc = syscall(BIND, &[fd, at.0, length]);
        assert_eq!(rc, 0, "bind() failed: errno={}", -rc);
        let actual = m.value(length as u32);
        let rc = syscall(GETSOCKNAME, &[fd, at.0, actual.0]);
        assert_eq!(rc, 0, "getsockname() failed: errno={}", -rc);
        assert_eq!(actual.load(), 28);
        assert!(same(at.at(SIN6_ADDR), address.at(SIN6_ADDR), 16));
        if length > 24 {
            assert!(same(
                at.at(SIN6_SCOPE_ID),
                address.at(SIN6_SCOPE_ID),
                length - 24
            ));
        }
        syscall(CLOSE, &[fd]);
    }
    let fd = open(kind);
    let fd = fd as usize;
    let address = address(m, LOOPBACK, 0);
    let at = UPtr::new(bytes + PAGE - 28);
    copy_address(address, at, 28);
    assert_eq!(syscall(BIND, &[fd, at.0, 29]), -EFAULT);
    assert_eq!(syscall(MUNMAP, &[bytes, PAGE * 2]), 0);
    syscall(CLOSE, &[fd]);
}

/// `Ipv6Scope.ConnectCopiesDeclaredTailBeforeProtocolScopeValidation`.
fn connect_copies_declared_tail(m: &mut User, kind: usize, _loopback: u32) {
    let bytes = two_pages();
    assert_eq!(syscall(MPROTECT, &[bytes + PAGE, PAGE, PROT_NONE]), 0);
    let fd = open(kind);
    assert!(fd >= 0, "Open() failed: errno={}", -fd);
    let fd = fd as usize;
    let address = address(m, LOOPBACK, 0);
    let at = UPtr::new(bytes + PAGE - 28);
    copy_address(address, at, 28);
    assert_eq!(syscall(CONNECT, &[fd, at.0, 29]), -EFAULT);
    assert_eq!(syscall(MUNMAP, &[bytes, PAGE * 2]), 0);
    syscall(CLOSE, &[fd]);
}

/// `testing::Values(SOCK_DGRAM, SOCK_STREAM, SOCK_RAW)`.
const KINDS: [usize; 3] = [SOCK_DGRAM, SOCK_STREAM, SOCK_RAW];

/// The tests of `Ipv6Scope`, in the order in which gtest runs them: the first
/// test with every parameter, then the next.
const TESTS: [fn(&mut User, usize, u32); 13] = [
    link_local_bind_reports_scope,
    link_local_bind_requires_interface,
    scoped_bind_checks_namespace_device,
    bound_device_supplies_missing_scope,
    loopback_ignores_nonzero_scope,
    wildcard_ignores_nonzero_scope,
    legacy_twenty_four_byte_address_has_no_scope,
    partial_scope_tail_is_ignored,
    failed_bind_retains_numeric_scope,
    interface_local_flags_multicast_uses_scope,
    wider_multicast_ignores_scope,
    legacy_input_and_short_output_respect_guard_pages,
    connect_copies_declared_tail,
];

pub fn main() {
    let mut m = User::new(0x8000);
    let nl = Netlink::new(&mut m);
    for test in TESTS {
        for kind in KINDS {
            let loopback = set_up(&mut m, &nl);
            test(&mut m, kind, loopback);
        }
    }
    exit_group(0)
}
