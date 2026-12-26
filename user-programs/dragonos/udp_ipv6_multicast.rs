//! DragonOS, `udp_ipv6_multicast.cc`: the multicast options of an IPv6 socket.
//! `IPV6_MULTICAST_IF` and `IPV6_MULTICAST_ALL` round-trip through
//! `getsockopt`, an output interface that names no device is `ENODEV` and does
//! not commit, and any nonzero boolean reads as 1. `IPV6_JOIN_GROUP` and
//! `IPV6_LEAVE_GROUP` and the generic `MCAST_JOIN_GROUP` and
//! `MCAST_LEAVE_GROUP` share one membership per socket: a duplicate join is
//! `EADDRINUSE`, an unknown leave is `EADDRNOTAVAIL`, an unknown interface is
//! `ENODEV` on a join and `EADDRNOTAVAIL` on a drop, a unicast address is
//! `EINVAL`, and a request shorter than the structure is `EINVAL` without
//! reading beyond its first four bytes, even where it declares more. A request
//! whose structure ends before a guard page is accepted even when the declared
//! length reaches beyond it, while one whose structure crosses into it is
//! `EFAULT`. Sockets hold independent memberships, and the output interface is
//! not a membership.
//! From `udp_ipv6_multicast.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const IOCTL: usize = 16;
const SOCKET: usize = 41;
const SETSOCKOPT: usize = 54;
const GETSOCKOPT: usize = 55;

// Errors.
const EFAULT: isize = 14;
const ENODEV: isize = 19;
const EINVAL: isize = 22;
const EADDRINUSE: isize = 98;
const EADDRNOTAVAIL: isize = 99;

// Address families and socket types.
const AF_UNIX: usize = 1;
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const SOCK_DGRAM: usize = 2;
const SOCK_NONBLOCK: usize = 0x800;
const SOCK_CLOEXEC: usize = 0x8_0000;

// The socket options and the `ioctl` of the test.
const IPPROTO_IPV6: usize = 41;
const IPV6_MULTICAST_IF: usize = 17;
const IPV6_MULTICAST_ALL: usize = 29;
const IPV6_JOIN_GROUP: usize = 20;
const IPV6_LEAVE_GROUP: usize = 21;
const MCAST_JOIN_GROUP: usize = 42;
const MCAST_LEAVE_GROUP: usize = 45;
const SIOCGIFINDEX: usize = 0x8933;

// `mmap` and `mprotect`.
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;

// `struct ifreq`: `ifr_name` at 0, `ifr_ifindex` at 16; 40 bytes.
const IFREQ_SIZE: usize = 40;
const IFREQ_IFINDEX: usize = 16;
// `struct ipv6_mreq`: `ipv6mr_multiaddr` at 0, `ipv6mr_interface` at 16; 20
// bytes.
const IPV6_MREQ_SIZE: usize = 20;
const IPV6MR_INTERFACE: usize = 16;
// `struct group_req`: `gr_interface` at 0, `gr_group` at 8, a
// `struct sockaddr_storage` that the test fills in as a `sockaddr_in6`; 136
// bytes.
const GROUP_REQ_SIZE: usize = 136;
const GR_INTERFACE: usize = 0;
const GR_GROUP: usize = 8;
// `struct sockaddr_in6`: the family and the address.
const SIN6_FAMILY: usize = 0;
const SIN6_ADDR: usize = 8;

/// The page size, which `sysconf(_SC_PAGESIZE)` gives on both kernels.
const PAGE: usize = 4096;

/// The addresses of the test, as the C library's `inet_pton` reads them.
const FF02_1234: &[u8] = b"ff02::1234";
const LOOPBACK: &[u8] = b"::1";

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

/// `memcpy(dst, &src, len)`: `len` bytes of user memory.
fn copy_memory(dst: UPtr<u8>, src: UPtr<u8>, len: usize) {
    for i in 0..len {
        dst.at(i).store(src.at(i).load());
    }
}

/// The fixture of the test: the socket, and the index of `lo`.
struct Fixture {
    fd: usize,
    lo: u32,
}

impl Fixture {
    /// `SetUp`: `socket(AF_INET6, SOCK_DGRAM | SOCK_NONBLOCK, 0)`, then
    /// `if_nametoindex("lo")`.
    fn set_up(m: &mut User) -> Self {
        let fd = syscall(SOCKET, &[AF_INET6, SOCK_DGRAM | SOCK_NONBLOCK, 0]);
        assert!(
            fd >= 0,
            "socket(AF_INET6, SOCK_DGRAM | SOCK_NONBLOCK) failed: errno={}",
            -fd
        );
        let lo = if_nametoindex(m, b"lo\0");
        assert_ne!(lo, 0, "if_nametoindex(\"lo\") failed");
        Fixture {
            fd: fd as usize,
            lo,
        }
    }

    /// `Request(group)`: `ipv6_mreq req{}`, with the address that `inet_pton`
    /// gives `group` and `ipv6mr_interface` set to `lo`.
    fn request(&self, m: &mut User, group: &[u8]) -> UPtr<u8> {
        let req = m.room::<u8>(IPV6_MREQ_SIZE);
        req.put(&[0; IPV6_MREQ_SIZE]);
        assert_eq!(inet_pton(req, group), 1);
        req.field::<u32>(IPV6MR_INTERFACE).store(self.lo);
        req
    }

    /// `Set(opt, value)`.
    fn set(&self, m: &mut User, opt: usize, value: i32) -> isize {
        let at = m.value(value);
        syscall(SETSOCKOPT, &[self.fd, IPPROTO_IPV6, opt, at.0, 4])
    }

    /// `ExpectValue(opt, expected)`.
    fn expect_value(&self, m: &mut User, opt: usize, expected: i32) {
        // `int value = -99; socklen_t length = sizeof(value);`
        let value = m.value(-99i32);
        let length = m.value(4u32);
        let result = syscall(GETSOCKOPT, &[self.fd, IPPROTO_IPV6, opt, value.0, length.0]);
        assert_eq!(result, 0, "getsockopt failed: errno={}", -result);
        assert_eq!(length.load(), 4);
        assert_eq!(value.load(), expected);
    }

    /// `Membership(opt, req)`.
    fn membership(&self, opt: usize, req: UPtr<u8>) -> isize {
        syscall(
            SETSOCKOPT,
            &[self.fd, IPPROTO_IPV6, opt, req.0, IPV6_MREQ_SIZE],
        )
    }

    /// `TearDown`.
    fn tear_down(&self) {
        syscall(CLOSE, &[self.fd]);
    }
}

/// `mmap(nullptr, 2 * page, PROT_READ | PROT_WRITE, MAP_PRIVATE |
/// MAP_ANONYMOUS, -1, 0)`: two pages, the second of which the caller makes a
/// guard page.
fn two_pages() -> usize {
    let at = syscall(
        MMAP,
        &[
            0,
            PAGE * 2,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    );
    assert!(at >= 0, "mmap(nullptr, ..) failed: errno={}", -at);
    at as usize
}

/// `Ipv6Multicast.OutputInterfaceRoundTripAndReset`.
fn output_interface_round_trip_and_reset(m: &mut User, f: &Fixture) {
    f.expect_value(m, IPV6_MULTICAST_IF, 0);
    assert_eq!(f.set(m, IPV6_MULTICAST_IF, f.lo as i32), 0);
    f.expect_value(m, IPV6_MULTICAST_IF, f.lo as i32);
    assert_eq!(f.set(m, IPV6_MULTICAST_IF, 0), 0);
    f.expect_value(m, IPV6_MULTICAST_IF, 0);
}

/// `Ipv6Multicast.InvalidOutputInterfaceDoesNotCommit`.
fn invalid_output_interface_does_not_commit(m: &mut User, f: &Fixture) {
    assert_eq!(f.set(m, IPV6_MULTICAST_IF, f.lo as i32), 0);
    assert_eq!(f.set(m, IPV6_MULTICAST_IF, -1), -ENODEV);
    f.expect_value(m, IPV6_MULTICAST_IF, f.lo as i32);
}

/// `Ipv6Multicast.MulticastAllDefaultsAndBooleanValue`.
fn multicast_all_defaults_and_boolean_value(m: &mut User, f: &Fixture) {
    f.expect_value(m, IPV6_MULTICAST_ALL, 1);
    assert_eq!(f.set(m, IPV6_MULTICAST_ALL, 0), 0);
    f.expect_value(m, IPV6_MULTICAST_ALL, 0);
    assert_eq!(f.set(m, IPV6_MULTICAST_ALL, -1), 0);
    f.expect_value(m, IPV6_MULTICAST_ALL, 1);
}

/// `Ipv6Multicast.JoinDuplicateLeaveAndRejoin`.
fn join_duplicate_leave_and_rejoin(m: &mut User, f: &Fixture) {
    let req = f.request(m, FF02_1234);
    assert_eq!(f.membership(IPV6_JOIN_GROUP, req), 0);
    assert_eq!(f.membership(IPV6_JOIN_GROUP, req), -EADDRINUSE);
    assert_eq!(f.membership(IPV6_LEAVE_GROUP, req), 0);
    assert_eq!(f.membership(IPV6_LEAVE_GROUP, req), -EADDRNOTAVAIL);
    assert_eq!(f.membership(IPV6_JOIN_GROUP, req), 0);
}

/// `Ipv6Multicast.JoinZeroDetectsExistingGroupBeforeRouteLookup`.
fn join_zero_detects_existing_group_before_route_lookup(m: &mut User, f: &Fixture) {
    let req = f.request(m, FF02_1234);
    assert_eq!(f.membership(IPV6_JOIN_GROUP, req), 0);
    req.field::<u32>(IPV6MR_INTERFACE).store(0);
    assert_eq!(f.membership(IPV6_JOIN_GROUP, req), -EADDRINUSE);
    assert_eq!(f.membership(IPV6_LEAVE_GROUP, req), 0);
}

/// `Ipv6Multicast.DropUnknownInterfaceUsesMembershipNotDeviceLookup`.
fn drop_unknown_interface_uses_membership_not_device_lookup(m: &mut User, f: &Fixture) {
    let req = f.request(m, FF02_1234);
    req.field::<u32>(IPV6MR_INTERFACE).store(0x7fff_ffff);
    assert_eq!(f.membership(IPV6_JOIN_GROUP, req), -ENODEV);
    assert_eq!(f.membership(IPV6_LEAVE_GROUP, req), -EADDRNOTAVAIL);
}

/// `Ipv6Multicast.RejectUnicastBeforeDeviceLookup`.
fn reject_unicast_before_device_lookup(m: &mut User, f: &Fixture) {
    let req = f.request(m, LOOPBACK);
    req.field::<u32>(IPV6MR_INTERFACE).store(0x7fff_ffff);
    for opt in [IPV6_JOIN_GROUP, IPV6_LEAVE_GROUP] {
        assert_eq!(f.membership(opt, req), -EINVAL);
    }
}

/// `Ipv6Multicast.MembershipRequiresCompleteRequest`.
fn membership_requires_complete_request(m: &mut User, f: &Fixture) {
    let req = f.request(m, FF02_1234);
    for opt in [IPV6_JOIN_GROUP, IPV6_LEAVE_GROUP] {
        for length in [0usize, 4, 16, 19] {
            assert_eq!(
                syscall(SETSOCKOPT, &[f.fd, IPPROTO_IPV6, opt, req.0, length]),
                -EINVAL
            );
        }
    }
}

/// `Ipv6Multicast.SocketsHoldIndependentMemberships`.
fn sockets_hold_independent_memberships(m: &mut User, f: &Fixture) {
    let req = f.request(m, FF02_1234);
    assert_eq!(f.membership(IPV6_JOIN_GROUP, req), 0);
    let other = syscall(SOCKET, &[AF_INET6, SOCK_DGRAM, 0]);
    assert!(
        other >= 0,
        "socket(AF_INET6, SOCK_DGRAM) failed: errno={}",
        -other
    );
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                other as usize,
                IPPROTO_IPV6,
                IPV6_JOIN_GROUP,
                req.0,
                IPV6_MREQ_SIZE
            ]
        ),
        0
    );
    syscall(CLOSE, &[other as usize]);
    assert_eq!(f.membership(IPV6_LEAVE_GROUP, req), 0);
}

/// `Ipv6Multicast.GenericGroupRequestSharesMembership`.
fn generic_group_request_shares_membership(m: &mut User, f: &Fixture) {
    // `group_req req{}`, with the group in `gr_group`.
    let generic = m.room::<u8>(GROUP_REQ_SIZE);
    generic.put(&[0; GROUP_REQ_SIZE]);
    generic.field::<u32>(GR_INTERFACE).store(f.lo);
    generic
        .field::<u16>(GR_GROUP + SIN6_FAMILY)
        .store(AF_INET6 as u16);
    assert_eq!(inet_pton(generic.at(GR_GROUP + SIN6_ADDR), FF02_1234), 1);
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                f.fd,
                IPPROTO_IPV6,
                MCAST_JOIN_GROUP,
                generic.0,
                GROUP_REQ_SIZE
            ]
        ),
        0
    );
    let req = f.request(m, FF02_1234);
    assert_eq!(f.membership(IPV6_JOIN_GROUP, req), -EADDRINUSE);
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                f.fd,
                IPPROTO_IPV6,
                MCAST_LEAVE_GROUP,
                generic.0,
                GROUP_REQ_SIZE
            ]
        ),
        0
    );
}

/// `Ipv6Multicast.GenericGroupRequestRejectsWrongFamily`.
fn generic_group_request_rejects_wrong_family(m: &mut User, f: &Fixture) {
    let generic = m.room::<u8>(GROUP_REQ_SIZE);
    generic.put(&[0; GROUP_REQ_SIZE]);
    generic.field::<u32>(GR_INTERFACE).store(f.lo);
    generic
        .field::<u16>(GR_GROUP + SIN6_FAMILY)
        .store(AF_INET as u16);
    for opt in [MCAST_JOIN_GROUP, MCAST_LEAVE_GROUP] {
        assert_eq!(
            syscall(
                SETSOCKOPT,
                &[f.fd, IPPROTO_IPV6, opt, generic.0, GROUP_REQ_SIZE]
            ),
            -EADDRNOTAVAIL
        );
    }
}

/// `Ipv6Multicast.ShortRequestsDoNotReadBeyondScalarPrefix`.
fn short_requests_do_not_read_beyond_scalar_prefix(_m: &mut User, f: &Fixture) {
    let mapping = two_pages();
    let boundary = mapping + PAGE;
    assert_eq!(syscall(MPROTECT, &[boundary, PAGE, PROT_NONE]), 0);
    // `memset(boundary - 4, 0, 4)`.
    UPtr::<u8>::new(boundary - 4).put(&[0u8; 4]);
    for opt in [
        IPV6_JOIN_GROUP,
        IPV6_LEAVE_GROUP,
        MCAST_JOIN_GROUP,
        MCAST_LEAVE_GROUP,
    ] {
        let short_length = if opt == IPV6_JOIN_GROUP || opt == IPV6_LEAVE_GROUP {
            19
        } else {
            135
        };
        assert_eq!(
            syscall(
                SETSOCKOPT,
                &[f.fd, IPPROTO_IPV6, opt, boundary - 4, short_length]
            ),
            -EINVAL
        );
        assert_eq!(
            syscall(SETSOCKOPT, &[f.fd, IPPROTO_IPV6, opt, boundary, 3]),
            -EINVAL
        );
    }
    assert_eq!(syscall(MUNMAP, &[mapping, PAGE * 2]), 0);
}

/// `Ipv6Multicast.CompleteRequestIsProtectedAndDoesNotReadLongTail`.
fn complete_request_is_protected_and_does_not_read_long_tail(m: &mut User, f: &Fixture) {
    let mapping = two_pages();
    let boundary = mapping + PAGE;
    assert_eq!(syscall(MPROTECT, &[boundary, PAGE, PROT_NONE]), 0);
    let req = f.request(m, FF02_1234);
    // `memcpy(boundary - sizeof(req), &req, sizeof(req))`.
    let at = UPtr::<u8>::new(boundary - IPV6_MREQ_SIZE);
    copy_memory(at, req, IPV6_MREQ_SIZE);
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[f.fd, IPPROTO_IPV6, IPV6_JOIN_GROUP, at.0, PAGE]
        ),
        0
    );
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                f.fd,
                IPPROTO_IPV6,
                IPV6_LEAVE_GROUP,
                boundary - 4,
                IPV6_MREQ_SIZE
            ]
        ),
        -EFAULT
    );
    // `group_req generic{}`, with the same address in `gr_group`.
    let generic = m.room::<u8>(GROUP_REQ_SIZE);
    generic.put(&[0; GROUP_REQ_SIZE]);
    generic.field::<u32>(GR_INTERFACE).store(f.lo);
    generic
        .field::<u16>(GR_GROUP + SIN6_FAMILY)
        .store(AF_INET6 as u16);
    // `addr->sin6_addr = req.ipv6mr_multiaddr`.
    copy_memory(generic.at(GR_GROUP + SIN6_ADDR), req, 16);
    assert_eq!(f.membership(IPV6_LEAVE_GROUP, req), 0);
    // `memcpy(boundary - sizeof(generic), &generic, sizeof(generic))`.
    let at = UPtr::<u8>::new(boundary - GROUP_REQ_SIZE);
    copy_memory(at, generic, GROUP_REQ_SIZE);
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[f.fd, IPPROTO_IPV6, MCAST_JOIN_GROUP, at.0, PAGE]
        ),
        0
    );
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                f.fd,
                IPPROTO_IPV6,
                MCAST_LEAVE_GROUP,
                boundary - 4,
                GROUP_REQ_SIZE
            ]
        ),
        -EFAULT
    );
    assert_eq!(syscall(MUNMAP, &[mapping, PAGE * 2]), 0);
}

/// `Ipv6Multicast.OutputInterfaceIsSendOnlyNotMembership`.
fn output_interface_is_send_only_not_membership(m: &mut User, f: &Fixture) {
    let req = f.request(m, FF02_1234);
    assert_eq!(f.set(m, IPV6_MULTICAST_IF, f.lo as i32), 0);
    assert_eq!(f.membership(IPV6_LEAVE_GROUP, req), -EADDRNOTAVAIL);
}

/// `Ipv6Multicast.NullScalarAndShortMembershipFollowLinuxOrdering`.
fn null_scalar_and_short_membership_follow_linux_ordering(m: &mut User, f: &Fixture) {
    for opt in [IPV6_MULTICAST_IF, IPV6_MULTICAST_ALL] {
        assert_eq!(syscall(SETSOCKOPT, &[f.fd, IPPROTO_IPV6, opt, 0, 4]), 0);
        f.expect_value(m, opt, 0);
    }
    for opt in [
        IPV6_JOIN_GROUP,
        IPV6_LEAVE_GROUP,
        MCAST_JOIN_GROUP,
        MCAST_LEAVE_GROUP,
    ] {
        assert_eq!(
            syscall(SETSOCKOPT, &[f.fd, IPPROTO_IPV6, opt, 0, 4]),
            -EINVAL
        );
    }
}

/// The tests of `Ipv6Multicast`, in the order in which gtest runs them.
const TESTS: [fn(&mut User, &Fixture); 15] = [
    output_interface_round_trip_and_reset,
    invalid_output_interface_does_not_commit,
    multicast_all_defaults_and_boolean_value,
    join_duplicate_leave_and_rejoin,
    join_zero_detects_existing_group_before_route_lookup,
    drop_unknown_interface_uses_membership_not_device_lookup,
    reject_unicast_before_device_lookup,
    membership_requires_complete_request,
    sockets_hold_independent_memberships,
    generic_group_request_shares_membership,
    generic_group_request_rejects_wrong_family,
    short_requests_do_not_read_beyond_scalar_prefix,
    complete_request_is_protected_and_does_not_read_long_tail,
    output_interface_is_send_only_not_membership,
    null_scalar_and_short_membership_follow_linux_ordering,
];

pub fn main() {
    let mut m = User::new(0x8000);
    for test in TESTS {
        // `SetUp`, the test, and `TearDown`.
        let fixture = Fixture::set_up(&mut m);
        test(&mut m, &fixture);
        fixture.tear_down();
    }
    exit_group(0)
}
