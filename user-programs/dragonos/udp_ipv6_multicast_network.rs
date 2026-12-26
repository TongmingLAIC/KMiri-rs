//! DragonOS, `udp_ipv6_multicast_network.cc`: the IPv6 multicast options on a
//! real network. Two veth pairs, in a new network namespace, carry the groups
//! that a socket joins on one interface; `IPV6_MULTICAST_ALL` fans a datagram
//! out to every matching socket but does not bypass the membership of the
//! device; a concrete multicast bind and `SO_BINDTODEVICE` do not widen a
//! socket's reception; a connected send uses `IPV6_MULTICAST_IF`; the loop
//! clone can be switched off without suppressing the packet on the wire; a
//! `dup` of a member keeps the membership until its last copy closes;
//! `SO_REUSEPORT` fans out to every socket; a failed `IPV6_MULTICAST_IF` does
//! not commit; a group that is bound with port 0 and then disconnected sends
//! from a unicast address; an explicitly joined solicited-node group survives the
//! deletion of its address and the addition of an unrelated one; a join with interface 0 uses the FIB rather than
//! the socket's output interface; and a device that moves to another network
//! namespace does not carry its old membership with it.
//! From `udp_ipv6_multicast_network.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const POLL: usize = 7;
const IOCTL: usize = 16;
const CLOCK_NANOSLEEP: usize = 230;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const BIND: usize = 49;
const GETSOCKNAME: usize = 51;
const SETSOCKOPT: usize = 54;
const GETSOCKOPT: usize = 55;
const DUP: usize = 32;
const OPENAT: usize = 257;
const UNSHARE: usize = 272;
const SETNS: usize = 308;

// Errors.
const ENODEV: isize = 19;
const EINVAL: isize = 22;
const EPROTO: isize = 71;

// Address families, socket types and protocols.
const AF_UNIX: usize = 1;
const AF_INET6: usize = 10;
const AF_NETLINK: usize = 16;
const SOCK_DGRAM: usize = 2;
const SOCK_RAW: usize = 3;
const SOCK_NONBLOCK: usize = 0x800;
const SOCK_CLOEXEC: usize = 0x8_0000;
const NETLINK_ROUTE: usize = 0;
const IPPROTO_IPV6: usize = 41;

// The socket options and the `ioctl` of the test.
const SOL_SOCKET: usize = 1;
const SO_REUSEADDR: usize = 2;
const SO_REUSEPORT: usize = 15;
const SO_RCVTIMEO: usize = 20;
const SO_BINDTODEVICE: usize = 25;
const IPV6_MULTICAST_IF: usize = 17;
const IPV6_MULTICAST_LOOP: usize = 19;
const IPV6_JOIN_GROUP: usize = 20;
const IPV6_LEAVE_GROUP: usize = 21;
const IPV6_MULTICAST_ALL: usize = 29;
const SIOCGIFINDEX: usize = 0x8933;

// `unshare`, `open`, `poll` and the flags of a link.
const CLONE_NEWNET: usize = 0x4000_0000;
const AT_FDCWD: isize = -100;
const O_CLOEXEC: usize = 0x8_0000;
const POLLIN: i16 = 0x1;
const IFF_UP: u32 = 0x1;
const IFF_RUNNING: u32 = 0x40;

// Netlink: the types of the messages, their flags, and the attributes.
const NLMSG_ERROR: u16 = 2;
const NLM_F_REQUEST: u16 = 0x1;
const NLM_F_ACK: u16 = 0x4;
const NLM_F_CREATE: u16 = 0x400;
const NLM_F_EXCL: u16 = 0x200;
const RTM_NEWLINK: u16 = 16;
const RTM_DELLINK: u16 = 17;
const RTM_GETLINK: u16 = 18;
const RTM_SETLINK: u16 = 19;
const RTM_NEWADDR: u16 = 20;
const RTM_DELADDR: u16 = 21;
const IFA_ADDRESS: u16 = 1;
const IFA_LOCAL: u16 = 2;
const IFA_F_NODAD: u16 = 0x02;
const IFLA_IFNAME: u16 = 3;
const IFLA_INFO_KIND: u16 = 1;
const IFLA_INFO_DATA: u16 = 2;
const IFLA_LINKINFO: u16 = 18;
const IFLA_NET_NS_FD: u16 = 28;
const VETH_INFO_PEER: u16 = 1;
const NLA_F_NESTED: u16 = 0x8000;

// `struct nlmsghdr`: 16 bytes.
const NLMSGHDR_SIZE: usize = 16;
const NLMSG_LEN: usize = 0;
const NLMSG_TYPE: usize = 4;
const NLMSG_FLAGS: usize = 6;
const NLMSG_SEQ: usize = 8;
const NLMSG_PID: usize = 12;
// `struct nlmsgerr`: the `error`, then the header that it is about; 20 bytes.
const NLMSGERR_SIZE: usize = 20;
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
const SIN6_PORT: usize = 2;
const SIN6_ADDR: usize = 8;
const SIN6_SCOPE_ID: usize = 24;
// `struct ipv6_mreq`: `ipv6mr_multiaddr` at 0, `ipv6mr_interface` at 16; 20
// bytes.
const IPV6_MREQ_SIZE: usize = 20;
const IPV6MR_INTERFACE: usize = 16;
// `struct stat`: 144 bytes; `st_ino` at 8.
const STAT_SIZE: usize = 144;
const STAT_INO: usize = 8;

/// The buffer in which every request is built. In the C each function has its own:
/// a 32-byte `struct` in `LinkFlags`, a `std::vector` in `Link`.
const LINK_STORAGE: usize = 128;
/// `char reply[4096]` of `LinkFlags`, and `char buffer[4096]` of `RecvAck`.
const ACK_BUFFER: usize = 4096;

// The addresses and the names of the test, as the C library reads them.
const WILDCARD: &[u8] = b"::";
const FF02_9090: &[u8] = b"ff02::9090";
const FF02_9091: &[u8] = b"ff02::9091";
const FF02_1: &[u8] = b"ff02::1";
const FF02_1_FF00_90B: &[u8] = b"ff02::1:ff00:90b";
const FF02_1_FF00_1234: &[u8] = b"ff02::1:ff00:1234";
const FE80_90A: &[u8] = b"fe80::90a";
const FE80_90B: &[u8] = b"fe80::90b";
const FE80_90C: &[u8] = b"fe80::90c";
const FE80_90D: &[u8] = b"fe80::90d";
const FE80_90E: &[u8] = b"fe80::90e";
/// The names of the devices, with the 0 that `SO_BINDTODEVICE` and
/// `if_nametoindex` read.
const MC90A: &[u8] = b"mc90a\0";
const MC90B: &[u8] = b"mc90b\0";
const MC90C: &[u8] = b"mc90c\0";
const MC90D: &[u8] = b"mc90d\0";
/// The path of the network namespace of the process.
const NS_NET: &str = "/proc/self/ns/net";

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

/// `Attribute(bytes, type, data, length)`: the attribute at `at`, padded to a
/// multiple of 4, and the offset after it.
fn put_attr<const N: usize>(bytes: &mut [u8; N], at: usize, kind: u16, data: &[u8]) -> usize {
    let len = RTATTR_SIZE + data.len();
    bytes[at..at + 2].copy_from_slice(&(len as u16).to_le_bytes());
    bytes[at + 2..at + 4].copy_from_slice(&kind.to_le_bytes());
    bytes[at + RTATTR_SIZE..at + RTATTR_SIZE + data.len()].copy_from_slice(data);
    let end = at + len.next_multiple_of(4);
    for byte in &mut bytes[at + len..end] {
        *byte = 0;
    }
    end
}

/// `Attribute(attrs, IFLA_NET_NS_FD, &fd, sizeof(fd))`: 8 bytes.
fn netns_fd_attr(fd: usize) -> [u8; 8] {
    let mut attrs = [0u8; 8];
    put_attr(&mut attrs, 0, IFLA_NET_NS_FD, &(fd as u32).to_le_bytes());
    attrs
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

/// The route socket of a test, and the buffers of its requests and replies.
struct Netlink {
    /// `char storage[128]`, zeroed at each request.
    storage: UPtr<u8>,
    /// `char reply[4096]` of `LinkFlags`, and `char buffer[4096]` of
    /// `RecvAck`.
    reply: UPtr<u8>,
    /// The `timespec` of `usleep(1000)`.
    sleep: UPtr<u64>,
}

impl Netlink {
    fn new(m: &mut User) -> Self {
        Netlink {
            storage: m.room::<u8>(LINK_STORAGE),
            reply: m.room::<u8>(ACK_BUFFER),
            sleep: m.room::<u64>(2),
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

    /// `Link(type, index, attrs, flags)`: a link message, with `attrs` after
    /// its `ifinfomsg`, and the `NLMSG_ERROR` of its acknowledgement.
    fn link(&self, fd: usize, kind: u16, index: u32, flags: u16, attrs: &[u8], seq: u32) -> isize {
        let s = self.storage;
        s.put(&[0; LINK_STORAGE]);
        let len = NLMSGHDR_SIZE + IFINFOMSG_SIZE + attrs.len();
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        s.field::<u16>(NLMSG_TYPE).store(kind);
        s.field::<u16>(NLMSG_FLAGS)
            .store(NLM_F_REQUEST | NLM_F_ACK | flags);
        s.field::<u32>(NLMSG_SEQ).store(seq);
        s.field::<u32>(NLMSG_PID).store(0);
        s.field::<i32>(NLMSGHDR_SIZE + IFI_INDEX)
            .store(index as i32);
        s.at(NLMSGHDR_SIZE + IFINFOMSG_SIZE).put(attrs);
        self.send_and_ack(fd, len, seq)
    }

    /// `SetLinkUp`: `RTM_SETLINK` with `IFF_UP` in `ifi_change`, and in
    /// `ifi_flags` if `up`.
    fn set_link_up(&self, fd: usize, ifindex: u32, up: bool, seq: u32) -> isize {
        let s = self.storage;
        s.put(&[0; LINK_STORAGE]);
        let len = NLMSGHDR_SIZE + IFINFOMSG_SIZE;
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        s.field::<u16>(NLMSG_TYPE).store(RTM_SETLINK);
        s.field::<u16>(NLMSG_FLAGS).store(NLM_F_REQUEST | NLM_F_ACK);
        s.field::<u32>(NLMSG_SEQ).store(seq);
        s.field::<u32>(NLMSG_PID).store(0);
        s.at(NLMSGHDR_SIZE + IFI_FAMILY).store(0u8);
        s.field::<i32>(NLMSGHDR_SIZE + IFI_INDEX)
            .store(ifindex as i32);
        let flags = if up { IFF_UP } else { 0 };
        s.field::<u32>(NLMSGHDR_SIZE + IFI_FLAGS).store(flags);
        s.field::<u32>(NLMSGHDR_SIZE + IFI_CHANGE).store(IFF_UP);
        self.send_and_ack(fd, len, seq)
    }

    /// `Pair(first, second)`: `RTM_NEWLINK` with `NLM_F_CREATE | NLM_F_EXCL`,
    /// a `veth` whose peer is `second`.
    fn pair(&self, fd: usize, first: &[u8], second: &[u8], seq: u32) -> isize {
        // `peer`: the `ifinfomsg`, then `IFLA_IFNAME`.
        let mut peer = [0u8; 28];
        put_attr(&mut peer, IFINFOMSG_SIZE, IFLA_IFNAME, second);
        // `data`: `VETH_INFO_PEER`, nested.
        let mut data = [0u8; 32];
        put_attr(&mut data, 0, VETH_INFO_PEER | NLA_F_NESTED, &peer);
        // `info`: `IFLA_INFO_KIND`, then `IFLA_INFO_DATA`.
        let mut info = [0u8; 48];
        let at = put_attr(&mut info, 0, IFLA_INFO_KIND, b"veth\0");
        put_attr(&mut info, at, IFLA_INFO_DATA | NLA_F_NESTED, &data);
        // `attrs`: `IFLA_IFNAME`, then `IFLA_LINKINFO`.
        let mut attrs = [0u8; 64];
        let at = put_attr(&mut attrs, 0, IFLA_IFNAME, first);
        put_attr(&mut attrs, at, IFLA_LINKINFO | NLA_F_NESTED, &info);
        self.link(fd, RTM_NEWLINK, 0, NLM_F_CREATE | NLM_F_EXCL, &attrs, seq)
    }

    /// `SendIpv6AddrRequest`: an address message with `IFA_LOCAL` and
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
        s.put(&[0; LINK_STORAGE]);
        let len = NLMSGHDR_SIZE + IFADDRMSG_SIZE;
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        s.field::<u16>(NLMSG_TYPE).store(kind);
        s.field::<u16>(NLMSG_FLAGS).store(flags);
        s.field::<u32>(NLMSG_SEQ).store(seq);
        s.field::<u32>(NLMSG_PID).store(0);
        s.at(NLMSGHDR_SIZE + IFA_FAMILY).store(AF_INET6 as u8);
        s.at(NLMSGHDR_SIZE + IFA_PREFIXLEN).store(prefix_len);
        s.field::<u16>(NLMSGHDR_SIZE + IFA_FLAGS).store(IFA_F_NODAD);
        s.at(NLMSGHDR_SIZE + IFA_SCOPE).store(0u8);
        s.field::<u32>(NLMSGHDR_SIZE + IFA_INDEX).store(ifindex);
        let len = add_addr_attr(s, len, IFA_LOCAL, text);
        let len = add_addr_attr(s, len, IFA_ADDRESS, text);
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        self.send_and_ack(fd, len, seq)
    }

    /// `LinkFlags`: `RTM_GETLINK` for `index`, then the `RTM_NEWLINK` of the
    /// reply, whose `ifi_flags` is stored at `flags`.
    fn link_flags(&self, fd: usize, index: u32, seq: u32, flags: &mut u32) -> isize {
        let s = self.storage;
        s.put(&[0; LINK_STORAGE]);
        let len = NLMSGHDR_SIZE + IFINFOMSG_SIZE;
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        s.field::<u16>(NLMSG_TYPE).store(RTM_GETLINK);
        s.field::<u16>(NLMSG_FLAGS).store(NLM_F_REQUEST);
        s.field::<u32>(NLMSG_SEQ).store(seq);
        s.field::<u32>(NLMSG_PID).store(0);
        s.field::<i32>(NLMSGHDR_SIZE + IFI_INDEX)
            .store(index as i32);
        let sent = syscall(SENDTO, &[fd, s.0, len, 0, 0, 0]);
        if sent != len as isize {
            return if sent < 0 { sent } else { -EPROTO };
        }
        loop {
            let count = syscall(RECVFROM, &[fd, self.reply.0, ACK_BUFFER, 0, 0, 0]);
            if count < 0 {
                return count;
            }
            let count = count as usize;
            let mut at = 0;
            while at + NLMSGHDR_SIZE <= count {
                let len = self.reply.field::<u32>(at + NLMSG_LEN).load() as usize;
                if len < NLMSGHDR_SIZE || at + len > count {
                    break;
                }
                if self.reply.field::<u32>(at + NLMSG_SEQ).load() == seq {
                    let kind = self.reply.field::<u16>(at + NLMSG_TYPE).load();
                    if kind == NLMSG_ERROR {
                        if len < NLMSGHDR_SIZE + NLMSGERR_SIZE {
                            return -EPROTO;
                        }
                        return -(self.reply.field::<i32>(at + NLMSGHDR_SIZE).load() as isize);
                    }
                    if kind == RTM_NEWLINK && len >= NLMSGHDR_SIZE + IFINFOMSG_SIZE {
                        *flags = self
                            .reply
                            .field::<u32>(at + NLMSGHDR_SIZE + IFI_FLAGS)
                            .load();
                        return 0;
                    }
                }
                at += len.next_multiple_of(4);
            }
        }
    }

    /// `WaitReady`: `LinkFlags` until the link is up and running, with a
    /// `usleep(1000)` between the attempts.
    fn wait_ready(&self, fd: usize, index: u32, seq: &mut u32) {
        let mut ready = false;
        for _ in 0..1000 {
            let mut flags = 0;
            let rc = self.link_flags(fd, index, next_seq(seq), &mut flags);
            assert_eq!(rc, 0, "LinkFlags() failed: {}", rc);
            if flags & (IFF_UP | IFF_RUNNING) == (IFF_UP | IFF_RUNNING) {
                ready = true;
                break;
            }
            // `usleep(1000)`.
            self.sleep.at(0).store(0u64);
            self.sleep.at(1).store(1_000_000u64);
            syscall(CLOCK_NANOSLEEP, &[0, 0, self.sleep.0, 0]);
        }
        assert!(ready, "interface did not become operational: {}", index);
    }
}

/// `++seq`.
fn next_seq(seq: &mut u32) -> u32 {
    *seq += 1;
    *seq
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

/// The fixture of the test: its route socket, its sequence number, and the
/// indices of the four devices.
struct Fixture {
    route: usize,
    seq: u32,
    a: u32,
    b: u32,
    c: u32,
    d: u32,
}

/// `SetUp`: a new network namespace, with `lo` up, two veth pairs, and a
/// link-local address on each end of each pair.
fn set_up(m: &mut User, nl: &Netlink) -> Fixture {
    let rc = syscall(UNSHARE, &[CLONE_NEWNET]);
    assert_eq!(rc, 0, "unshare(CLONE_NEWNET) failed: errno={}", -rc);
    let route = open_route_socket(m);
    assert!(route >= 0, "OpenRouteSocket() failed: errno={}", -route);
    let route = route as usize;
    // `timeval timeout{2, 0}`.
    let timeout = m.value([2u64, 0u64]);
    let rc = syscall(SETSOCKOPT, &[route, SOL_SOCKET, SO_RCVTIMEO, timeout.0, 16]);
    assert_eq!(rc, 0, "setsockopt(SO_RCVTIMEO) failed: errno={}", -rc);

    let mut f = Fixture {
        route,
        seq: 0,
        a: 0,
        b: 0,
        c: 0,
        d: 0,
    };
    let lo = if_nametoindex(m, b"lo\0");
    let rc = nl.set_link_up(route, lo, true, next_seq(&mut f.seq));
    assert_eq!(rc, 0, "SetLinkUp(lo) failed: {}", rc);
    let rc = nl.pair(route, MC90A, MC90B, next_seq(&mut f.seq));
    assert_eq!(rc, 0, "Pair(mc90a, mc90b) failed: {}", rc);
    let rc = nl.pair(route, MC90C, MC90D, next_seq(&mut f.seq));
    assert_eq!(rc, 0, "Pair(mc90c, mc90d) failed: {}", rc);

    f.a = if_nametoindex(m, MC90A);
    f.b = if_nametoindex(m, MC90B);
    f.c = if_nametoindex(m, MC90C);
    f.d = if_nametoindex(m, MC90D);
    let indices = [f.a, f.b, f.c, f.d];
    let addresses = [FE80_90A, FE80_90B, FE80_90C, FE80_90D];
    for i in 0..4 {
        assert_ne!(indices[i], 0, "if_nametoindex() failed");
        let rc = nl.set_link_up(route, indices[i], true, next_seq(&mut f.seq));
        assert_eq!(rc, 0, "SetLinkUp() failed: {}", rc);
        let rc = nl.send_ipv6_addr_request(
            route,
            RTM_NEWADDR,
            NLM_F_REQUEST | NLM_F_ACK | NLM_F_CREATE | NLM_F_EXCL,
            indices[i],
            addresses[i],
            64,
            next_seq(&mut f.seq),
        );
        assert_eq!(rc, 0, "SendIpv6AddrRequest() failed: {}", rc);
    }
    for &index in &indices {
        nl.wait_ready(route, index, &mut f.seq);
    }
    f
}

/// `Address(group, port)`: `sockaddr_in6 address{}`, with the family and the
/// port set, and the address that `inet_pton` gives `group`.
fn address(m: &mut User, text: &[u8], port: u16) -> UPtr<u8> {
    let address = m.room::<u8>(SOCKADDR_IN6);
    address.put(&[0; SOCKADDR_IN6]);
    address.field::<u16>(SIN6_FAMILY).store(AF_INET6 as u16);
    address.field::<u16>(SIN6_PORT).store(port.to_be());
    assert_eq!(inet_pton(address.at(SIN6_ADDR), text), 1);
    address
}

/// `Receiver(port, local, device, reuse_port)`.
fn receiver(
    m: &mut User,
    port: u16,
    local: &[u8],
    device: Option<&[u8]>,
    reuse_port: bool,
) -> usize {
    let fd = syscall(SOCKET, &[AF_INET6, SOCK_DGRAM | SOCK_NONBLOCK, 0]);
    assert!(
        fd >= 0,
        "socket(AF_INET6, SOCK_DGRAM | SOCK_NONBLOCK) failed: errno={}",
        -fd
    );
    let fd = fd as usize;
    let on = m.value(1i32);
    let rc = syscall(SETSOCKOPT, &[fd, SOL_SOCKET, SO_REUSEADDR, on.0, 4]);
    assert_eq!(rc, 0, "setsockopt(SO_REUSEADDR) failed: errno={}", -rc);
    if reuse_port {
        let rc = syscall(SETSOCKOPT, &[fd, SOL_SOCKET, SO_REUSEPORT, on.0, 4]);
        assert_eq!(rc, 0, "setsockopt(SO_REUSEPORT) failed: errno={}", -rc);
    }
    // A link-scoped concrete IPv6 bind needs an interface on Linux.
    let device = match device {
        Some(device) => Some(device),
        None if local.first() == Some(&b'f') => Some(MC90B),
        None => None,
    };
    if let Some(device) = device {
        let at = m.bytes(device);
        let rc = syscall(
            SETSOCKOPT,
            &[fd, SOL_SOCKET, SO_BINDTODEVICE, at.0, device.len()],
        );
        assert_eq!(rc, 0, "setsockopt(SO_BINDTODEVICE) failed: errno={}", -rc);
    }
    let addr = address(m, local, port);
    let rc = syscall(BIND, &[fd, addr.0, SOCKADDR_IN6]);
    assert_eq!(rc, 0, "bind() failed: errno={}", -rc);
    fd
}

/// `Member(fd, index, join, group)`.
fn member(m: &mut User, fd: usize, index: u32, join: bool, group: &[u8]) -> isize {
    let req = m.room::<u8>(IPV6_MREQ_SIZE);
    req.put(&[0; IPV6_MREQ_SIZE]);
    assert_eq!(inet_pton(req, group), 1);
    req.field::<u32>(IPV6MR_INTERFACE).store(index);
    syscall(
        SETSOCKOPT,
        &[
            fd,
            IPPROTO_IPV6,
            if join {
                IPV6_JOIN_GROUP
            } else {
                IPV6_LEAVE_GROUP
            },
            req.0,
            IPV6_MREQ_SIZE,
        ],
    )
}

/// `All(fd, enabled)`.
fn all(m: &mut User, fd: usize, enabled: bool) {
    let value = m.value(enabled as i32);
    let rc = syscall(
        SETSOCKOPT,
        &[fd, IPPROTO_IPV6, IPV6_MULTICAST_ALL, value.0, 4],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(IPV6_MULTICAST_ALL) failed: errno={}",
        -rc
    );
}

/// `Transmit(index, port, group, loop, connected)`.
fn transmit(m: &mut User, index: u32, port: u16, group: &[u8], loopback: bool, connected: bool) {
    let fd = syscall(SOCKET, &[AF_INET6, SOCK_DGRAM, 0]);
    assert!(
        fd >= 0,
        "socket(AF_INET6, SOCK_DGRAM) failed: errno={}",
        -fd
    );
    let fd = fd as usize;
    let index = m.value(index);
    let rc = syscall(
        SETSOCKOPT,
        &[fd, IPPROTO_IPV6, IPV6_MULTICAST_IF, index.0, 4],
    );
    assert_eq!(rc, 0, "setsockopt(IPV6_MULTICAST_IF) failed: errno={}", -rc);
    let enabled = m.value(loopback as i32);
    let rc = syscall(
        SETSOCKOPT,
        &[fd, IPPROTO_IPV6, IPV6_MULTICAST_LOOP, enabled.0, 4],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(IPV6_MULTICAST_LOOP) failed: errno={}",
        -rc
    );
    let addr = address(m, group, port);
    let byte = m.value(b'M');
    if connected {
        let rc = syscall(CONNECT, &[fd, addr.0, SOCKADDR_IN6]);
        assert_eq!(rc, 0, "connect() failed: errno={}", -rc);
        let rc = syscall(SENDTO, &[fd, byte.0, 1, 0, 0, 0]);
        assert_eq!(rc, 1, "send() failed: errno={}", -rc);
    } else {
        let rc = syscall(SENDTO, &[fd, byte.0, 1, 0, addr.0, SOCKADDR_IN6]);
        assert_eq!(rc, 1, "sendto() failed: errno={}", -rc);
    }
    syscall(CLOSE, &[fd]);
}

/// `Receive(fd, expected)`.
fn receive(m: &mut User, fd: usize, expected: bool) {
    // `pollfd ready{fd, POLLIN, 0}`.
    let ready = m.room::<u8>(8);
    ready.put(&[0; 8]);
    ready.field::<i32>(0).store(fd as i32);
    ready.field::<i16>(4).store(POLLIN);
    let rc = syscall(POLL, &[ready.0, 1, if expected { 2000 } else { 50 }]);
    assert_eq!(
        rc,
        if expected { 1 } else { 0 },
        "poll() failed: errno={}",
        -rc
    );
    if expected {
        let byte = m.value(0u8);
        let rc = syscall(RECVFROM, &[fd, byte.0, 1, 0, 0, 0]);
        assert_eq!(rc, 1, "recv() failed: errno={}", -rc);
        assert_eq!(byte.load(), b'M');
    }
}

/// `Ipv6MulticastNetwork.RealVethReceiveAndLeave`.
fn real_veth_receive_and_leave(m: &mut User, _nl: &Netlink, f: &mut Fixture) {
    let rx = receiver(m, 31001, WILDCARD, Some(MC90B), false);
    assert_eq!(member(m, rx, f.b, true, FF02_9090), 0, "Member() failed");
    transmit(m, f.a, 31001, FF02_9090, false, false);
    receive(m, rx, true);
    assert_eq!(member(m, rx, f.b, false, FF02_9090), 0, "Member() failed");
    transmit(m, f.a, 31001, FF02_9090, false, false);
    receive(m, rx, false);
    syscall(CLOSE, &[rx]);
}

/// `Ipv6MulticastNetwork.FanoutUsesAllAndIndependentReferences`.
fn fanout_uses_all_and_independent_references(m: &mut User, _nl: &Netlink, f: &mut Fixture) {
    let first = receiver(m, 31002, WILDCARD, None, false);
    let second = receiver(m, 31002, WILDCARD, None, false);
    let unrelated = receiver(m, 31002, WILDCARD, None, false);
    assert_eq!(member(m, first, f.b, true, FF02_9090), 0, "Member() failed");
    assert_eq!(
        member(m, second, f.b, true, FF02_9090),
        0,
        "Member() failed"
    );
    all(m, unrelated, false);
    transmit(m, f.a, 31002, FF02_9090, false, false);
    receive(m, first, true);
    receive(m, second, true);
    receive(m, unrelated, false);
    syscall(CLOSE, &[first]);
    transmit(m, f.a, 31002, FF02_9090, false, false);
    receive(m, second, true);
    all(m, unrelated, true);
    transmit(m, f.a, 31002, FF02_9090, false, false);
    receive(m, second, true);
    receive(m, unrelated, true);
    syscall(CLOSE, &[second]);
    transmit(m, f.a, 31002, FF02_9090, false, false);
    receive(m, unrelated, false);
    syscall(CLOSE, &[unrelated]);
}

/// `Ipv6MulticastNetwork.MulticastAllDoesNotBypassDeviceMembership`.
fn multicast_all_does_not_bypass_device_membership(m: &mut User, _nl: &Netlink, f: &mut Fixture) {
    let rx = receiver(m, 31003, WILDCARD, None, false);
    let owner = receiver(m, 31004, WILDCARD, None, false);
    assert_eq!(member(m, owner, f.b, true, FF02_9090), 0, "Member() failed");
    transmit(m, f.c, 31003, FF02_9090, false, false);
    receive(m, rx, false);
    transmit(m, f.a, 31003, FF02_9090, false, false);
    receive(m, rx, true);
    syscall(CLOSE, &[owner]);
    syscall(CLOSE, &[rx]);
}

/// `Ipv6MulticastNetwork.GroupOnlySocketMembershipAcrossTwoIngressInterfaces`.
fn group_only_socket_membership_across_two_ingress_interfaces(
    m: &mut User,
    _nl: &Netlink,
    f: &mut Fixture,
) {
    let rx = receiver(m, 31005, WILDCARD, None, false);
    let owner = receiver(m, 31006, WILDCARD, None, false);
    all(m, rx, false);
    assert_eq!(member(m, rx, f.b, true, FF02_9090), 0, "Member() failed");
    assert_eq!(member(m, owner, f.d, true, FF02_9090), 0, "Member() failed");
    transmit(m, f.c, 31005, FF02_9090, false, false);
    receive(m, rx, true);
    transmit(m, f.a, 31005, FF02_9090, false, false);
    receive(m, rx, true);
    syscall(CLOSE, &[owner]);
    syscall(CLOSE, &[rx]);
}

/// `Ipv6MulticastNetwork.ConcreteBindAndDeviceFilterDoNotWiden`.
fn concrete_bind_and_device_filter_do_not_widen(m: &mut User, _nl: &Netlink, f: &mut Fixture) {
    let exact = receiver(m, 31007, FF02_9090, Some(MC90B), false);
    let wrong = receiver(m, 31007, FF02_9091, Some(MC90B), false);
    let bound = receiver(m, 31007, WILDCARD, Some(MC90D), false);
    assert_eq!(member(m, exact, f.b, true, FF02_9090), 0, "Member() failed");
    assert_eq!(member(m, bound, f.d, true, FF02_9090), 0, "Member() failed");
    transmit(m, f.a, 31007, FF02_9090, false, false);
    receive(m, exact, true);
    receive(m, wrong, false);
    receive(m, bound, false);
    syscall(CLOSE, &[bound]);
    syscall(CLOSE, &[wrong]);
    syscall(CLOSE, &[exact]);
}

/// `Ipv6MulticastNetwork.ConnectedSendUsesMulticastInterface`.
fn connected_send_uses_multicast_interface(m: &mut User, _nl: &Netlink, f: &mut Fixture) {
    let rx = receiver(m, 31008, WILDCARD, Some(MC90D), false);
    assert_eq!(member(m, rx, f.d, true, FF02_9090), 0, "Member() failed");
    transmit(m, f.c, 31008, FF02_9090, false, true);
    receive(m, rx, true);
    syscall(CLOSE, &[rx]);
}

/// `Ipv6MulticastNetwork.LoopCloneCanBeDisabledWithoutSuppressingWire`.
fn loop_clone_can_be_disabled_without_suppressing_wire(
    m: &mut User,
    _nl: &Netlink,
    f: &mut Fixture,
) {
    let local = receiver(m, 31009, WILDCARD, Some(MC90A), false);
    let peer = receiver(m, 31009, WILDCARD, Some(MC90B), false);
    assert_eq!(member(m, local, f.a, true, FF02_9090), 0, "Member() failed");
    assert_eq!(member(m, peer, f.b, true, FF02_9090), 0, "Member() failed");
    transmit(m, f.a, 31009, FF02_9090, false, false);
    receive(m, local, false);
    receive(m, peer, true);
    transmit(m, f.a, 31009, FF02_9090, true, false);
    receive(m, local, true);
    receive(m, peer, true);
    syscall(CLOSE, &[peer]);
    syscall(CLOSE, &[local]);
}

/// `Ipv6MulticastNetwork.ImplicitAllNodesHonorsMulticastAll`.
fn implicit_all_nodes_honors_multicast_all(m: &mut User, _nl: &Netlink, f: &mut Fixture) {
    let yes = receiver(m, 31010, WILDCARD, None, false);
    let no = receiver(m, 31010, WILDCARD, None, false);
    all(m, no, false);
    transmit(m, f.a, 31010, FF02_1, false, false);
    receive(m, yes, true);
    receive(m, no, false);
    syscall(CLOSE, &[no]);
    syscall(CLOSE, &[yes]);
}

/// `Ipv6MulticastNetwork.LastDupCloseReleasesMembership`.
fn last_dup_close_releases_membership(m: &mut User, _nl: &Netlink, f: &mut Fixture) {
    let owner = receiver(m, 31015, WILDCARD, None, false);
    let all_socket = receiver(m, 31015, WILDCARD, None, false);
    assert_eq!(member(m, owner, f.b, true, FF02_9090), 0, "Member() failed");
    let duplicate = syscall(DUP, &[owner]);
    assert!(duplicate >= 0, "dup() failed: errno={}", -duplicate);
    let duplicate = duplicate as usize;
    syscall(CLOSE, &[owner]);
    transmit(m, f.a, 31015, FF02_9090, false, false);
    receive(m, duplicate, true);
    receive(m, all_socket, true);
    syscall(CLOSE, &[duplicate]);
    transmit(m, f.a, 31015, FF02_9090, false, false);
    receive(m, all_socket, false);
    syscall(CLOSE, &[all_socket]);
}

/// `Ipv6MulticastNetwork.ReuseportStillFansOutEveryMatchingSocket`.
fn reuseport_still_fans_out_every_matching_socket(m: &mut User, _nl: &Netlink, f: &mut Fixture) {
    let first = receiver(m, 31020, WILDCARD, None, true);
    let second = receiver(m, 31020, WILDCARD, None, true);
    let third = receiver(m, 31020, WILDCARD, None, true);
    assert_eq!(member(m, first, f.b, true, FF02_9090), 0, "Member() failed");
    transmit(m, f.a, 31020, FF02_9090, false, false);
    receive(m, first, true);
    receive(m, second, true);
    receive(m, third, true);
    syscall(CLOSE, &[third]);
    syscall(CLOSE, &[second]);
    syscall(CLOSE, &[first]);
}

/// `Ipv6MulticastNetwork.ConnectedGroupBindKeepsReceiveAddressAndPeerFilter`.
fn connected_group_bind_keeps_receive_address_and_peer_filter(
    m: &mut User,
    _nl: &Netlink,
    f: &mut Fixture,
) {
    let rx = receiver(m, 31019, FF02_9090, Some(MC90B), false);
    let tx = syscall(SOCKET, &[AF_INET6, SOCK_DGRAM, 0]);
    assert!(
        tx >= 0,
        "socket(AF_INET6, SOCK_DGRAM) failed: errno={}",
        -tx
    );
    let tx = tx as usize;
    let device = m.bytes(MC90A);
    let rc = syscall(SETSOCKOPT, &[tx, SOL_SOCKET, SO_BINDTODEVICE, device.0, 7]);
    assert_eq!(rc, 0, "setsockopt(SO_BINDTODEVICE) failed: errno={}", -rc);
    let a_value = m.value(f.a);
    let rc = syscall(
        SETSOCKOPT,
        &[tx, IPPROTO_IPV6, IPV6_MULTICAST_IF, a_value.0, 4],
    );
    assert_eq!(rc, 0, "setsockopt(IPV6_MULTICAST_IF) failed: errno={}", -rc);
    let loopback = m.value(0i32);
    let rc = syscall(
        SETSOCKOPT,
        &[tx, IPPROTO_IPV6, IPV6_MULTICAST_LOOP, loopback.0, 4],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(IPV6_MULTICAST_LOOP) failed: errno={}",
        -rc
    );
    let source = address(m, FE80_90A, 0);
    let rc = syscall(BIND, &[tx, source.0, SOCKADDR_IN6]);
    assert_eq!(rc, 0, "bind() failed: errno={}", -rc);
    let length = m.value(SOCKADDR_IN6 as u32);
    let rc = syscall(GETSOCKNAME, &[tx, source.0, length.0]);
    assert_eq!(rc, 0, "getsockname() failed: errno={}", -rc);
    source.field::<u32>(SIN6_SCOPE_ID).store(f.b);
    assert_eq!(member(m, rx, f.b, true, FF02_9090), 0, "Member() failed");
    let rc = syscall(CONNECT, &[rx, source.0, SOCKADDR_IN6]);
    assert_eq!(rc, 0, "connect() failed: errno={}", -rc);
    let destination = address(m, FF02_9090, 31019);
    let byte = m.value(b'M');
    let rc = syscall(SENDTO, &[tx, byte.0, 1, 0, destination.0, SOCKADDR_IN6]);
    assert_eq!(rc, 1, "sendto() failed: errno={}", -rc);
    receive(m, rx, true);
    // Same source address but a different UDP peer port must still be rejected.
    transmit(m, f.a, 31019, FF02_9090, false, false);
    receive(m, rx, false);
    syscall(CLOSE, &[tx]);
    syscall(CLOSE, &[rx]);
}

/// `Ipv6MulticastNetwork.OutputInterfaceConflictDoesNotCommit`.
fn output_interface_conflict_does_not_commit(m: &mut User, _nl: &Netlink, f: &mut Fixture) {
    let rx = receiver(m, 31021, WILDCARD, Some(MC90B), false);
    let a_value = m.value(f.a);
    let rc = syscall(
        SETSOCKOPT,
        &[rx, IPPROTO_IPV6, IPV6_MULTICAST_IF, a_value.0, 4],
    );
    assert_eq!(rc, -EINVAL);
    // `unsigned actual = 99; socklen_t length = sizeof(actual);`
    let actual = m.value(99u32);
    let length = m.value(4u32);
    let rc = syscall(
        GETSOCKOPT,
        &[rx, IPPROTO_IPV6, IPV6_MULTICAST_IF, actual.0, length.0],
    );
    assert_eq!(rc, 0, "getsockopt() failed: errno={}", -rc);
    assert_eq!(actual.load(), 0);
    syscall(CLOSE, &[rx]);
}

/// `Ipv6MulticastNetwork.GroupPortZeroDisconnectSendtoUsesUnicastSource`.
fn group_port_zero_disconnect_sendto_uses_unicast_source(
    m: &mut User,
    _nl: &Netlink,
    f: &mut Fixture,
) {
    let rx = receiver(m, 31022, WILDCARD, Some(MC90B), false);
    let tx = receiver(m, 0, FF02_9090, Some(MC90A), false);
    assert_eq!(member(m, rx, f.b, true, FF02_9090), 0, "Member() failed");
    let a_value = m.value(f.a);
    let rc = syscall(
        SETSOCKOPT,
        &[tx, IPPROTO_IPV6, IPV6_MULTICAST_IF, a_value.0, 4],
    );
    assert_eq!(rc, 0, "setsockopt(IPV6_MULTICAST_IF) failed: errno={}", -rc);
    let loopback = m.value(0i32);
    let rc = syscall(
        SETSOCKOPT,
        &[tx, IPPROTO_IPV6, IPV6_MULTICAST_LOOP, loopback.0, 4],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(IPV6_MULTICAST_LOOP) failed: errno={}",
        -rc
    );
    let destination = address(m, FF02_9090, 31022);
    let rc = syscall(CONNECT, &[tx, destination.0, SOCKADDR_IN6]);
    assert_eq!(rc, 0, "connect() failed: errno={}", -rc);
    // `sockaddr disconnect{}; disconnect.sa_family = AF_UNSPEC;`
    let disconnect = m.room::<u8>(16);
    disconnect.put(&[0; 16]);
    let rc = syscall(CONNECT, &[tx, disconnect.0, 16]);
    assert_eq!(rc, 0, "connect() failed: errno={}", -rc);
    // `sockaddr_in6 local{}; socklen_t length = sizeof(local);`
    let local = m.room::<u8>(SOCKADDR_IN6);
    local.put(&[0; SOCKADDR_IN6]);
    let length = m.value(SOCKADDR_IN6 as u32);
    let rc = syscall(GETSOCKNAME, &[tx, local.0, length.0]);
    assert_eq!(rc, 0, "getsockname() failed: errno={}", -rc);
    assert_eq!(local.field::<u16>(SIN6_PORT).load(), 0);
    let group = address(m, FF02_9090, 0);
    assert!(same(local.at(SIN6_ADDR), group.at(SIN6_ADDR), 16));
    let byte = m.value(b'M');
    let rc = syscall(SENDTO, &[tx, byte.0, 1, 0, destination.0, SOCKADDR_IN6]);
    assert_eq!(rc, 1, "sendto() failed: errno={}", -rc);
    // `pollfd ready{rx.Get(), POLLIN, 0};`
    let ready = m.room::<u8>(8);
    ready.put(&[0; 8]);
    ready.field::<i32>(0).store(rx as i32);
    ready.field::<i16>(4).store(POLLIN);
    let rc = syscall(POLL, &[ready.0, 1, 2000]);
    assert_eq!(rc, 1, "poll() failed: errno={}", -rc);
    // `sockaddr_in6 source{}; length = sizeof(source); char byte = 0;`
    let source = m.room::<u8>(SOCKADDR_IN6);
    source.put(&[0; SOCKADDR_IN6]);
    length.store(SOCKADDR_IN6 as u32);
    let received = m.value(0u8);
    let rc = syscall(RECVFROM, &[rx, received.0, 1, 0, source.0, length.0]);
    assert_eq!(rc, 1, "recvfrom() failed: errno={}", -rc);
    assert_eq!(received.load(), b'M');
    let unicast = address(m, FE80_90A, 0);
    assert!(same(source.at(SIN6_ADDR), unicast.at(SIN6_ADDR), 16));
    let rc = syscall(GETSOCKNAME, &[tx, local.0, length.0]);
    assert_eq!(rc, 0, "getsockname() failed: errno={}", -rc);
    assert_ne!(local.field::<u16>(SIN6_PORT).load(), 0);
    assert_eq!(
        local.field::<u16>(SIN6_PORT).load(),
        source.field::<u16>(SIN6_PORT).load()
    );
    assert!(same(local.at(SIN6_ADDR), group.at(SIN6_ADDR), 16));
    // A second send follows the now-bound path, with the same receive bind.
    let rc = syscall(SENDTO, &[tx, byte.0, 1, 0, destination.0, SOCKADDR_IN6]);
    assert_eq!(rc, 1, "sendto() failed: errno={}", -rc);
    receive(m, rx, true);
    syscall(CLOSE, &[tx]);
    syscall(CLOSE, &[rx]);
}

/// `Ipv6MulticastNetwork.ExplicitSolicitedGroupSurvivesAddressDeletion`.
fn explicit_solicited_group_survives_address_deletion(m: &mut User, nl: &Netlink, f: &mut Fixture) {
    let group = FF02_1_FF00_90B;
    let rx = receiver(m, 31016, WILDCARD, None, false);
    assert_eq!(member(m, rx, f.b, true, group), 0, "Member() failed");
    transmit(m, f.a, 31016, group, false, false);
    receive(m, rx, true);
    let rc = nl.send_ipv6_addr_request(
        f.route,
        RTM_DELADDR,
        NLM_F_REQUEST | NLM_F_ACK,
        f.b,
        FE80_90B,
        64,
        next_seq(&mut f.seq),
    );
    assert_eq!(rc, 0, "SendIpv6AddrRequest() failed: {}", rc);
    transmit(m, f.a, 31016, group, false, false);
    receive(m, rx, true);
    assert_eq!(member(m, rx, f.b, false, group), 0, "Member() failed");
    transmit(m, f.a, 31016, group, false, false);
    receive(m, rx, false);
    syscall(CLOSE, &[rx]);
}

/// `Ipv6MulticastNetwork.ExplicitUnrelatedSolicitedGroupSurvivesAddressAddition`.
fn explicit_unrelated_solicited_group_survives_address_addition(
    m: &mut User,
    nl: &Netlink,
    f: &mut Fixture,
) {
    let group = FF02_1_FF00_1234;
    let rx = receiver(m, 31017, WILDCARD, None, false);
    assert_eq!(member(m, rx, f.b, true, group), 0, "Member() failed");
    transmit(m, f.a, 31017, group, false, false);
    receive(m, rx, true);
    let rc = nl.send_ipv6_addr_request(
        f.route,
        RTM_NEWADDR,
        NLM_F_REQUEST | NLM_F_ACK | NLM_F_CREATE | NLM_F_EXCL,
        f.b,
        FE80_90E,
        64,
        next_seq(&mut f.seq),
    );
    assert_eq!(rc, 0, "SendIpv6AddrRequest() failed: {}", rc);
    transmit(m, f.a, 31017, group, false, false);
    receive(m, rx, true);
    syscall(CLOSE, &[rx]);
}

/// `Ipv6MulticastNetwork.AddressKeepsSolicitedGroupAfterExplicitLeave`.
fn address_keeps_solicited_group_after_explicit_leave(
    m: &mut User,
    _nl: &Netlink,
    f: &mut Fixture,
) {
    let group = FF02_1_FF00_90B;
    let rx = receiver(m, 31018, WILDCARD, None, false);
    assert_eq!(member(m, rx, f.b, true, group), 0, "Member() failed");
    assert_eq!(member(m, rx, f.b, false, group), 0, "Member() failed");
    transmit(m, f.a, 31018, group, false, false);
    receive(m, rx, true);
    syscall(CLOSE, &[rx]);
}

/// `Ipv6MulticastNetwork.ZeroJoinUsesFibNotSocketOutputPreference`.
fn zero_join_uses_fib_not_socket_output_preference(m: &mut User, _nl: &Netlink, _f: &mut Fixture) {
    let rx = receiver(m, 31011, WILDCARD, None, false);
    // `const unsigned impossible = 0x7fffffff;`
    let impossible = m.value(0x7fff_ffffu32);
    let rc = syscall(
        SETSOCKOPT,
        &[rx, IPPROTO_IPV6, IPV6_MULTICAST_IF, impossible.0, 4],
    );
    assert!(rc < 0, "setsockopt(IPV6_MULTICAST_IF) did not fail");
    assert_eq!(member(m, rx, 0, true, FF02_9090), 0, "Member() failed");
    assert_eq!(member(m, rx, 0, false, FF02_9090), 0, "Member() failed");
    syscall(CLOSE, &[rx]);
}

/// `Ipv6MulticastNetwork.LeaveAfterDeviceDeletionSucceeds`.
fn leave_after_device_deletion_succeeds(m: &mut User, nl: &Netlink, f: &mut Fixture) {
    let rx = receiver(m, 31012, WILDCARD, None, false);
    assert_eq!(member(m, rx, f.b, true, FF02_9090), 0, "Member() failed");
    let rc = nl.link(f.route, RTM_DELLINK, f.a, 0, &[], next_seq(&mut f.seq));
    assert_eq!(rc, 0, "Link(RTM_DELLINK) failed: {}", rc);
    assert_eq!(member(m, rx, f.b, false, FF02_9090), 0, "Member() failed");
    assert_eq!(member(m, rx, f.b, true, FF02_9090), -ENODEV);
    syscall(CLOSE, &[rx]);
}

/// `open("/proc/self/ns/net", O_RDONLY | O_CLOEXEC)`.
fn open_ns_net(m: &mut User) -> isize {
    syscall(OPENAT, &[AT_FDCWD as usize, m.str(NS_NET), O_CLOEXEC, 0])
}

/// `Ipv6MulticastNetwork.MovedDeviceDoesNotCarryOldNamespaceMembership`.
fn moved_device_does_not_carry_old_namespace_membership(
    m: &mut User,
    nl: &Netlink,
    f: &mut Fixture,
) {
    let original = open_ns_net(m);
    assert!(
        original >= 0,
        "open(\"/proc/self/ns/net\") failed: errno={}",
        -original
    );
    let original = original as usize;
    let old_rx = receiver(m, 31013, WILDCARD, None, false);
    let tx = syscall(SOCKET, &[AF_INET6, SOCK_DGRAM, 0]);
    assert!(
        tx >= 0,
        "socket(AF_INET6, SOCK_DGRAM) failed: errno={}",
        -tx
    );
    let tx = tx as usize;
    assert_eq!(
        member(m, old_rx, f.b, true, FF02_9090),
        0,
        "Member() failed"
    );
    let a_value = m.value(f.a);
    let rc = syscall(
        SETSOCKOPT,
        &[tx, IPPROTO_IPV6, IPV6_MULTICAST_IF, a_value.0, 4],
    );
    assert_eq!(rc, 0, "setsockopt(IPV6_MULTICAST_IF) failed: errno={}", -rc);
    let loopback = m.value(0i32);
    let rc = syscall(
        SETSOCKOPT,
        &[tx, IPPROTO_IPV6, IPV6_MULTICAST_LOOP, loopback.0, 4],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(IPV6_MULTICAST_LOOP) failed: errno={}",
        -rc
    );
    let rc = syscall(UNSHARE, &[CLONE_NEWNET]);
    assert_eq!(rc, 0, "unshare(CLONE_NEWNET) failed: errno={}", -rc);
    let other = open_ns_net(m);
    assert!(
        other >= 0,
        "open(\"/proc/self/ns/net\") failed: errno={}",
        -other
    );
    let other = other as usize;
    let original_stat = m.room::<u8>(STAT_SIZE);
    let other_stat = m.room::<u8>(STAT_SIZE);
    let rc = syscall(FSTAT, &[original, original_stat.0]);
    assert_eq!(rc, 0, "fstat() failed: errno={}", -rc);
    let rc = syscall(FSTAT, &[other, other_stat.0]);
    assert_eq!(rc, 0, "fstat() failed: errno={}", -rc);
    assert_ne!(
        original_stat.field::<u64>(STAT_INO).load(),
        other_stat.field::<u64>(STAT_INO).load(),
        "unshare must produce a distinct namespace fd"
    );
    let rc = syscall(SETNS, &[original, CLONE_NEWNET]);
    assert_eq!(rc, 0, "setns(original) failed: errno={}", -rc);
    let attrs = netns_fd_attr(other);
    let rc = nl.link(f.route, RTM_NEWLINK, f.b, 0, &attrs, next_seq(&mut f.seq));
    assert_eq!(rc, 0, "Link(RTM_NEWLINK) failed: {}", rc);
    assert_eq!(
        if_nametoindex(m, MC90B),
        0,
        "source namespace must lose the moved device"
    );
    let dst = address(m, FF02_9090, 31013);
    let byte = m.value(b'M');
    let rc = syscall(SENDTO, &[tx, byte.0, 1, 0, dst.0, SOCKADDR_IN6]);
    assert_eq!(rc, 1, "sendto() failed: errno={}", -rc);
    receive(m, old_rx, false);
    let rc = syscall(SETNS, &[other, CLONE_NEWNET]);
    assert_eq!(rc, 0, "setns(other) failed: errno={}", -rc);
    // Linux may renumber a moved device; never use a foreign namespace index.
    let moved = if_nametoindex(m, MC90B);
    assert_ne!(moved, 0, "if_nametoindex() failed");
    // `route.Reset(OpenRouteSocket())`.
    let new_route = open_route_socket(m);
    assert!(
        new_route >= 0,
        "OpenRouteSocket() failed: errno={}",
        -new_route
    );
    let old_route = f.route;
    f.route = new_route as usize;
    syscall(CLOSE, &[old_route]);
    let rc = nl.set_link_up(f.route, moved, true, next_seq(&mut f.seq));
    assert_eq!(rc, 0, "SetLinkUp() failed: {}", rc);
    let rc = nl.send_ipv6_addr_request(
        f.route,
        RTM_NEWADDR,
        NLM_F_REQUEST | NLM_F_ACK | NLM_F_CREATE | NLM_F_EXCL,
        moved,
        FE80_90B,
        64,
        next_seq(&mut f.seq),
    );
    assert_eq!(rc, 0, "SendIpv6AddrRequest() failed: {}", rc);
    nl.wait_ready(f.route, moved, &mut f.seq);
    let rc = syscall(SETNS, &[original, CLONE_NEWNET]);
    assert_eq!(rc, 0, "setns(original) failed: errno={}", -rc);
    let new_route = open_route_socket(m);
    assert!(
        new_route >= 0,
        "OpenRouteSocket() failed: errno={}",
        -new_route
    );
    let old_route = f.route;
    f.route = new_route as usize;
    syscall(CLOSE, &[old_route]);
    nl.wait_ready(f.route, f.a, &mut f.seq);
    let rc = syscall(SETNS, &[other, CLONE_NEWNET]);
    assert_eq!(rc, 0, "setns(other) failed: errno={}", -rc);
    let new_route = open_route_socket(m);
    assert!(
        new_route >= 0,
        "OpenRouteSocket() failed: errno={}",
        -new_route
    );
    let old_route = f.route;
    f.route = new_route as usize;
    syscall(CLOSE, &[old_route]);
    let new_rx = receiver(m, 31013, WILDCARD, None, false);
    assert_eq!(
        member(m, new_rx, moved, true, FF02_9090),
        0,
        "Member() failed"
    );
    let rc = syscall(SENDTO, &[tx, byte.0, 1, 0, dst.0, SOCKADDR_IN6]);
    assert_eq!(rc, 1, "sendto() failed: errno={}", -rc);
    receive(m, new_rx, true);
    receive(m, old_rx, false);
    // Closing the old namespace socket must not drop the new device reference.
    syscall(CLOSE, &[old_rx]);
    let rc = syscall(SENDTO, &[tx, byte.0, 1, 0, dst.0, SOCKADDR_IN6]);
    assert_eq!(rc, 1, "sendto() failed: errno={}", -rc);
    receive(m, new_rx, true);
    syscall(CLOSE, &[new_rx]);
    syscall(CLOSE, &[other]);
    syscall(CLOSE, &[tx]);
    syscall(CLOSE, &[original]);
}

/// `Ipv6MulticastNetwork.MoveAwayAndBackOldCloseDoesNotReleaseNewEpoch`.
fn move_away_and_back_old_close_does_not_release_new_epoch(
    m: &mut User,
    nl: &Netlink,
    f: &mut Fixture,
) {
    let original = open_ns_net(m);
    assert!(
        original >= 0,
        "open(\"/proc/self/ns/net\") failed: errno={}",
        -original
    );
    let original = original as usize;
    let old_rx = receiver(m, 31014, WILDCARD, None, false);
    assert_eq!(
        member(m, old_rx, f.b, true, FF02_9090),
        0,
        "Member() failed"
    );
    let rc = syscall(UNSHARE, &[CLONE_NEWNET]);
    assert_eq!(rc, 0, "unshare(CLONE_NEWNET) failed: errno={}", -rc);
    let other = open_ns_net(m);
    assert!(
        other >= 0,
        "open(\"/proc/self/ns/net\") failed: errno={}",
        -other
    );
    let other = other as usize;
    let original_stat = m.room::<u8>(STAT_SIZE);
    let other_stat = m.room::<u8>(STAT_SIZE);
    let rc = syscall(FSTAT, &[original, original_stat.0]);
    assert_eq!(rc, 0, "fstat() failed: errno={}", -rc);
    let rc = syscall(FSTAT, &[other, other_stat.0]);
    assert_eq!(rc, 0, "fstat() failed: errno={}", -rc);
    assert_ne!(
        original_stat.field::<u64>(STAT_INO).load(),
        other_stat.field::<u64>(STAT_INO).load(),
        "unshare must produce a distinct namespace fd"
    );
    let rc = syscall(SETNS, &[original, CLONE_NEWNET]);
    assert_eq!(rc, 0, "setns(original) failed: errno={}", -rc);
    let attrs = netns_fd_attr(other);
    let rc = nl.link(f.route, RTM_NEWLINK, f.b, 0, &attrs, next_seq(&mut f.seq));
    assert_eq!(rc, 0, "Link(RTM_NEWLINK) failed: {}", rc);
    assert_eq!(
        if_nametoindex(m, MC90B),
        0,
        "source namespace must lose the moved device"
    );
    let rc = syscall(SETNS, &[other, CLONE_NEWNET]);
    assert_eq!(rc, 0, "setns(other) failed: errno={}", -rc);
    let new_route = open_route_socket(m);
    assert!(
        new_route >= 0,
        "OpenRouteSocket() failed: errno={}",
        -new_route
    );
    let old_route = f.route;
    f.route = new_route as usize;
    syscall(CLOSE, &[old_route]);
    let moved = if_nametoindex(m, MC90B);
    assert_ne!(moved, 0, "if_nametoindex() failed");
    let attrs = netns_fd_attr(original);
    let rc = nl.link(f.route, RTM_NEWLINK, moved, 0, &attrs, next_seq(&mut f.seq));
    assert_eq!(rc, 0, "Link(RTM_NEWLINK) failed: {}", rc);
    assert_eq!(
        if_nametoindex(m, MC90B),
        0,
        "temporary namespace must lose the returned device"
    );
    let rc = syscall(SETNS, &[original, CLONE_NEWNET]);
    assert_eq!(rc, 0, "setns(original) failed: errno={}", -rc);
    let new_route = open_route_socket(m);
    assert!(
        new_route >= 0,
        "OpenRouteSocket() failed: errno={}",
        -new_route
    );
    let old_route = f.route;
    f.route = new_route as usize;
    syscall(CLOSE, &[old_route]);
    f.b = if_nametoindex(m, MC90B);
    assert_ne!(f.b, 0, "if_nametoindex() failed");
    let rc = nl.set_link_up(f.route, f.b, true, next_seq(&mut f.seq));
    assert_eq!(rc, 0, "SetLinkUp() failed: {}", rc);
    // Addresses are removed by a namespace move on Linux as well as DragonOS.
    let rc = nl.send_ipv6_addr_request(
        f.route,
        RTM_NEWADDR,
        NLM_F_REQUEST | NLM_F_ACK | NLM_F_CREATE | NLM_F_EXCL,
        f.b,
        FE80_90B,
        64,
        next_seq(&mut f.seq),
    );
    assert_eq!(rc, 0, "SendIpv6AddrRequest() failed: {}", rc);
    nl.wait_ready(f.route, f.a, &mut f.seq);
    nl.wait_ready(f.route, f.b, &mut f.seq);
    let fresh = receiver(m, 31014, WILDCARD, None, false);
    assert_eq!(member(m, fresh, f.b, true, FF02_9090), 0, "Member() failed");
    transmit(m, f.a, 31014, FF02_9090, false, false);
    receive(m, fresh, true);
    syscall(CLOSE, &[old_rx]);
    transmit(m, f.a, 31014, FF02_9090, false, false);
    receive(m, fresh, true);
    syscall(CLOSE, &[fresh]);
    syscall(CLOSE, &[other]);
    syscall(CLOSE, &[original]);
}

/// The tests of `Ipv6MulticastNetwork`, in the order in which gtest runs them.
const TESTS: [fn(&mut User, &Netlink, &mut Fixture); 20] = [
    real_veth_receive_and_leave,
    fanout_uses_all_and_independent_references,
    multicast_all_does_not_bypass_device_membership,
    group_only_socket_membership_across_two_ingress_interfaces,
    concrete_bind_and_device_filter_do_not_widen,
    connected_send_uses_multicast_interface,
    loop_clone_can_be_disabled_without_suppressing_wire,
    implicit_all_nodes_honors_multicast_all,
    last_dup_close_releases_membership,
    reuseport_still_fans_out_every_matching_socket,
    connected_group_bind_keeps_receive_address_and_peer_filter,
    output_interface_conflict_does_not_commit,
    group_port_zero_disconnect_sendto_uses_unicast_source,
    explicit_solicited_group_survives_address_deletion,
    explicit_unrelated_solicited_group_survives_address_addition,
    address_keeps_solicited_group_after_explicit_leave,
    zero_join_uses_fib_not_socket_output_preference,
    leave_after_device_deletion_succeeds,
    moved_device_does_not_carry_old_namespace_membership,
    move_away_and_back_old_close_does_not_release_new_epoch,
];

pub fn main() {
    let mut m = User::new(0x2_0000);
    let nl = Netlink::new(&mut m);
    for test in TESTS {
        // `SetUp`, the test, and the fixture's `FdGuard route`.
        let mut fixture = set_up(&mut m, &nl);
        test(&mut m, &nl, &mut fixture);
        syscall(CLOSE, &[fixture.route]);
    }
    exit_group(0)
}
