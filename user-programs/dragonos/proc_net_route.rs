//! DragonOS, `proc_net_route.cc`: `/proc/net/route` shows the IPv4 routes of
//! the main table as records of 128 bytes, ordered by destination, by prefix
//! length and by metric, with the flags and the mask that Linux prints; the
//! file can be read in blocks of one byte and sought; and a file that is open
//! keeps the network namespace in which it was opened.
//! From `proc_net_route.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

use core::fmt::{self, Write};

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const IOCTL: usize = 16;
const SOCKET: usize = 41;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const BIND: usize = 49;
const OPENAT: usize = 257;
const UNSHARE: usize = 272;

// Errors.
const EACCES: isize = 13;
const EPROTO: isize = 71;

// Flags of `open`, `lseek` and `unshare`.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_RDWR: usize = 2;
const SEEK_SET: usize = 0;
const CLONE_NEWNET: usize = 0x4000_0000;

// Address families, socket types and the rest of the socket interface.
const AF_UNIX: usize = 1;
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const AF_NETLINK: usize = 16;
const SOCK_RAW: usize = 3;
const SOCK_DGRAM: usize = 2;
const SOCK_CLOEXEC: usize = 0x8_0000;
const NETLINK_ROUTE: usize = 0;
const SIOCGIFINDEX: usize = 0x8933;
const IFF_UP: usize = 1;

// Netlink: the types of the messages, their flags, and the attributes.
const NLMSG_ERROR: u16 = 2;
const NLM_F_REQUEST: u16 = 0x1;
const NLM_F_ACK: u16 = 0x4;
const NLM_F_CREATE: u16 = 0x400;
const NLM_F_EXCL: u16 = 0x200;
const RTM_SETLINK: u16 = 19;
const RTM_NEWROUTE: u16 = 24;
const IFLA_IFNAME: u16 = 3;
const RTA_DST: u16 = 1;
const RTA_OIF: u16 = 4;
const RTA_PRIORITY: u16 = 6;
const RT_TABLE_MAIN: u8 = 254;
const RT_SCOPE_LINK: u8 = 253;
const RTN_UNICAST: u8 = 1;
const RTPROT_STATIC: u8 = 4;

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
// `struct rtmsg`: 12 bytes.
const RTMSG_SIZE: usize = 12;
const RTM_FAMILY: usize = 0;
const RTM_DST_LEN: usize = 1;
const RTM_SRC_LEN: usize = 2;
const RTM_TOS: usize = 3;
const RTM_TABLE: usize = 4;
const RTM_PROTOCOL: usize = 5;
const RTM_SCOPE: usize = 6;
const RTM_TYPE: usize = 7;
const RTM_FLAGS: usize = 8;
// `struct rtattr`: `rta_len` and `rta_type`, then the value.
const RTATTR_SIZE: usize = 4;
const RTA_LEN: usize = 0;
const RTA_TYPE: usize = 2;

// `struct sockaddr_nl`: the family, the pid and the groups; 12 bytes.
const SOCKADDR_NL: usize = 12;
// `struct ifreq`: `ifr_name` at 0, `ifr_ifindex` at 16; 40 bytes.
const IFREQ_SIZE: usize = 40;
const IFREQ_IFINDEX: usize = 16;

/// `kRecordSize`: a record of `/proc/net/route`.
const RECORD: usize = 128;
/// The routes of the first test: four, and one for each of 36 hosts.
const ROUTES: usize = 40;
/// The whole of `/proc/net/route` in the first test.
const EXPECTED: usize = RECORD * (ROUTES + 1);
/// `char buffer[4096]` of `ReadAll`.
const READ_BUFFER: usize = 4096;
/// `char buffer[4096]` of `RecvAck`.
const ACK_BUFFER: usize = 4096;
/// `char storage[128]` of `RenameLink`; enough for the requests that the C
/// builds in the `char buf[512]` of `SendRouteRequest` and
/// `SendIpv6RouteRequest`.
const LINK_STORAGE: usize = 128;
/// `constexpr off_t offset = 4105`.
const OFFSET: usize = 4105;

/// `kRoutePath`.
const ROUTE_PATH: &str = "/proc/net/route";
/// `constexpr char iface[] = "r\xC3\xB6ute"`.
const IFACE: &[u8] = b"r\xC3\xB6ute";
/// The same, with the 0 that `IFLA_IFNAME` carries.
const IFACE_NUL: &[u8] = b"r\xC3\xB6ute\0";
/// The title of the file.
const TITLE: &[u8] =
    b"Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT";
/// `2001:db8:1::`.
const IPV6_2001_DB8_1: [u8; 16] = [0x20, 0x01, 0x0d, 0xb8, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
/// `kAdd`.
const K_ADD: u16 = NLM_F_REQUEST | NLM_F_ACK | NLM_F_CREATE | NLM_F_EXCL;

/// A route of the test, as `RouteSpec`.
#[derive(Clone, Copy)]
struct RouteSpec {
    dst: u32,
    prefix_len: u8,
    table: u8,
    oif: u32,
    priority: u32,
}

impl RouteSpec {
    /// `{.dst = .., .prefix_len = .., .table = RT_TABLE_MAIN, .oif = lo}`.
    const fn new(dst: u32, prefix_len: u8, oif: u32, priority: u32) -> Self {
        RouteSpec {
            dst,
            prefix_len,
            table: RT_TABLE_MAIN,
            oif,
            priority,
        }
    }
}

/// `Ipv4("a.b.c.d")`: the address as `inet_addr` gives it, whose bytes in
/// memory are those of the network.
const fn ipv4(a: u8, b: u8, c: u8, d: u8) -> u32 {
    u32::from_ne_bytes([a, b, c, d])
}

/// `htonl`: the value in the byte order of the network.
fn htonl(value: u32) -> u32 {
    value.swap_bytes()
}

/// The `routes` of the first test, in the order in which the test lists them.
fn routes(lo: u32) -> [RouteSpec; ROUTES] {
    let mut routes = [RouteSpec::new(0, 0, lo, 0); ROUTES];
    routes[0] = RouteSpec::new(ipv4(10, 3, 0, 0), 24, lo, 7);
    routes[1] = RouteSpec::new(ipv4(10, 3, 0, 0), 24, lo, 42);
    routes[2] = RouteSpec::new(ipv4(192, 0, 0, 0), 32, lo, u32::MAX);
    routes[3] = RouteSpec::new(ipv4(192, 0, 0, 0), 8, lo, 0);
    for (i, route) in routes.iter_mut().enumerate().skip(4) {
        *route = RouteSpec::new(htonl(0xc633_6400 + (i - 3) as u32), 32, lo, 0);
    }
    routes
}

/// `Record(line)`: `line`, padded with blanks to 127 bytes and with a newline.
fn record(line: &[u8]) -> [u8; RECORD] {
    let mut record = [b' '; RECORD];
    record[..line.len()].copy_from_slice(line);
    record[RECORD - 1] = b'\n';
    record
}

/// The `snprintf` of `ExpectedRoute`: a line, shorter than a record.
struct Line {
    bytes: [u8; RECORD - 1],
    len: usize,
}

impl Line {
    fn push(&mut self, bytes: &[u8]) {
        let end = self.len + bytes.len();
        assert!(end <= self.bytes.len(), "the line does not fit a record");
        self.bytes[self.len..end].copy_from_slice(bytes);
        self.len = end;
    }
}

impl Write for Line {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.len + s.len();
        if end > self.bytes.len() {
            return Err(fmt::Error);
        }
        self.bytes[self.len..end].copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// `ExpectedRoute(iface, route)`: one record.
fn expected_route(iface: &[u8], route: RouteSpec) -> [u8; RECORD] {
    let mask = if route.prefix_len == 0 {
        0
    } else {
        u32::MAX << (32 - route.prefix_len as u32)
    };
    let gateway = 0;
    let flags = 1 | if gateway != 0 { 2 } else { 0 } | if route.prefix_len == 32 { 4 } else { 0 };
    let mut line = Line {
        bytes: [0; RECORD - 1],
        len: 0,
    };
    line.push(iface);
    write!(
        line,
        "\t{:08X}\t{:08X}\t{:04X}\t0\t0\t{}\t{:08X}\t0\t0\t0",
        route.dst,
        gateway,
        flags,
        route.priority as i32,
        htonl(mask)
    )
    .unwrap();
    record(&line.bytes[..line.len])
}

/// The `expected` of the first test: the title, then one record per route.
fn expected_records(iface: &[u8], routes: &[RouteSpec; ROUTES]) -> [u8; EXPECTED] {
    let mut expected = [0; EXPECTED];
    expected[..RECORD].copy_from_slice(&record(TITLE));
    for (i, route) in routes.iter().enumerate() {
        let at = (i + 1) * RECORD;
        expected[at..at + RECORD].copy_from_slice(&expected_route(iface, *route));
    }
    expected
}

/// `AddAttr`: the attribute at the next multiple of 4, which leaves the
/// message at the next multiple of 4.
fn add_attr(storage: UPtr<u8>, at: usize, kind: u16, value: &[u8]) -> usize {
    let at = at.next_multiple_of(4);
    let len = RTATTR_SIZE + value.len();
    storage.field::<u16>(at + RTA_LEN).store(len as u16);
    storage.field::<u16>(at + RTA_TYPE).store(kind);
    storage.at(at + RTATTR_SIZE).put(value);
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

/// `ReadAll`: reads `block` at a time into `buffer`, appends to `out`, and
/// stops when `read` returns 0.
fn read_all(fd: usize, block: usize, buffer: UPtr<u8>, out: &mut [u8]) -> usize {
    let mut total = 0;
    loop {
        let count = syscall(READ, &[fd, buffer.0, block]);
        if count <= 0 {
            assert_eq!(count, 0, "read() failed: errno={}", -count);
            return total;
        }
        let count = count as usize;
        for (i, byte) in out[total..total + count].iter_mut().enumerate() {
            *byte = buffer.at(i).load();
        }
        total += count;
    }
}

/// `hay.find(needle) != npos`.
fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|window| window == needle)
}

/// The route socket of a test, and the buffers of its requests and replies.
struct RouteSocket {
    fd: isize,
    /// `char storage[128]`, zeroed at each request.
    storage: UPtr<u8>,
    /// `char buffer[4096]` of `RecvAck`.
    reply: UPtr<u8>,
}

impl RouteSocket {
    fn new(m: &mut User, fd: isize) -> Self {
        RouteSocket {
            fd,
            storage: m.room::<u8>(LINK_STORAGE),
            reply: m.room::<u8>(ACK_BUFFER),
        }
    }

    /// `send(fd, header, header->nlmsg_len, 0)`, then `RecvAck(fd, seq)`.
    fn send_and_ack(&mut self, len: usize, seq: u32) -> isize {
        let sent = syscall(SENDTO, &[self.fd as usize, self.storage.0, len, 0, 0, 0]);
        if sent != len as isize {
            return if sent < 0 { sent } else { -EPROTO };
        }
        self.recv_ack(seq)
    }

    /// `RecvAck`: `recv` until a datagram holds the `NLMSG_ERROR` of `seq`;
    /// other messages are passed over.
    fn recv_ack(&mut self, seq: u32) -> isize {
        loop {
            let count = syscall(
                RECVFROM,
                &[self.fd as usize, self.reply.0, ACK_BUFFER, 0, 0, 0],
            );
            if count < 0 {
                return count;
            }
            let mut at = 0;
            let mut left = count as usize;
            // `NLMSG_OK` and `NLMSG_NEXT`.
            while left >= NLMSGHDR_SIZE {
                let message = self.reply.at(at);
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
                at += step;
                left = left.saturating_sub(step);
            }
        }
    }

    /// The `nlmsghdr` and the `ifinfomsg` of a `RTM_SETLINK`.
    fn set_link(&mut self, ifindex: u32, flags: u32, change: u32, seq: u32) {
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
        s.field::<u32>(NLMSGHDR_SIZE + IFI_FLAGS).store(flags);
        s.field::<u32>(NLMSGHDR_SIZE + IFI_CHANGE).store(change);
    }

    /// `RenameLink`: `RTM_SETLINK` with `IFLA_IFNAME`.
    fn rename_link(&mut self, ifindex: u32, name: &[u8], seq: u32) -> isize {
        self.set_link(ifindex, 0, 0, seq);
        let len = add_attr(
            self.storage,
            NLMSGHDR_SIZE + IFINFOMSG_SIZE,
            IFLA_IFNAME,
            name,
        );
        self.storage.field::<u32>(NLMSG_LEN).store(len as u32);
        self.send_and_ack(len, seq)
    }

    /// `SetLinkUp`: `RTM_SETLINK` with `IFF_UP` in `ifi_flags` and in
    /// `ifi_change`.
    fn set_link_up(&mut self, ifindex: u32, up: bool, seq: u32) -> isize {
        let flags = if up { IFF_UP as u32 } else { 0 };
        self.set_link(ifindex, flags, flags, seq);
        self.send_and_ack(NLMSGHDR_SIZE + IFINFOMSG_SIZE, seq)
    }

    /// The `nlmsghdr` and the `rtmsg` of a route request.
    fn set_route(
        &mut self,
        kind: u16,
        flags: u16,
        family: u8,
        prefix_len: u8,
        table: u8,
        scope: u8,
        seq: u32,
    ) {
        let s = self.storage;
        s.put(&[0; LINK_STORAGE]);
        s.field::<u32>(NLMSG_LEN)
            .store((NLMSGHDR_SIZE + RTMSG_SIZE) as u32);
        s.field::<u16>(NLMSG_TYPE).store(kind);
        s.field::<u16>(NLMSG_FLAGS).store(flags);
        s.field::<u32>(NLMSG_SEQ).store(seq);
        s.field::<u32>(NLMSG_PID).store(0);
        s.at(NLMSGHDR_SIZE + RTM_FAMILY).store(family);
        s.at(NLMSGHDR_SIZE + RTM_DST_LEN).store(prefix_len);
        s.at(NLMSGHDR_SIZE + RTM_SRC_LEN).store(0);
        s.at(NLMSGHDR_SIZE + RTM_TOS).store(0);
        s.at(NLMSGHDR_SIZE + RTM_TABLE).store(table);
        s.at(NLMSGHDR_SIZE + RTM_PROTOCOL).store(RTPROT_STATIC);
        s.at(NLMSGHDR_SIZE + RTM_SCOPE).store(scope);
        s.at(NLMSGHDR_SIZE + RTM_TYPE).store(RTN_UNICAST);
        s.field::<u32>(NLMSGHDR_SIZE + RTM_FLAGS).store(0);
    }

    /// `SendRouteRequest`: `RTM_NEWROUTE` with `RTA_DST` and `RTA_OIF`, and
    /// with `RTA_PRIORITY` when the metric is not 0.
    fn send_route_request(&mut self, kind: u16, flags: u16, route: RouteSpec, seq: u32) -> isize {
        self.set_route(
            kind,
            flags,
            AF_INET as u8,
            route.prefix_len,
            route.table,
            RT_SCOPE_LINK,
            seq,
        );
        let s = self.storage;
        let mut len = NLMSGHDR_SIZE + RTMSG_SIZE;
        len = add_attr(s, len, RTA_DST, &route.dst.to_ne_bytes());
        len = add_attr(s, len, RTA_OIF, &route.oif.to_ne_bytes());
        if route.priority != 0 {
            len = add_attr(s, len, RTA_PRIORITY, &route.priority.to_ne_bytes());
        }
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        self.send_and_ack(len, seq)
    }

    /// `SendIpv6RouteRequest`: `RTM_NEWROUTE` with an IPv6 `RTA_DST`.
    fn send_ipv6_route_request(
        &mut self,
        kind: u16,
        flags: u16,
        dst: &[u8; 16],
        prefix_len: u8,
        oif: u32,
        scope: u8,
        seq: u32,
    ) -> isize {
        self.set_route(kind, flags, AF_INET6 as u8, prefix_len, 0, scope, seq);
        let s = self.storage;
        let mut len = NLMSGHDR_SIZE + RTMSG_SIZE;
        len = add_attr(s, len, RTA_DST, dst);
        len = add_attr(s, len, RTA_OIF, &oif.to_ne_bytes());
        s.field::<u32>(NLMSG_LEN).store(len as u32);
        self.send_and_ack(len, seq)
    }
}

/// `ProcNetRoute.MainTableRecordsMatchLinuxAndSupportSmallReadsAndSeeks`.
fn main_table_records(m: &mut User, path: usize, buffer: UPtr<u8>) {
    let rc = syscall(UNSHARE, &[CLONE_NEWNET]);
    assert_eq!(rc, 0, "unshare(CLONE_NEWNET) failed: errno={}", -rc);

    let fd = open_route_socket(m);
    assert!(fd >= 0, "OpenRouteSocket() failed: errno={}", -fd);
    let mut nl = RouteSocket::new(m, fd);

    let lo = if_nametoindex(m, b"lo\0");
    assert_ne!(lo, 0, "if_nametoindex(\"lo\") failed");

    let mut seq = 1u32;
    seq += 1;
    assert_eq!(nl.rename_link(lo, IFACE_NUL, seq), 0);
    seq += 1;
    assert_eq!(nl.set_link_up(lo, true, seq), 0);

    // Order by destination first, then longest prefix for aliases at the
    // same destination. The equal-prefix rows are ordered by metric.
    let routes = routes(lo);
    for route in routes.iter().rev() {
        seq += 1;
        assert_eq!(nl.send_route_request(RTM_NEWROUTE, K_ADD, *route, seq), 0);
    }
    let other_table = RouteSpec {
        dst: ipv4(203, 0, 113, 0),
        prefix_len: 24,
        table: 100,
        oif: lo,
        priority: 0,
    };
    seq += 1;
    assert_eq!(
        nl.send_route_request(RTM_NEWROUTE, K_ADD, other_table, seq),
        0
    );
    seq += 1;
    assert_eq!(
        nl.send_ipv6_route_request(
            RTM_NEWROUTE,
            K_ADD,
            &IPV6_2001_DB8_1,
            64,
            lo,
            RT_SCOPE_LINK,
            seq,
        ),
        0
    );

    let expected = expected_records(IFACE, &routes);

    let file = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    assert!(file >= 0, "open() failed: errno={}", -file);
    let file = file as usize;

    let mut got = [0u8; EXPECTED];
    let len = read_all(file, 4096, buffer, &mut got);
    assert!(
        len == EXPECTED && got == expected,
        "the records differ from the expected ones"
    );

    assert_eq!(syscall(LSEEK, &[file, 0, SEEK_SET]), 0);
    let len = read_all(file, 1, buffer, &mut got);
    assert!(
        len == EXPECTED && got == expected,
        "the records read one byte at a time differ from the expected ones"
    );

    assert_eq!(syscall(LSEEK, &[file, OFFSET, SEEK_SET]), OFFSET as isize);
    let len = read_all(file, 173, buffer, &mut got);
    assert!(
        len == EXPECTED - OFFSET && got[..len] == expected[OFFSET..],
        "the records from offset {OFFSET} differ from the expected ones"
    );

    let writable = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDWR, 0]);
    assert_eq!(writable, -EACCES, "open(O_RDWR) must fail with EACCES");

    syscall(CLOSE, &[file]);
    syscall(CLOSE, &[nl.fd as usize]);
}

/// `ProcNetRoute.OpenFileRetainsNamespaceAcrossUnshare`.
fn open_file_retains_namespace(m: &mut User, path: usize, buffer: UPtr<u8>) {
    let rc = syscall(UNSHARE, &[CLONE_NEWNET]);
    assert_eq!(rc, 0, "unshare(CLONE_NEWNET) failed: errno={}", -rc);

    let fd = open_route_socket(m);
    assert!(fd >= 0, "OpenRouteSocket() failed: errno={}", -fd);
    let mut nl = RouteSocket::new(m, fd);

    let lo = if_nametoindex(m, b"lo\0");
    assert_ne!(lo, 0, "if_nametoindex(\"lo\") failed");
    assert_eq!(nl.set_link_up(lo, true, 1), 0);

    let marker = RouteSpec::new(ipv4(198, 18, 77, 0), 24, lo, 0);
    assert_eq!(nl.send_route_request(RTM_NEWROUTE, K_ADD, marker, 2), 0);
    syscall(CLOSE, &[nl.fd as usize]);

    let old_file = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    assert!(old_file >= 0, "open() failed: errno={}", -old_file);
    let old_file = old_file as usize;
    let rc = syscall(UNSHARE, &[CLONE_NEWNET]);
    assert_eq!(rc, 0, "unshare(CLONE_NEWNET) failed: errno={}", -rc);
    let new_file = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    assert!(new_file >= 0, "open() failed: errno={}", -new_file);
    let new_file = new_file as usize;

    let line = expected_route(b"lo", marker);
    let mut got = [0u8; EXPECTED];
    let len = read_all(old_file, 256, buffer, &mut got);
    assert!(
        contains(&got[..len], &line),
        "the file does not show the route of its namespace"
    );
    let len = read_all(new_file, 256, buffer, &mut got);
    assert!(
        !contains(&got[..len], &line),
        "the file shows the route of another namespace"
    );

    syscall(CLOSE, &[new_file]);
    syscall(CLOSE, &[old_file]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let path = m.str(ROUTE_PATH);
    let buffer = m.room::<u8>(READ_BUFFER);
    main_table_records(&mut m, path, buffer);
    open_file_retains_namespace(&mut m, path, buffer);
    exit_group(0)
}
