//! What it tests: `AF_PACKET` membership on DragonOS, from
//! `af_packet_mcast.cc`: `PACKET_ADD_MEMBERSHIP` and `PACKET_DROP_MEMBERSHIP`
//! for `PACKET_MR_PROMISC`, `PACKET_MR_ALLMULTI` and `PACKET_MR_MULTICAST`; the
//! error codes (`ENODEV` for an unknown interface, `EINVAL` for a short
//! `optlen` and for a wrong address length, `EFAULT` for a `packet_mreq` that
//! runs into a guard page); one device reference for a duplicate membership and
//! for the close of the socket; the `IFLA_PROMISCUITY` and `IFLA_ALLMULTI`
//! counts that `RTM_GETLINK` reports, which follow the memberships while the
//! configured `IFF_PROMISC` and `IFF_ALLMULTI` flags do not; a `PACKET_FANOUT`
//! socket that releases its membership when it closes; the administrative
//! receive modes that survive a membership drop; the `RTMGRP_LINK`
//! notifications of the changes; and `RTM_SETLINK` rejecting `IFLA_ALLMULTI` as
//! a count attribute with `EINVAL`.
//! From `af_packet_mcast.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const IOCTL: usize = 16;
const SOCKET: usize = 41;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const BIND: usize = 49;
const SETSOCKOPT: usize = 54;

// Errors.
const ENODEV: isize = 19;
const EFAULT: isize = 14;
const EINVAL: isize = 22;

// Address families, socket types and protocols.
const AF_PACKET: usize = 17;
const AF_NETLINK: usize = 16;
const AF_INET: usize = 2;
const SOCK_RAW: usize = 3;
const SOCK_DGRAM: usize = 2;
const NETLINK_ROUTE: usize = 0;
/// `kEthPAll`; `htons` makes it the protocol of the `AF_PACKET` socket.
const ETH_P_ALL: usize = 0x0003;

// The socket options and the `ioctl`s of the test.
const SOL_SOCKET: usize = 1;
const SOL_PACKET: usize = 263;
const PACKET_ADD_MEMBERSHIP: usize = 1;
const PACKET_DROP_MEMBERSHIP: usize = 2;
const PACKET_FANOUT: usize = 18;
const PACKET_FANOUT_LB: usize = 1;
const SO_RCVTIMEO: usize = 20;
const SIOCGIFINDEX: usize = 0x8933;
const SIOCGIFFLAGS: usize = 0x8913;

// `struct packet_mreq`: `mr_ifindex`, `mr_type`, `mr_alen`, `mr_address[8]`.
const PACKET_MREQ_SIZE: usize = 16;
const MR_IFINDEX: usize = 0;
const MR_TYPE: usize = 4;
const MR_ALEN: usize = 6;
const MR_ADDRESS: usize = 8;
const PACKET_MR_PROMISC: u16 = 1;
const PACKET_MR_MULTICAST: u16 = 0;
const PACKET_MR_ALLMULTI: u16 = 2;
const PACKET_MR_UNICAST: u16 = 3;

// `struct ifreq`: `ifr_name`, then the union; `ifr_ifindex` and `ifr_flags`.
const IFREQ_SIZE: usize = 40;
const IFREQ_IFINDEX: usize = 16;
const IFREQ_FLAGS: usize = 16;

// `struct sockaddr_nl`: the family, the pid and the groups.
const SOCKADDR_NL_SIZE: usize = 12;

// Netlink: the header, the messages, and the attributes of a link.
const NLMSGHDR_SIZE: usize = 16;
const NLMSG_LEN: usize = 0;
const NLMSG_TYPE: usize = 4;
const NLMSG_FLAGS: usize = 6;
const NLMSG_SEQ: usize = 8;
const NLMSG_PID: usize = 12;
const NLMSG_ERROR: u16 = 2;
const NLMSGERR_ERROR: usize = 0;
const NLM_F_REQUEST: u16 = 0x1;
const NLM_F_ACK: u16 = 0x4;
const RTM_NEWLINK: u16 = 16;
const RTM_GETLINK: u16 = 18;
const RTM_SETLINK: u16 = 19;
const RTMGRP_LINK: u32 = 1;
const IFINFOMSG_SIZE: usize = 16;
const IFI_FAMILY: usize = 0;
const IFI_INDEX: usize = 4;
const IFI_FLAGS: usize = 8;
const IFI_CHANGE: usize = 12;
const RTATTR_SIZE: usize = 4;
const RTA_LEN: usize = 0;
const RTA_TYPE: usize = 2;
const IFLA_PROMISCUITY: u16 = 30;
const IFLA_ALLMULTI: u16 = 61;

// The flags of a link.
const IFF_PROMISC: u32 = 0x100;
const IFF_ALLMULTI: u32 = 0x200;

// `mmap`, `mprotect` and `munmap`.
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const PROT_NONE: usize = 0;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;
const PAGE_SIZE: usize = 4096;

/// The request of a link message, and the replies of a route socket.
const NL_STORAGE: usize = 40;
const REPLY_SIZE: usize = 4096;

/// `memset(&ifr, 0, sizeof(ifr)); strncpy(ifr.ifr_name, "ethN", IFNAMSIZ - 1);`
fn put_ifreq_name(ifr: UPtr<u8>, index: usize) {
    ifr.put(&[0; IFREQ_SIZE]);
    let mut name = *b"eth\0\0\0";
    if index < 10 {
        name[3] = b'0' + index as u8;
    } else {
        name[3] = b'0' + (index / 10) as u8;
        name[4] = b'0' + (index % 10) as u8;
    }
    ifr.put(&name);
}

/// `DiscoverIfname`: the first of `eth0` to `eth20` whose `SIOCGIFINDEX`
/// succeeds, as an index into those names; `eth0` when there is none.
fn discover_ifname(m: &mut User) -> usize {
    let sock = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    if sock < 0 {
        return 0;
    }
    let sock = sock as usize;
    let ifr = m.room::<u8>(IFREQ_SIZE);
    for index in 0..=20 {
        put_ifreq_name(ifr, index);
        if syscall(IOCTL, &[sock, SIOCGIFINDEX, ifr.0]) == 0 {
            syscall(CLOSE, &[sock]);
            return index;
        }
    }
    syscall(CLOSE, &[sock]);
    0
}

/// `GetIfIndex`: the index of `eth<index>`, or -1.
fn get_if_index(m: &mut User, index: usize) -> isize {
    let ifr = m.room::<u8>(IFREQ_SIZE);
    put_ifreq_name(ifr, index);
    let ctrl = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    if ctrl < 0 {
        return -1;
    }
    let ctrl = ctrl as usize;
    let rc = syscall(IOCTL, &[ctrl, SIOCGIFINDEX, ifr.0]);
    syscall(CLOSE, &[ctrl]);
    if rc < 0 {
        return -1;
    }
    ifr.field::<i32>(IFREQ_IFINDEX).load() as isize
}

/// `GetIfFlags`: the `ifr_flags` of `eth<index>`, or `None`.
fn get_if_flags(m: &mut User, index: usize) -> Option<u32> {
    let ifr = m.room::<u8>(IFREQ_SIZE);
    put_ifreq_name(ifr, index);
    let control = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    if control < 0 {
        return None;
    }
    let control = control as usize;
    let rc = syscall(IOCTL, &[control, SIOCGIFFLAGS, ifr.0]);
    syscall(CLOSE, &[control]);
    if rc < 0 {
        return None;
    }
    Some(ifr.field::<u16>(IFREQ_FLAGS).load() as u32)
}

/// `SetupMcastEnv`: the index of the NIC and its `AF_PACKET` socket, or `-1`
/// when there is no NIC and `-2` when the socket cannot be made.
fn setup_mcast_env(m: &mut User) -> (isize, isize) {
    let ifname = discover_ifname(m);
    let ifindex = get_if_index(m, ifname);
    if ifindex < 0 {
        return (-1, -1);
    }
    let fd = syscall(SOCKET, &[AF_PACKET, SOCK_RAW, ETH_P_ALL << 8]);
    if fd < 0 {
        return (-2, fd);
    }
    (ifindex, fd)
}

/// `OpenRouteSocket(groups)`: an `AF_NETLINK`/`SOCK_RAW`/`NETLINK_ROUTE`
/// socket, bound to a `sockaddr_nl` with `groups`.
fn open_route_socket(m: &mut User, groups: u32) -> isize {
    let fd = syscall(SOCKET, &[AF_NETLINK, SOCK_RAW, NETLINK_ROUTE]);
    if fd < 0 {
        return fd;
    }
    let fd = fd as usize;
    let address = m.room::<u8>(SOCKADDR_NL_SIZE);
    address.put(&[0; SOCKADDR_NL_SIZE]);
    address.field::<u16>(0).store(AF_NETLINK as u16);
    address.field::<u32>(8).store(groups);
    let bound = syscall(BIND, &[fd, address.0, SOCKADDR_NL_SIZE]);
    if bound < 0 {
        syscall(CLOSE, &[fd]);
        return bound;
    }
    fd as isize
}

/// `LinkSnapshot`: the configured flags and the two counts of a link.
struct LinkSnapshot {
    configured_flags: u32,
    promiscuity: u32,
    allmulti: u32,
}

/// `ParseLinkSnapshot(nlh, ifindex)`: an `RTM_NEWLINK` of `ifindex` that has
/// both `IFLA_PROMISCUITY` and `IFLA_ALLMULTI`.
fn parse_link_snapshot(buf: UPtr<u8>, at: usize, ifindex: i32) -> Option<LinkSnapshot> {
    if buf.field::<u16>(at + NLMSG_TYPE).load() != RTM_NEWLINK {
        return None;
    }
    if buf.field::<i32>(at + NLMSGHDR_SIZE + IFI_INDEX).load() != ifindex {
        return None;
    }
    let mut snapshot = LinkSnapshot {
        configured_flags: buf.field::<u32>(at + NLMSGHDR_SIZE + IFI_FLAGS).load(),
        promiscuity: 0,
        allmulti: 0,
    };
    let (mut have_promiscuity, mut have_allmulti) = (false, false);
    let len = buf.field::<u32>(at + NLMSG_LEN).load() as isize;
    let mut attr_len = len - (NLMSGHDR_SIZE + IFINFOMSG_SIZE) as isize;
    let mut attr = at + NLMSGHDR_SIZE + IFINFOMSG_SIZE;
    while attr_len >= RTATTR_SIZE as isize {
        let rta_len = buf.field::<u16>(attr + RTA_LEN).load() as isize;
        if rta_len < RTATTR_SIZE as isize || rta_len > attr_len {
            break;
        }
        if rta_len - RTATTR_SIZE as isize == 4 {
            let value = buf.field::<u32>(attr + RTATTR_SIZE).load();
            match buf.field::<u16>(attr + RTA_TYPE).load() {
                IFLA_PROMISCUITY => {
                    snapshot.promiscuity = value;
                    have_promiscuity = true;
                }
                IFLA_ALLMULTI => {
                    snapshot.allmulti = value;
                    have_allmulti = true;
                }
                _ => {}
            }
        }
        let step = (rta_len as usize).next_multiple_of(4);
        attr_len -= step as isize;
        attr += step;
    }
    if have_promiscuity && have_allmulti {
        Some(snapshot)
    } else {
        None
    }
}

/// The request buffer and the three reply buffers of the route socket.
struct Netlink {
    /// The request: `req` (32 bytes) of `SetLinkFlags` and `GetLinkSnapshot`,
    /// `char buf[40]` of `SetLinkAllmultiAttr`.
    storage: UPtr<u8>,
    /// `char buf[4096]` of `RecvAck`.
    ack: UPtr<u8>,
    /// `char buf[4096]` of `GetLinkSnapshot`.
    reply: UPtr<u8>,
    /// `char buf[4096]` of `RecvLinkNotification`.
    notification: UPtr<u8>,
}

impl Netlink {
    fn new(m: &mut User) -> Self {
        Netlink {
            storage: m.room::<u8>(NL_STORAGE),
            ack: m.room::<u8>(REPLY_SIZE),
            reply: m.room::<u8>(REPLY_SIZE),
            notification: m.room::<u8>(REPLY_SIZE),
        }
    }

    /// `RecvAck(fd, seq)`: the `NLMSG_ERROR` of `seq`, as the C returns it: 0,
    /// or the positive error that the message carries.
    fn recv_ack(&self, fd: usize, seq: u32) -> isize {
        loop {
            let len = syscall(RECVFROM, &[fd, self.ack.0, REPLY_SIZE, 0, 0, 0]);
            if len < 0 {
                return -len;
            }
            let len = len as usize;
            let mut at = 0;
            while at + NLMSGHDR_SIZE <= len {
                let msg_len = self.ack.field::<u32>(at + NLMSG_LEN).load() as usize;
                if msg_len < NLMSGHDR_SIZE || at + msg_len > len {
                    break;
                }
                if self.ack.field::<u32>(at + NLMSG_SEQ).load() == seq
                    && self.ack.field::<u16>(at + NLMSG_TYPE).load() == NLMSG_ERROR
                {
                    let error = self
                        .ack
                        .field::<i32>(at + NLMSGHDR_SIZE + NLMSGERR_ERROR)
                        .load();
                    return if error == 0 { 0 } else { -(error as isize) };
                }
                at += msg_len.next_multiple_of(4);
            }
        }
    }

    /// `SetLinkFlags(fd, ifindex, flags, change, seq)`.
    fn set_link_flags(&self, fd: usize, ifindex: i32, flags: u32, change: u32, seq: u32) -> isize {
        let s = self.storage;
        s.put(&[0; NL_STORAGE]);
        let len = NLMSGHDR_SIZE + IFINFOMSG_SIZE;
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        s.field::<u16>(NLMSG_TYPE).store(RTM_SETLINK);
        s.field::<u16>(NLMSG_FLAGS).store(NLM_F_REQUEST | NLM_F_ACK);
        s.field::<u32>(NLMSG_SEQ).store(seq);
        s.field::<u32>(NLMSG_PID).store(0);
        s.at(NLMSGHDR_SIZE + IFI_FAMILY).store(0u8);
        s.field::<i32>(NLMSGHDR_SIZE + IFI_INDEX).store(ifindex);
        s.field::<u32>(NLMSGHDR_SIZE + IFI_FLAGS).store(flags);
        s.field::<u32>(NLMSGHDR_SIZE + IFI_CHANGE).store(change);
        let sent = syscall(SENDTO, &[fd, s.0, len, 0, 0, 0]);
        if sent < 0 {
            return -sent;
        }
        self.recv_ack(fd, seq)
    }

    /// `SetLinkAllmultiAttr(fd, ifindex, seq)`: `RTM_SETLINK` with an
    /// `IFLA_ALLMULTI` attribute whose value is 1.
    fn set_link_allmulti_attr(&self, fd: usize, ifindex: i32, seq: u32) -> isize {
        let s = self.storage;
        s.put(&[0; NL_STORAGE]);
        let len = NLMSGHDR_SIZE + IFINFOMSG_SIZE;
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        s.field::<u16>(NLMSG_TYPE).store(RTM_SETLINK);
        s.field::<u16>(NLMSG_FLAGS).store(NLM_F_REQUEST | NLM_F_ACK);
        s.field::<u32>(NLMSG_SEQ).store(seq);
        s.field::<u32>(NLMSG_PID).store(0);
        s.at(NLMSGHDR_SIZE + IFI_FAMILY).store(0u8);
        s.field::<i32>(NLMSGHDR_SIZE + IFI_INDEX).store(ifindex);
        // `attr` lies at `NLMSG_ALIGN(nlh->nlmsg_len)`, which is 32.
        let attr = len;
        s.field::<u16>(attr + RTA_LEN)
            .store((RTATTR_SIZE + 4) as u16);
        s.field::<u16>(attr + RTA_TYPE).store(IFLA_ALLMULTI);
        s.field::<u32>(attr + RTATTR_SIZE).store(1);
        let len = attr + RTATTR_SIZE + 4;
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        let sent = syscall(SENDTO, &[fd, s.0, len, 0, 0, 0]);
        if sent < 0 {
            return -sent;
        }
        self.recv_ack(fd, seq)
    }

    /// `GetLinkSnapshot(fd, ifindex, seq)`: the `RTM_NEWLINK` of the reply to
    /// `RTM_GETLINK`.
    fn get_link_snapshot(&self, fd: usize, ifindex: i32, seq: u32) -> Option<LinkSnapshot> {
        let s = self.storage;
        s.put(&[0; NL_STORAGE]);
        let len = NLMSGHDR_SIZE + IFINFOMSG_SIZE;
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        s.field::<u16>(NLMSG_TYPE).store(RTM_GETLINK);
        s.field::<u16>(NLMSG_FLAGS).store(NLM_F_REQUEST);
        s.field::<u32>(NLMSG_SEQ).store(seq);
        s.field::<u32>(NLMSG_PID).store(0);
        s.at(NLMSGHDR_SIZE + IFI_FAMILY).store(0u8);
        s.field::<i32>(NLMSGHDR_SIZE + IFI_INDEX).store(ifindex);
        if syscall(SENDTO, &[fd, s.0, len, 0, 0, 0]) < 0 {
            return None;
        }
        loop {
            let count = syscall(RECVFROM, &[fd, self.reply.0, REPLY_SIZE, 0, 0, 0]);
            if count < 0 {
                return None;
            }
            let count = count as usize;
            let mut at = 0;
            while at + NLMSGHDR_SIZE <= count {
                let msg_len = self.reply.field::<u32>(at + NLMSG_LEN).load() as usize;
                if msg_len < NLMSGHDR_SIZE || at + msg_len > count {
                    break;
                }
                if self.reply.field::<u32>(at + NLMSG_SEQ).load() == seq {
                    if self.reply.field::<u16>(at + NLMSG_TYPE).load() == NLMSG_ERROR {
                        return None;
                    }
                    if let Some(snapshot) = parse_link_snapshot(self.reply, at, ifindex) {
                        return Some(snapshot);
                    }
                }
                at += msg_len.next_multiple_of(4);
            }
        }
    }

    /// `RecvLinkNotification(fd, ifindex)`: the next `RTM_NEWLINK` of
    /// `ifindex` whose `nlmsg_seq` is 0.
    fn recv_link_notification(&self, fd: usize, ifindex: i32) -> Option<LinkSnapshot> {
        loop {
            let count = syscall(RECVFROM, &[fd, self.notification.0, REPLY_SIZE, 0, 0, 0]);
            if count < 0 {
                return None;
            }
            let count = count as usize;
            let mut at = 0;
            while at + NLMSGHDR_SIZE <= count {
                let msg_len = self.notification.field::<u32>(at + NLMSG_LEN).load() as usize;
                if msg_len < NLMSGHDR_SIZE || at + msg_len > count {
                    break;
                }
                if self.notification.field::<u32>(at + NLMSG_SEQ).load() == 0 {
                    if let Some(snapshot) = parse_link_snapshot(self.notification, at, ifindex) {
                        return Some(snapshot);
                    }
                }
                at += msg_len.next_multiple_of(4);
            }
        }
    }
}

/// `++seq`.
fn next_seq(seq: &mut u32) -> u32 {
    *seq += 1;
    *seq
}

/// `PacketMreq mreq{}`, with `mr_ifindex` and `mr_type`.
fn packet_mreq(m: &mut User, ifindex: i32, kind: u16) -> UPtr<u8> {
    let mreq = m.room::<u8>(PACKET_MREQ_SIZE);
    mreq.put(&[0; PACKET_MREQ_SIZE]);
    mreq.field::<i32>(MR_IFINDEX).store(ifindex);
    mreq.field::<u16>(MR_TYPE).store(kind);
    mreq
}

/// `AfPacketMcast.AddMembershipPromisc`.
fn add_membership_promisc(m: &mut User) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        // `GTEST_SKIP`: no usable NIC found.
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let mreq = packet_mreq(m, ifindex as i32, PACKET_MR_PROMISC);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(PACKET_ADD_MEMBERSHIP) failed: errno={}",
        -rc
    );
    syscall(CLOSE, &[fd as usize]);
}

/// `AfPacketMcast.DropMembershipPromisc`.
fn drop_membership_promisc(m: &mut User) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let mreq = packet_mreq(m, ifindex as i32, PACKET_MR_PROMISC);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(PACKET_ADD_MEMBERSHIP) failed: errno={}",
        -rc
    );
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_DROP_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(PACKET_DROP_MEMBERSHIP) failed: errno={}",
        -rc
    );
    syscall(CLOSE, &[fd as usize]);
}

/// `AfPacketMcast.AddDropMembershipAllmulti`.
fn add_drop_membership_allmulti(m: &mut User) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let mreq = packet_mreq(m, ifindex as i32, PACKET_MR_ALLMULTI);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(PACKET_ADD_MEMBERSHIP) failed: errno={}",
        -rc
    );
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_DROP_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(PACKET_DROP_MEMBERSHIP) failed: errno={}",
        -rc
    );
    syscall(CLOSE, &[fd as usize]);
}

/// `AfPacketMcast.UnknownMrTypeMatchesLinuxNoop`.
fn unknown_mr_type_matches_linux_noop(m: &mut User) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let mreq = packet_mreq(m, ifindex as i32, 999);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(PACKET_ADD_MEMBERSHIP) failed: errno={}",
        -rc
    );
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_DROP_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(PACKET_DROP_MEMBERSHIP) failed: errno={}",
        -rc
    );
    syscall(CLOSE, &[fd as usize]);
}

/// `AfPacketMcast.UnknownIfindexReturnsENODEV`.
fn unknown_ifindex_returns_enodev(m: &mut User) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let mreq = packet_mreq(m, 99999, PACKET_MR_PROMISC);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, -ENODEV);
    syscall(CLOSE, &[fd as usize]);
}

/// `AfPacketMcast.AddDropMembershipMulticast`.
fn add_drop_membership_multicast(m: &mut User) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let mreq = packet_mreq(m, ifindex as i32, PACKET_MR_MULTICAST);
    mreq.field::<u16>(MR_ALEN).store(6);
    // Multicast MAC 01:00:5e:00:00:01.
    mreq.at(MR_ADDRESS)
        .put(&[0x01, 0x00, 0x5e, 0x00, 0x00, 0x01]);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(PACKET_ADD_MEMBERSHIP) failed: errno={}",
        -rc
    );
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_DROP_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(PACKET_DROP_MEMBERSHIP) failed: errno={}",
        -rc
    );
    syscall(CLOSE, &[fd as usize]);
}

/// `AfPacketMcast.MembershipPayloadValidationMatchesLinux`.
fn membership_payload_validation_matches_linux(m: &mut User) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let mreq = packet_mreq(m, ifindex as i32, PACKET_MR_MULTICAST);
    mreq.field::<u16>(MR_ALEN).store(6);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            1,
            PACKET_MREQ_SIZE - 1,
        ],
    );
    assert_eq!(rc, -EINVAL, "short optlen must win over an invalid pointer");

    let pages = ok(syscall(
        MMAP,
        &[
            0,
            PAGE_SIZE * 2,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    let tail = UPtr::<u8>::new(pages + PAGE_SIZE - PACKET_MREQ_SIZE);
    let mut bytes = [0u8; PACKET_MREQ_SIZE];
    mreq.get(&mut bytes);
    tail.put(&bytes);
    let rc = syscall(MPROTECT, &[pages + PAGE_SIZE, PAGE_SIZE, PROT_NONE]);
    assert_eq!(rc, 0, "mprotect() failed: errno={}", -rc);
    let rc = syscall(
        SETSOCKOPT,
        &[fd as usize, SOL_PACKET, PACKET_ADD_MEMBERSHIP, tail.0, 40],
    );
    assert_eq!(
        rc, -EFAULT,
        "packet_mreq_max copy must cover the declared extension"
    );
    let rc = syscall(MUNMAP, &[pages, PAGE_SIZE * 2]);
    assert_eq!(rc, 0, "munmap() failed: errno={}", -rc);

    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE - 1,
        ],
    );
    assert_eq!(rc, -EINVAL);
    mreq.field::<u16>(MR_ALEN).store(9);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, -EINVAL);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_DROP_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, -EINVAL);
    syscall(CLOSE, &[fd as usize]);
}

/// `AfPacketMcast.AddressMembershipRequiresDeviceAddressLength`.
fn address_membership_requires_device_address_length(m: &mut User) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    for &kind in &[PACKET_MR_MULTICAST, PACKET_MR_UNICAST] {
        let mreq = packet_mreq(m, ifindex as i32, kind);
        mreq.field::<u16>(MR_ALEN).store(5);
        let rc = syscall(
            SETSOCKOPT,
            &[
                fd as usize,
                SOL_PACKET,
                PACKET_ADD_MEMBERSHIP,
                mreq.0,
                PACKET_MREQ_SIZE,
            ],
        );
        assert_eq!(rc, -EINVAL);
        mreq.field::<u16>(MR_ALEN).store(7);
        let rc = syscall(
            SETSOCKOPT,
            &[
                fd as usize,
                SOL_PACKET,
                PACKET_ADD_MEMBERSHIP,
                mreq.0,
                PACKET_MREQ_SIZE,
            ],
        );
        assert_eq!(rc, -EINVAL);
        mreq.field::<u16>(MR_ALEN).store(6);
        let rc = syscall(
            SETSOCKOPT,
            &[
                fd as usize,
                SOL_PACKET,
                PACKET_ADD_MEMBERSHIP,
                mreq.0,
                PACKET_MREQ_SIZE,
            ],
        );
        assert_eq!(
            rc, 0,
            "setsockopt(PACKET_ADD_MEMBERSHIP) failed: errno={}",
            -rc
        );
        let rc = syscall(
            SETSOCKOPT,
            &[
                fd as usize,
                SOL_PACKET,
                PACKET_DROP_MEMBERSHIP,
                mreq.0,
                PACKET_MREQ_SIZE,
            ],
        );
        assert_eq!(
            rc, 0,
            "setsockopt(PACKET_DROP_MEMBERSHIP) failed: errno={}",
            -rc
        );
    }
    syscall(CLOSE, &[fd as usize]);
}

/// `AfPacketMcast.DropMissingMembershipIsIdempotent`.
fn drop_missing_membership_is_idempotent(m: &mut User) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let mreq = packet_mreq(m, ifindex as i32, PACKET_MR_PROMISC);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_DROP_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(PACKET_DROP_MEMBERSHIP) failed: errno={}",
        -rc
    );
    syscall(CLOSE, &[fd as usize]);
}

/// `AfPacketMcast.DuplicateMembershipAndCloseUseOneDeviceReference`.
fn duplicate_membership_and_close_use_one_device_reference(m: &mut User, nl: &Netlink) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let route_fd = open_route_socket(m, 0);
    assert!(
        route_fd >= 0,
        "OpenRouteSocket() failed: errno={}",
        -route_fd
    );
    let route_fd = route_fd as usize;
    let mut seq: u32 = 100;
    let baseline = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    assert!(baseline.is_some(), "GetLinkSnapshot(baseline) failed");
    let baseline = baseline.unwrap();

    let mreq = packet_mreq(m, ifindex as i32, PACKET_MR_PROMISC);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, 0, "setsockopt(PACKET_ADD_MEMBERSHIP) failed");
    let first = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    assert!(first.is_some(), "GetLinkSnapshot(first) failed");
    let first = first.unwrap();
    assert_eq!(first.promiscuity, baseline.promiscuity + 1);

    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, 0, "setsockopt(PACKET_ADD_MEMBERSHIP) failed");
    let duplicate = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    assert!(duplicate.is_some(), "GetLinkSnapshot(duplicate) failed");
    let duplicate = duplicate.unwrap();
    assert_eq!(duplicate.promiscuity, first.promiscuity);

    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_DROP_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, 0, "setsockopt(PACKET_DROP_MEMBERSHIP) failed");
    let first_drop = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    assert!(first_drop.is_some(), "GetLinkSnapshot(first_drop) failed");
    let first_drop = first_drop.unwrap();
    assert_eq!(first_drop.promiscuity, first.promiscuity);

    syscall(CLOSE, &[fd as usize]);
    let closed = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    assert!(closed.is_some(), "GetLinkSnapshot(closed) failed");
    let closed = closed.unwrap();
    assert_eq!(closed.promiscuity, baseline.promiscuity);
    syscall(CLOSE, &[route_fd]);
}

/// `AfPacketMcast.MembershipCountsDoNotChangeConfiguredFlags`.
fn membership_counts_do_not_change_configured_flags(m: &mut User, nl: &Netlink) {
    let ifname = discover_ifname(m);
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let route_fd = open_route_socket(m, 0);
    assert!(
        route_fd >= 0,
        "OpenRouteSocket() failed: errno={}",
        -route_fd
    );
    let route_fd = route_fd as usize;
    let mut seq: u32 = 125;
    let baseline = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    let baseline_ioctl = get_if_flags(m, ifname);
    assert!(baseline.is_some(), "GetLinkSnapshot(baseline) failed");
    assert!(baseline_ioctl.is_some(), "GetIfFlags(baseline) failed");
    let baseline = baseline.unwrap();
    let baseline_ioctl = baseline_ioctl.unwrap();

    let promisc = packet_mreq(m, ifindex as i32, PACKET_MR_PROMISC);
    let allmulti = packet_mreq(m, ifindex as i32, PACKET_MR_ALLMULTI);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            promisc.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, 0, "setsockopt(PACKET_ADD_MEMBERSHIP) failed");
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            allmulti.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, 0, "setsockopt(PACKET_ADD_MEMBERSHIP) failed");

    let active = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    let active_ioctl = get_if_flags(m, ifname);
    assert!(active.is_some(), "GetLinkSnapshot(active) failed");
    assert!(active_ioctl.is_some(), "GetIfFlags(active) failed");
    let active = active.unwrap();
    let active_ioctl = active_ioctl.unwrap();
    assert_eq!(active.promiscuity, baseline.promiscuity + 1);
    assert_eq!(active.allmulti, baseline.allmulti + 1);
    let modes = IFF_PROMISC | IFF_ALLMULTI;
    assert_eq!(
        active.configured_flags & modes,
        baseline.configured_flags & modes
    );
    assert_eq!(active_ioctl & modes, baseline_ioctl & modes);
    syscall(CLOSE, &[route_fd]);
    syscall(CLOSE, &[fd as usize]);
}

/// `AfPacketMcast.FanoutCloseReleasesPromiscMembership`.
fn fanout_close_releases_promisc_membership(m: &mut User, nl: &Netlink) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let route_fd = open_route_socket(m, 0);
    assert!(
        route_fd >= 0,
        "OpenRouteSocket() failed: errno={}",
        -route_fd
    );
    let route_fd = route_fd as usize;
    let mut seq: u32 = 150;
    let baseline = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    assert!(baseline.is_some(), "GetLinkSnapshot(baseline) failed");
    let baseline = baseline.unwrap();

    let mreq = packet_mreq(m, ifindex as i32, PACKET_MR_PROMISC);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(
        rc, 0,
        "setsockopt(PACKET_ADD_MEMBERSHIP) failed: errno={}",
        -rc
    );
    const FANOUT_GROUP: usize = 0x5a30;
    let fanout = ((PACKET_FANOUT_LB << 16) | FANOUT_GROUP) as i32;
    let fanout = m.value(fanout);
    let rc = syscall(
        SETSOCKOPT,
        &[fd as usize, SOL_PACKET, PACKET_FANOUT, fanout.0, 4],
    );
    assert_eq!(rc, 0, "setsockopt(PACKET_FANOUT) failed: errno={}", -rc);
    let active = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    assert!(active.is_some(), "GetLinkSnapshot(active) failed");
    let active = active.unwrap();
    assert_eq!(active.promiscuity, baseline.promiscuity + 1);

    syscall(CLOSE, &[fd as usize]);
    let closed = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    assert!(closed.is_some(), "GetLinkSnapshot(closed) failed");
    let closed = closed.unwrap();
    assert_eq!(closed.promiscuity, baseline.promiscuity);
    syscall(CLOSE, &[route_fd]);
}

/// `AfPacketMcast.AdministrativeReceiveModesSurviveMembershipDrop`.
fn administrative_receive_modes_survive_membership_drop(m: &mut User, nl: &Netlink) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let route_fd = open_route_socket(m, 0);
    assert!(
        route_fd >= 0,
        "OpenRouteSocket() failed: errno={}",
        -route_fd
    );
    let route_fd = route_fd as usize;
    let mut seq: u32 = 200;
    let baseline = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    assert!(baseline.is_some(), "GetLinkSnapshot(baseline) failed");
    let baseline = baseline.unwrap();

    // `LinkFlagsRestore restore(route_fd.Get(), ifindex, baseline->configured_flags, &seq);`
    let modes = IFF_PROMISC | IFF_ALLMULTI;
    let rc = nl.set_link_flags(route_fd, ifindex as i32, modes, modes, next_seq(&mut seq));
    assert_eq!(rc, 0, "SetLinkFlags() failed: {}", rc);
    let configured = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    assert!(configured.is_some(), "GetLinkSnapshot(configured) failed");
    let configured = configured.unwrap();
    assert_eq!(configured.configured_flags & modes, modes);
    let had_promisc = if baseline.configured_flags & IFF_PROMISC != 0 {
        0
    } else {
        1
    };
    let had_allmulti = if baseline.configured_flags & IFF_ALLMULTI != 0 {
        0
    } else {
        1
    };
    assert_eq!(configured.promiscuity, baseline.promiscuity + had_promisc);
    assert_eq!(configured.allmulti, baseline.allmulti + had_allmulti);

    let promisc = packet_mreq(m, ifindex as i32, PACKET_MR_PROMISC);
    let allmulti = packet_mreq(m, ifindex as i32, PACKET_MR_ALLMULTI);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            promisc.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, 0, "setsockopt(PACKET_ADD_MEMBERSHIP) failed");
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            allmulti.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, 0, "setsockopt(PACKET_ADD_MEMBERSHIP) failed");
    let added = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    assert!(added.is_some(), "GetLinkSnapshot(added) failed");
    let added = added.unwrap();
    assert_eq!(added.promiscuity, configured.promiscuity + 1);
    assert_eq!(added.allmulti, configured.allmulti + 1);

    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_DROP_MEMBERSHIP,
            promisc.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, 0, "setsockopt(PACKET_DROP_MEMBERSHIP) failed");
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_DROP_MEMBERSHIP,
            allmulti.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, 0, "setsockopt(PACKET_DROP_MEMBERSHIP) failed");
    let dropped = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    assert!(dropped.is_some(), "GetLinkSnapshot(dropped) failed");
    let dropped = dropped.unwrap();
    assert_eq!(dropped.configured_flags & modes, modes);
    assert_eq!(dropped.promiscuity, configured.promiscuity);
    assert_eq!(dropped.allmulti, configured.allmulti);

    // The destructor of `LinkFlagsRestore` restores the configured flags.
    let original = baseline.configured_flags & modes;
    nl.set_link_flags(
        route_fd,
        ifindex as i32,
        original,
        modes,
        next_seq(&mut seq),
    );
    syscall(CLOSE, &[route_fd]);
    syscall(CLOSE, &[fd as usize]);
}

/// `AfPacketMcast.MembershipChangesNotifyLinkSubscribers`.
fn membership_changes_notify_link_subscribers(m: &mut User, nl: &Netlink) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let route_fd = open_route_socket(m, RTMGRP_LINK);
    assert!(
        route_fd >= 0,
        "OpenRouteSocket() failed: errno={}",
        -route_fd
    );
    let route_fd = route_fd as usize;
    let timeout = m.value([1u64, 0u64]);
    let rc = syscall(
        SETSOCKOPT,
        &[route_fd, SOL_SOCKET, SO_RCVTIMEO, timeout.0, 16],
    );
    assert_eq!(rc, 0, "setsockopt(SO_RCVTIMEO) failed: errno={}", -rc);
    let mut seq: u32 = 300;
    let baseline = nl.get_link_snapshot(route_fd, ifindex as i32, next_seq(&mut seq));
    assert!(baseline.is_some(), "GetLinkSnapshot(baseline) failed");
    let baseline = baseline.unwrap();

    let mreq = packet_mreq(m, ifindex as i32, PACKET_MR_PROMISC);
    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_ADD_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, 0, "setsockopt(PACKET_ADD_MEMBERSHIP) failed");
    let added = nl.recv_link_notification(route_fd, ifindex as i32);
    assert!(added.is_some(), "RecvLinkNotification(added) failed");
    let added = added.unwrap();
    assert_eq!(added.promiscuity, baseline.promiscuity + 1);

    let rc = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_PACKET,
            PACKET_DROP_MEMBERSHIP,
            mreq.0,
            PACKET_MREQ_SIZE,
        ],
    );
    assert_eq!(rc, 0, "setsockopt(PACKET_DROP_MEMBERSHIP) failed");
    let dropped = nl.recv_link_notification(route_fd, ifindex as i32);
    assert!(dropped.is_some(), "RecvLinkNotification(dropped) failed");
    let dropped = dropped.unwrap();
    assert_eq!(dropped.promiscuity, baseline.promiscuity);

    syscall(CLOSE, &[route_fd]);
    syscall(CLOSE, &[fd as usize]);
}

/// `AfPacketMcast.SetLinkRejectsAllmultiCountAttribute`.
fn set_link_rejects_allmulti_count_attribute(m: &mut User, nl: &Netlink) {
    let (ifindex, fd) = setup_mcast_env(m);
    if ifindex == -1 {
        skip("there is no usable NIC");
        return;
    }
    assert_ne!(
        ifindex, -2,
        "Failed to create AF_PACKET socket: errno={}",
        -fd
    );
    let route_fd = open_route_socket(m, 0);
    assert!(
        route_fd >= 0,
        "OpenRouteSocket() failed: errno={}",
        -route_fd
    );
    let rc = nl.set_link_allmulti_attr(route_fd as usize, ifindex as i32, 400);
    assert_eq!(rc, EINVAL);
    syscall(CLOSE, &[route_fd as usize]);
    syscall(CLOSE, &[fd as usize]);
}

pub fn main() {
    // In an installed DragonOS a script has done this before the test starts.
    if cfg!(miri) {
        init::dragonos_network();
    }
    let mut m = User::new(0x8000);
    let nl = Netlink::new(&mut m);
    add_membership_promisc(&mut m);
    drop_membership_promisc(&mut m);
    add_drop_membership_allmulti(&mut m);
    unknown_mr_type_matches_linux_noop(&mut m);
    unknown_ifindex_returns_enodev(&mut m);
    add_drop_membership_multicast(&mut m);
    membership_payload_validation_matches_linux(&mut m);
    address_membership_requires_device_address_length(&mut m);
    drop_missing_membership_is_idempotent(&mut m);
    duplicate_membership_and_close_use_one_device_reference(&mut m, &nl);
    membership_counts_do_not_change_configured_flags(&mut m, &nl);
    fanout_close_releases_promisc_membership(&mut m, &nl);
    administrative_receive_modes_survive_membership_drop(&mut m, &nl);
    membership_changes_notify_link_subscribers(&mut m, &nl);
    set_link_rejects_allmulti_count_attribute(&mut m, &nl);
    exit_group(0)
}
