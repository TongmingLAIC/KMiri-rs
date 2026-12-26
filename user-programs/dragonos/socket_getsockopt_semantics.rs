//! DragonOS, `socket_getsockopt_semantics.cc`: `getsockopt` copies only the
//! bytes that the caller asks for, of an `int`, of a `struct linger` and of the
//! name of `SO_BINDTODEVICE`, which needs a buffer of `IFNAMSIZ` bytes once the
//! socket is bound; the `int` options of IPv4 keep their one-byte special case
//! and those of IPv6 do not; `SO_SNDBUF` and `SO_RCVBUF` clamp to 425984; and
//! `IPV6_CHECKSUM` on a raw IPv6 socket refuses a value that is shorter than an
//! `int` before it copies, so that a pointer that it cannot read is `EFAULT`
//! only when the length is right, and a refused `setsockopt` keeps the offset.
//! From `socket_getsockopt_semantics.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const SOCKET: usize = 41;
const SOCKETPAIR: usize = 53;
const SETSOCKOPT: usize = 54;
const GETSOCKOPT: usize = 55;
const PIPE2: usize = 293;

// Errors.
const EFAULT: isize = 14;
const EBADF: isize = 9;
const EINVAL: isize = 22;
const ENOTSOCK: isize = 88;

// Address families, socket types and protocols.
const AF_UNIX: usize = 1;
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const SOCK_STREAM: usize = 1;
const SOCK_DGRAM: usize = 2;
const SOCK_RAW: usize = 3;
const IPPROTO_IP: usize = 0;
const IPPROTO_ICMP: usize = 1;
const IPPROTO_UDP: usize = 17;
const IPPROTO_IPV6: usize = 41;
const SOL_SOCKET: usize = 1;

// The socket options of the test.
const SO_TYPE: usize = 3;
const SO_SNDBUF: usize = 7;
const SO_RCVBUF: usize = 8;
const SO_LINGER: usize = 13;
const SO_BINDTODEVICE: usize = 25;
const SO_ACCEPTCONN: usize = 30;
const SO_DOMAIN: usize = 39;
const SO_PROTOCOL: usize = 38;
const IP_MULTICAST_IF: usize = 32;
const IP_MULTICAST_TTL: usize = 33;
const IPV6_CHECKSUM: usize = 7;
const IPV6_RECVTCLASS: usize = 66;

/// `sizeof(int)`.
const INT_SIZE: usize = 4;
/// `IFNAMSIZ`.
const IFNAMSIZ: usize = 16;
/// `struct linger`: `l_onoff` at 0, `l_linger` at 4.
const LINGER_SIZE: usize = 8;
const LINGER_ONOFF: usize = 0;
const LINGER_LINGER: usize = 4;
/// `sysconf(_SC_PAGESIZE)`: 4096, which the C library has without a system
/// call.
const PAGE_SIZE: usize = 4096;
/// `mmap`, `mprotect` and `munmap`.
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;
/// What `SO_SNDBUF` and `SO_RCVBUF` report at their default maximum: twice
/// 212992.
const BUFFER_MAX: i32 = 425984;
/// The `int` `-1` of `setsockopt(-1, ..)`, which the C library passes
/// zero-extended.
const BAD_FD: usize = u32::MAX as usize;

/// `ExpectIntOptionPrefix`: `getsockopt` with a request of `request_len` bytes
/// of a four-byte buffer of `0xaa`; the first bytes are `expected` and the rest
/// are untouched.
fn expect_int_option_prefix(
    m: &mut User,
    fd: isize,
    level: usize,
    optname: usize,
    expected: i32,
    request_len: u32,
) {
    // `unsigned char value[sizeof(int)] = {0xaa, 0xaa, 0xaa, 0xaa}`.
    let value = m.room::<u8>(INT_SIZE);
    value.put(&[0xaa; INT_SIZE]);
    let expected_bytes = expected.to_le_bytes();

    let len = m.value(request_len);
    let result = syscall(GETSOCKOPT, &[fd as usize, level, optname, value.0, len.0]);
    assert_eq!(
        result, 0,
        "getsockopt({level}, {optname}) failed: errno={}",
        -result
    );
    assert_eq!(len.load(), request_len);

    for i in 0..request_len as usize {
        assert_eq!(value.at(i).load(), expected_bytes[i], "byte {i}");
    }
    for i in request_len as usize..INT_SIZE {
        assert_eq!(value.at(i).load(), 0xaa, "byte {i} should remain untouched");
    }
}

/// `struct linger` as the bytes that `memcpy` makes of it.
fn linger_bytes(onoff: i32, seconds: i32) -> [u8; LINGER_SIZE] {
    let mut bytes = [0u8; LINGER_SIZE];
    bytes[LINGER_ONOFF..LINGER_ONOFF + INT_SIZE].copy_from_slice(&onoff.to_le_bytes());
    bytes[LINGER_LINGER..LINGER_LINGER + INT_SIZE].copy_from_slice(&seconds.to_le_bytes());
    bytes
}

/// `ExpectLingerPrefix`: `getsockopt(SO_LINGER, ..)` with a request of
/// `request_len` bytes of an eight-byte buffer of `0xaa`; the first bytes are
/// `expected` and the rest are untouched.
fn expect_linger_prefix(m: &mut User, fd: isize, expected: [u8; LINGER_SIZE], request_len: u32) {
    let value = m.room::<u8>(LINGER_SIZE);
    value.put(&[0xaa; LINGER_SIZE]);

    let len = m.value(request_len);
    let result = syscall(
        GETSOCKOPT,
        &[fd as usize, SOL_SOCKET, SO_LINGER, value.0, len.0],
    );
    assert_eq!(result, 0, "getsockopt(SO_LINGER) failed: errno={}", -result);
    assert_eq!(len.load(), request_len);

    for i in 0..request_len as usize {
        assert_eq!(value.at(i).load(), expected[i], "byte {i}");
    }
    for i in request_len as usize..LINGER_SIZE {
        assert_eq!(value.at(i).load(), 0xaa, "byte {i} should remain untouched");
    }
}

/// `SocketGetsockoptSemantics.IpMulticastIfReturnsRequestedInAddrPrefix`.
fn ip_multicast_if_returns_requested_in_addr_prefix(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    assert!(fd >= 0, "socket(AF_INET, SOCK_DGRAM) failed: errno={}", -fd);

    // `unsigned char value[4] = {0xaa, 0xaa, 0xaa, 0xaa}`.
    let value = m.room::<u8>(INT_SIZE);
    value.put(&[0xaa; INT_SIZE]);
    // `socklen_t len = 2`.
    let len = m.value(2u32);
    let result = syscall(
        GETSOCKOPT,
        &[fd as usize, IPPROTO_IP, IP_MULTICAST_IF, value.0, len.0],
    );
    assert_eq!(
        result, 0,
        "getsockopt(IP_MULTICAST_IF) failed: errno={}",
        -result
    );

    assert_eq!(len.load(), 2);
    assert_eq!(value.at(0).load(), 0);
    assert_eq!(value.at(1).load(), 0);
    assert_eq!(value.at(2).load(), 0xaa);
    assert_eq!(value.at(3).load(), 0xaa);

    // `~FdGuard`.
    syscall(CLOSE, &[fd as usize]);
}

/// `SocketGetsockoptSemantics.BindToDeviceRequiresIfnameSizedBufferWhenBound`.
fn bind_to_device_requires_ifname_sized_buffer_when_bound(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_INET, SOCK_RAW, IPPROTO_ICMP]);
    assert!(
        fd >= 0,
        "socket(AF_INET, SOCK_RAW, IPPROTO_ICMP) failed: errno={}",
        -fd
    );

    // `const char device[] = "lo"`, with its 0.
    let device = m.str("lo");
    let set = syscall(
        SETSOCKOPT,
        &[fd as usize, SOL_SOCKET, SO_BINDTODEVICE, device, 3],
    );
    assert_eq!(set, 0, "setsockopt(SO_BINDTODEVICE) failed: errno={}", -set);

    // `char small[IFNAMSIZ - 1] = {}`.
    let small = m.room::<u8>(IFNAMSIZ - 1);
    small.put(&[0; IFNAMSIZ - 1]);
    let small_len = m.value((IFNAMSIZ - 1) as u32);
    assert_eq!(
        syscall(
            GETSOCKOPT,
            &[
                fd as usize,
                SOL_SOCKET,
                SO_BINDTODEVICE,
                small.0,
                small_len.0
            ]
        ),
        -EINVAL
    );
    assert_eq!(small_len.load(), (IFNAMSIZ - 1) as u32);

    // `char full[IFNAMSIZ] = {}`.
    let full = m.room::<u8>(IFNAMSIZ);
    full.put(&[0; IFNAMSIZ]);
    let full_len = m.value(IFNAMSIZ as u32);
    let result = syscall(
        GETSOCKOPT,
        &[fd as usize, SOL_SOCKET, SO_BINDTODEVICE, full.0, full_len.0],
    );
    assert_eq!(
        result, 0,
        "getsockopt(SO_BINDTODEVICE) failed: errno={}",
        -result
    );
    // `EXPECT_STREQ(full, device)`: the C string at `full` is "lo".
    let mut name = [0u8; 3];
    full.get(&mut name);
    assert_eq!(&name, b"lo\0");
    assert_eq!(full_len.load(), 3);

    // `~FdGuard`.
    syscall(CLOSE, &[fd as usize]);
}

/// `SocketGetsockoptSemantics.UnixDatagramScalarOptionsAllowShortBuffers`.
fn unix_datagram_scalar_options_allow_short_buffers(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_UNIX, SOCK_DGRAM, 0]);
    assert!(fd >= 0, "socket(AF_UNIX, SOCK_DGRAM) failed: errno={}", -fd);

    expect_int_option_prefix(m, fd, SOL_SOCKET, SO_TYPE, SOCK_DGRAM as i32, 1);
    expect_int_option_prefix(m, fd, SOL_SOCKET, SO_DOMAIN, AF_UNIX as i32, 2);
    expect_int_option_prefix(m, fd, SOL_SOCKET, SO_PROTOCOL, 0, 2);

    // `~FdGuard`.
    syscall(CLOSE, &[fd as usize]);
}

/// `SocketGetsockoptSemantics.UnixStreamScalarOptionsAllowShortBuffers`.
fn unix_stream_scalar_options_allow_short_buffers(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_UNIX, SOCK_STREAM, 0]);
    assert!(
        fd >= 0,
        "socket(AF_UNIX, SOCK_STREAM) failed: errno={}",
        -fd
    );

    expect_int_option_prefix(m, fd, SOL_SOCKET, SO_TYPE, SOCK_STREAM as i32, 1);
    expect_int_option_prefix(m, fd, SOL_SOCKET, SO_DOMAIN, AF_UNIX as i32, 2);
    expect_int_option_prefix(m, fd, SOL_SOCKET, SO_PROTOCOL, 0, 2);
    expect_int_option_prefix(m, fd, SOL_SOCKET, SO_ACCEPTCONN, 0, 1);

    // `~FdGuard`.
    syscall(CLOSE, &[fd as usize]);
}

/// `SocketGetsockoptSemantics.UnixStreamSndbufClampsToLinuxDefaultMax`.
fn unix_stream_sndbuf_clamps_to_linux_default_max(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_UNIX, SOCK_STREAM, 0]);
    assert!(
        fd >= 0,
        "socket(AF_UNIX, SOCK_STREAM) failed: errno={}",
        -fd
    );

    // `const int requested = INT_MAX`.
    let requested = m.value(i32::MAX);
    let set = syscall(
        SETSOCKOPT,
        &[fd as usize, SOL_SOCKET, SO_SNDBUF, requested.0, INT_SIZE],
    );
    assert_eq!(set, 0, "setsockopt(SO_SNDBUF) failed: errno={}", -set);

    // `int actual = 0`, `socklen_t len = sizeof(actual)`.
    let actual = m.value(0i32);
    let len = m.value(INT_SIZE as u32);
    let result = syscall(
        GETSOCKOPT,
        &[fd as usize, SOL_SOCKET, SO_SNDBUF, actual.0, len.0],
    );
    assert_eq!(result, 0, "getsockopt(SO_SNDBUF) failed: errno={}", -result);
    assert_eq!(len.load(), INT_SIZE as u32);
    assert_eq!(actual.load(), BUFFER_MAX);

    // `~FdGuard`.
    syscall(CLOSE, &[fd as usize]);
}

/// `SocketGetsockoptSemantics.ConnectedUnixStreamBuffersClampToLinuxDefaultMax`.
fn connected_unix_stream_buffers_clamp_to_linux_default_max(m: &mut User) {
    // `int sv[2] = {-1, -1}`.
    let sv = m.room::<i32>(2);
    sv.at(0).store(-1);
    sv.at(1).store(-1);
    let made = syscall(SOCKETPAIR, &[AF_UNIX, SOCK_STREAM, 0, sv.0]);
    assert_eq!(
        made, 0,
        "socketpair(AF_UNIX, SOCK_STREAM) failed: errno={}",
        -made
    );
    let first = sv.at(0).load() as isize;
    let second = sv.at(1).load() as isize;

    // `const int requested = INT_MAX`.
    let requested = m.value(i32::MAX);
    let set = syscall(
        SETSOCKOPT,
        &[first as usize, SOL_SOCKET, SO_SNDBUF, requested.0, INT_SIZE],
    );
    assert_eq!(set, 0, "setsockopt(SO_SNDBUF) failed: errno={}", -set);
    let set = syscall(
        SETSOCKOPT,
        &[first as usize, SOL_SOCKET, SO_RCVBUF, requested.0, INT_SIZE],
    );
    assert_eq!(set, 0, "setsockopt(SO_RCVBUF) failed: errno={}", -set);

    // `int actual = 0`, `socklen_t len = sizeof(actual)`.
    let actual = m.value(0i32);
    let len = m.value(INT_SIZE as u32);
    let result = syscall(
        GETSOCKOPT,
        &[first as usize, SOL_SOCKET, SO_SNDBUF, actual.0, len.0],
    );
    assert_eq!(result, 0, "getsockopt(SO_SNDBUF) failed: errno={}", -result);
    assert_eq!(len.load(), INT_SIZE as u32);
    assert_eq!(actual.load(), BUFFER_MAX);

    // `actual = 0`, `len = sizeof(actual)`.
    let actual = m.value(0i32);
    let len = m.value(INT_SIZE as u32);
    let result = syscall(
        GETSOCKOPT,
        &[first as usize, SOL_SOCKET, SO_RCVBUF, actual.0, len.0],
    );
    assert_eq!(result, 0, "getsockopt(SO_RCVBUF) failed: errno={}", -result);
    assert_eq!(len.load(), INT_SIZE as u32);
    assert_eq!(actual.load(), BUFFER_MAX);

    // `~FdGuard second`, then `~FdGuard first`.
    syscall(CLOSE, &[second as usize]);
    syscall(CLOSE, &[first as usize]);
}

/// `SocketGetsockoptSemantics.UnixStreamLingerAllowsShortBuffers`.
fn unix_stream_linger_allows_short_buffers(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_UNIX, SOCK_STREAM, 0]);
    assert!(
        fd >= 0,
        "socket(AF_UNIX, SOCK_STREAM) failed: errno={}",
        -fd
    );

    // `struct linger expected = {}` with `l_onoff = 1` and `l_linger = 7`.
    let expected = linger_bytes(1, 7);
    let expected_value = m.bytes(&expected);
    let set = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_SOCKET,
            SO_LINGER,
            expected_value.0,
            LINGER_SIZE,
        ],
    );
    assert_eq!(set, 0, "setsockopt(SO_LINGER) failed: errno={}", -set);

    expect_linger_prefix(m, fd, expected, 1);
    expect_linger_prefix(m, fd, expected, LINGER_SIZE as u32 - 1);

    // `struct linger full = {}`.
    let full = m.room::<u8>(LINGER_SIZE);
    full.put(&[0; LINGER_SIZE]);
    let full_len = m.value(LINGER_SIZE as u32);
    let result = syscall(
        GETSOCKOPT,
        &[fd as usize, SOL_SOCKET, SO_LINGER, full.0, full_len.0],
    );
    assert_eq!(result, 0, "getsockopt(SO_LINGER) failed: errno={}", -result);
    assert_eq!(full_len.load(), LINGER_SIZE as u32);
    assert_eq!(full.field::<i32>(LINGER_ONOFF).load(), 1);
    assert_eq!(full.field::<i32>(LINGER_LINGER).load(), 7);

    // `~FdGuard`.
    syscall(CLOSE, &[fd as usize]);
}

/// `SocketGetsockoptSemantics.Ipv6IntOptionsUseGenericPrefixCopy`.
fn ipv6_int_options_use_generic_prefix_copy(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_INET6, SOCK_DGRAM, 0]);
    assert!(
        fd >= 0,
        "socket(AF_INET6, SOCK_DGRAM) failed: errno={}",
        -fd
    );

    // `int enabled = 1`.
    let enabled = m.value(1i32);
    let set = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            IPPROTO_IPV6,
            IPV6_RECVTCLASS,
            enabled.0,
            INT_SIZE,
        ],
    );
    assert_eq!(set, 0, "setsockopt(IPV6_RECVTCLASS) failed: errno={}", -set);

    expect_int_option_prefix(m, fd, IPPROTO_IPV6, IPV6_RECVTCLASS, 1, 2);
    expect_int_option_prefix(m, fd, IPPROTO_IPV6, IPV6_RECVTCLASS, 1, 3);

    // `~FdGuard`.
    syscall(CLOSE, &[fd as usize]);
}

/// `SocketGetsockoptSemantics.Ipv4IntOptionsKeepOneByteShortBufferSpecialCase`.
fn ipv4_int_options_keep_one_byte_short_buffer_special_case(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    assert!(fd >= 0, "socket(AF_INET, SOCK_DGRAM) failed: errno={}", -fd);

    // `int ttl = 42`.
    let ttl = 42i32;
    let ttl_value = m.value(ttl);
    let set = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            IPPROTO_IP,
            IP_MULTICAST_TTL,
            ttl_value.0,
            INT_SIZE,
        ],
    );
    assert_eq!(
        set, 0,
        "setsockopt(IP_MULTICAST_TTL) failed: errno={}",
        -set
    );

    // `unsigned char value[2] = {0xaa, 0xaa}`.
    let value = m.room::<u8>(2);
    value.put(&[0xaa; 2]);
    let len = m.value(2u32);
    let result = syscall(
        GETSOCKOPT,
        &[fd as usize, IPPROTO_IP, IP_MULTICAST_TTL, value.0, len.0],
    );
    assert_eq!(
        result, 0,
        "getsockopt(IP_MULTICAST_TTL) failed: errno={}",
        -result
    );
    assert_eq!(len.load(), 1);
    assert_eq!(value.at(0).load(), ttl as u8);
    assert_eq!(value.at(1).load(), 0xaa);

    // `~FdGuard`.
    syscall(CLOSE, &[fd as usize]);
}

/// `SocketGetsockoptSemantics.RawIpv6ChecksumRejectsShortValuesBeforeCopying`.
fn raw_ipv6_checksum_rejects_short_values_before_copying(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_INET6, SOCK_RAW, IPPROTO_UDP]);
    assert!(
        fd >= 0,
        "socket(AF_INET6, SOCK_RAW, IPPROTO_UDP) failed: errno={}",
        -fd
    );

    // `const int configured_offset = 2`.
    let configured_offset = m.value(2i32);
    let set = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            IPPROTO_IPV6,
            IPV6_CHECKSUM,
            configured_offset.0,
            INT_SIZE,
        ],
    );
    assert_eq!(set, 0, "setsockopt(IPV6_CHECKSUM) failed: errno={}", -set);

    // `const int alternate_offset = 4`.
    let alternate_offset = m.value(4i32);
    for len in 0..INT_SIZE as u32 {
        assert_eq!(
            syscall(
                SETSOCKOPT,
                &[
                    fd as usize,
                    IPPROTO_IPV6,
                    IPV6_CHECKSUM,
                    alternate_offset.0,
                    len as usize
                ]
            ),
            -EINVAL,
            "optlen={len}"
        );
    }

    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[fd as usize, IPPROTO_IPV6, IPV6_CHECKSUM, 0, 1]
        ),
        -EINVAL
    );

    // `sysconf(_SC_PAGESIZE)`, which makes no system call: the page size is
    // 4096 on both kernels.
    assert!(PAGE_SIZE > 0);
    // `mmap(nullptr, page_size * 2, ..)`; `ASSERT_NE(mapping, MAP_FAILED)` is
    // `ok(..)`, which panics on any `-errno`, `MAP_FAILED` included.
    let mapping = ok(syscall(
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
    let second_page = UPtr::<u8>::new(mapping + PAGE_SIZE);
    let protected = syscall(MPROTECT, &[second_page.0, PAGE_SIZE, PROT_NONE]);
    assert_eq!(protected, 0, "mprotect failed: errno={}", -protected);

    // `std::memcpy(three_accessible_bytes, &alternate_offset, 3)`.
    let three_accessible_bytes = UPtr::<u8>::new(second_page.0 - 3);
    three_accessible_bytes.put(&alternate_offset.load().to_le_bytes()[..3]);

    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[fd as usize, IPPROTO_IPV6, IPV6_CHECKSUM, second_page.0, 3]
        ),
        -EINVAL
    );
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                fd as usize,
                IPPROTO_IPV6,
                IPV6_CHECKSUM,
                three_accessible_bytes.0,
                3
            ]
        ),
        -EINVAL
    );
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                fd as usize,
                IPPROTO_IPV6,
                IPV6_CHECKSUM,
                three_accessible_bytes.0,
                INT_SIZE
            ]
        ),
        -EFAULT
    );
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[fd as usize, IPPROTO_IPV6, IPV6_CHECKSUM, 0, INT_SIZE]
        ),
        -EFAULT
    );

    // `int actual = -1`, `socklen_t actual_len = sizeof(actual)`.
    let actual = m.value(-1i32);
    let actual_len = m.value(INT_SIZE as u32);
    let result = syscall(
        GETSOCKOPT,
        &[
            fd as usize,
            IPPROTO_IPV6,
            IPV6_CHECKSUM,
            actual.0,
            actual_len.0,
        ],
    );
    assert_eq!(
        result, 0,
        "getsockopt(IPV6_CHECKSUM) failed: errno={}",
        -result
    );
    assert_eq!(actual_len.load(), INT_SIZE as u32);
    assert_eq!(actual.load(), 2);

    // `std::memcpy(four_accessible_bytes, &alternate_offset,
    // sizeof(alternate_offset))`.
    let four_accessible_bytes = UPtr::<u8>::new(second_page.0 - INT_SIZE);
    four_accessible_bytes.put(&alternate_offset.load().to_le_bytes());
    let set = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            IPPROTO_IPV6,
            IPV6_CHECKSUM,
            four_accessible_bytes.0,
            INT_SIZE * 2,
        ],
    );
    assert_eq!(
        set, 0,
        "setsockopt(IPV6_CHECKSUM, oversized optlen) failed: errno={}",
        -set
    );

    // `actual = -1`, `actual_len = sizeof(actual)`.
    let actual = m.value(-1i32);
    let actual_len = m.value(INT_SIZE as u32);
    let result = syscall(
        GETSOCKOPT,
        &[
            fd as usize,
            IPPROTO_IPV6,
            IPV6_CHECKSUM,
            actual.0,
            actual_len.0,
        ],
    );
    assert_eq!(
        result, 0,
        "getsockopt(IPV6_CHECKSUM) failed: errno={}",
        -result
    );
    assert_eq!(actual_len.load(), INT_SIZE as u32);
    assert_eq!(actual.load(), 4);

    // `~MappingGuard`, then `~FdGuard`.
    assert_eq!(syscall(MUNMAP, &[mapping, PAGE_SIZE * 2]), 0);
    syscall(CLOSE, &[fd as usize]);
}

/// `SocketGetsockoptSemantics.RawIpv6ChecksumPreservesStateAndErrorOrdering`.
fn raw_ipv6_checksum_preserves_state_and_error_ordering(m: &mut User) {
    // `int checksum_offset = 2`.
    let checksum_offset = m.value(2i32);

    assert_eq!(
        syscall(SETSOCKOPT, &[BAD_FD, IPPROTO_IPV6, IPV6_CHECKSUM, 0, 1]),
        -EBADF
    );

    // `int pipe_fds[2] = {-1, -1}` and `pipe(pipe_fds)`, which the C library
    // makes as `pipe2(fds, 0)`.
    let pipe_fds = m.room::<i32>(2);
    pipe_fds.at(0).store(-1);
    pipe_fds.at(1).store(-1);
    let piped = syscall(PIPE2, &[pipe_fds.0, 0]);
    assert_eq!(piped, 0, "pipe failed: errno={}", -piped);
    let pipe_read = pipe_fds.at(0).load() as isize;
    let pipe_write = pipe_fds.at(1).load() as isize;
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[pipe_read as usize, IPPROTO_IPV6, IPV6_CHECKSUM, 0, 1]
        ),
        -ENOTSOCK
    );

    let fd = syscall(SOCKET, &[AF_INET6, SOCK_RAW, IPPROTO_UDP]);
    assert!(
        fd >= 0,
        "socket(AF_INET6, SOCK_RAW, IPPROTO_UDP) failed: errno={}",
        -fd
    );
    let set = syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            IPPROTO_IPV6,
            IPV6_CHECKSUM,
            checksum_offset.0,
            INT_SIZE,
        ],
    );
    assert_eq!(set, 0, "setsockopt(IPV6_CHECKSUM) failed: errno={}", -set);

    // `int actual = -1`, `socklen_t actual_len = sizeof(actual)`.
    let actual = m.value(-1i32);
    let actual_len = m.value(INT_SIZE as u32);
    let result = syscall(
        GETSOCKOPT,
        &[
            fd as usize,
            IPPROTO_IPV6,
            IPV6_CHECKSUM,
            actual.0,
            actual_len.0,
        ],
    );
    assert_eq!(
        result, 0,
        "getsockopt(IPV6_CHECKSUM) failed: errno={}",
        -result
    );
    assert_eq!(actual_len.load(), INT_SIZE as u32);
    assert_eq!(actual.load(), 2);

    // `const int odd_offset = 3`.
    let odd_offset = m.value(3i32);
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                fd as usize,
                IPPROTO_IPV6,
                IPV6_CHECKSUM,
                odd_offset.0,
                INT_SIZE
            ]
        ),
        -EINVAL
    );

    // `actual = -1`, `actual_len = sizeof(actual)`.
    let actual = m.value(-1i32);
    let actual_len = m.value(INT_SIZE as u32);
    let result = syscall(
        GETSOCKOPT,
        &[
            fd as usize,
            IPPROTO_IPV6,
            IPV6_CHECKSUM,
            actual.0,
            actual_len.0,
        ],
    );
    assert_eq!(
        result, 0,
        "getsockopt(IPV6_CHECKSUM) failed: errno={}",
        -result
    );
    assert_eq!(actual_len.load(), INT_SIZE as u32);
    assert_eq!(actual.load(), 2);

    // `~FdGuard fd`, `~FdGuard pipe_write`, `~FdGuard pipe_read`.
    syscall(CLOSE, &[fd as usize]);
    syscall(CLOSE, &[pipe_write as usize]);
    syscall(CLOSE, &[pipe_read as usize]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    ip_multicast_if_returns_requested_in_addr_prefix(&mut m);
    bind_to_device_requires_ifname_sized_buffer_when_bound(&mut m);
    unix_datagram_scalar_options_allow_short_buffers(&mut m);
    unix_stream_scalar_options_allow_short_buffers(&mut m);
    unix_stream_sndbuf_clamps_to_linux_default_max(&mut m);
    connected_unix_stream_buffers_clamp_to_linux_default_max(&mut m);
    unix_stream_linger_allows_short_buffers(&mut m);
    ipv6_int_options_use_generic_prefix_copy(&mut m);
    ipv4_int_options_keep_one_byte_short_buffer_special_case(&mut m);
    raw_ipv6_checksum_rejects_short_values_before_copying(&mut m);
    raw_ipv6_checksum_preserves_state_and_error_ordering(&mut m);
    exit_group(0)
}
