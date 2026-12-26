//! DragonOS, `udp_unspec_bind.cc`: a UDP socket that is bound with `AF_UNSPEC`
//! gets a port from the kernel, which `getsockname` reports with the family of
//! the socket, and a datagram that is sent to that port arrives; a second
//! `bind` is not a no-op but `EINVAL`; a port that another socket holds is
//! `EADDRINUSE` and leaves the socket unbound; an address that is not 0 with
//! `AF_UNSPEC` is `EAFNOSUPPORT` and leaves the socket as it was; the shortest
//! length that the protocol accepts comes before the family, so that on an
//! `AF_INET6` socket an `AF_UNSPEC` address of less than 24 bytes is `EINVAL`
//! where a longer one is `EAFNOSUPPORT`; and the kernel copies the whole
//! declared address before it looks at the family, so that an address which
//! ends at a guard page is read as far as it goes, while one which declares a
//! byte beyond it is `EFAULT`.
//! From `udp_unspec_bind.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const CLOCK_NANOSLEEP: usize = 230;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const BIND: usize = 49;
const GETSOCKNAME: usize = 51;
const GETPEERNAME: usize = 52;
const PIPE2: usize = 293;

// Errors.
const EBADF: isize = 9;
const EFAULT: isize = 14;
const EINVAL: isize = 22;
const ENOTSOCK: isize = 88;
const EAFNOSUPPORT: isize = 97;
const EADDRINUSE: isize = 98;
const ENOTCONN: isize = 107;

// Address families, socket types and message flags.
const AF_UNSPEC: usize = 0;
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const SOCK_DGRAM: usize = 2;
const SOCK_NONBLOCK: usize = 0x800;
const MSG_DONTWAIT: usize = 0x40;

// `mmap`, `mprotect` and `munmap`.
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;

// `struct sockaddr`: `sa_family` at 0.
const SA_FAMILY: usize = 0;
// `struct sockaddr_in`: `sin_port` at 2, `sin_addr` at 4; 16 bytes.
const SOCKADDR_IN: usize = 16;
const SIN_PORT: usize = 2;
const SIN_ADDR: usize = 4;
// `struct sockaddr_in6`: `sin6_port` at 2, `sin6_flowinfo` at 4, `sin6_addr` at
// 8, `sin6_scope_id` at 24; 28 bytes.
const SOCKADDR_IN6: usize = 28;
const SIN6_ADDR: usize = 8;
/// The shortest `sockaddr_in6` that the kernel reads: up to `sin6_addr`.
const SOCKADDR_IN6_MIN: usize = 24;
/// `sizeof(sockaddr_storage)`.
const SOCKADDR_STORAGE: usize = 128;
/// The page size, which `sysconf(_SC_PAGESIZE)` gives on both kernels.
const PAGE_SIZE: usize = 4096;

/// `htonl(INADDR_LOOPBACK)`: 127.0.0.1, in network byte order.
const INADDR_LOOPBACK: [u8; 4] = [127, 0, 0, 1];
/// `in6addr_loopback`: `::1`.
const IPV6_LOOPBACK: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
/// `inet_pton(AF_INET6, "::ffff:127.0.0.1", ..)`: an IPv4 address in the last
/// two groups of an IPv6 one.
const MAPPED_LOOPBACK: &[u8] = b"::ffff:127.0.0.1";

/// `sockaddr_in` with the family, the port and the address, in user memory.
fn address4(m: &mut User, family: usize, port: u16, addr: [u8; 4]) -> UPtr<u8> {
    let mut bytes = [0u8; SOCKADDR_IN];
    bytes[SA_FAMILY..SA_FAMILY + 2].copy_from_slice(&(family as u16).to_ne_bytes());
    bytes[SIN_PORT..SIN_PORT + 2].copy_from_slice(&port.to_be_bytes());
    bytes[SIN_ADDR..SIN_ADDR + 4].copy_from_slice(&addr);
    m.bytes(&bytes)
}

/// `sockaddr_in6` likewise: the flow label and the scope id are 0.
fn address6(m: &mut User, family: usize, port: u16, addr: [u8; 16]) -> UPtr<u8> {
    let mut bytes = [0u8; SOCKADDR_IN6];
    bytes[SA_FAMILY..SA_FAMILY + 2].copy_from_slice(&(family as u16).to_ne_bytes());
    bytes[SIN_PORT..SIN_PORT + 2].copy_from_slice(&port.to_be_bytes());
    bytes[SIN6_ADDR..SIN6_ADDR + 16].copy_from_slice(&addr);
    m.bytes(&bytes)
}

/// `sockaddr_storage storage {}; storage.ss_family = family;`
fn storage(m: &mut User, family: u16) -> UPtr<u8> {
    let mut bytes = [0u8; SOCKADDR_STORAGE];
    bytes[SA_FAMILY..SA_FAMILY + 2].copy_from_slice(&family.to_ne_bytes());
    m.bytes(&bytes)
}

/// `sin_port` of a `sockaddr_in`, in host byte order.
fn port4(addr: [u8; 16]) -> u16 {
    u16::from_be_bytes([addr[SIN_PORT], addr[SIN_PORT + 1]])
}

/// `Local4(fd)`: the `sockaddr_in` that `getsockname` reports for `fd`.
fn local4(m: &mut User, fd: usize) -> [u8; SOCKADDR_IN] {
    let local = m.room::<u8>(SOCKADDR_IN);
    local.put(&[0; SOCKADDR_IN]);
    let length = m.value(SOCKADDR_IN as u32);
    let result = syscall(GETSOCKNAME, &[fd, local.0, length.0]);
    assert_eq!(result, 0, "getsockname({fd}) failed: errno={}", -result);
    assert_eq!(length.load(), SOCKADDR_IN as u32);
    let local = local.field::<[u8; SOCKADDR_IN]>(0).load();
    assert_eq!(u16::from_ne_bytes([local[0], local[1]]), AF_INET as u16);
    local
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

/// `inet_pton(AF_INET6, text, dst)`: 1 when `text` is an IPv6 address, which is
/// then at `dst` in network byte order, with a `::` for one run of zero groups
/// and a dotted quad for the last two groups; 0 when it is not one.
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

/// `UdpUnspecBind.IPv4AllocatesRealPortAndReceives`.
fn ipv4_allocates_real_port_and_receives(m: &mut User) {
    let receiver = syscall(SOCKET, &[AF_INET, SOCK_DGRAM | SOCK_NONBLOCK, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );
    let sender = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    assert!(sender >= 0, "socket(sender) failed: errno={}", -sender);

    let address = address4(m, AF_UNSPEC, 0, [0; 4]);
    assert_eq!(
        syscall(BIND, &[receiver as usize, address.0, SOCKADDR_IN]),
        0
    );

    let mut local = local4(m, receiver as usize);
    assert_ne!(port4(local), 0);
    assert_eq!(&local[SIN_ADDR..SIN_ADDR + 4], &[0, 0, 0, 0]);
    local[SIN_ADDR..SIN_ADDR + 4].copy_from_slice(&INADDR_LOOPBACK);

    let to = m.bytes(&local);
    let byte = m.bytes(b"U");
    assert_eq!(
        syscall(SENDTO, &[sender as usize, byte.0, 1, 0, to.0, SOCKADDR_IN]),
        1
    );

    let value = m.room::<u8>(1);
    value.store(0);
    let pause = m.value([0i64, 1_000_000]);
    for _ in 0..100 {
        if syscall(
            RECVFROM,
            &[receiver as usize, value.0, 1, MSG_DONTWAIT, 0, 0],
        ) >= 0
        {
            break;
        }
        syscall(CLOCK_NANOSLEEP, &[0, 0, pause.0, 0]);
    }
    assert_eq!(value.load(), b'U');

    // `~Fd sender`, then `~Fd receiver`.
    syscall(CLOSE, &[sender as usize]);
    syscall(CLOSE, &[receiver as usize]);
}

/// `UdpUnspecBind.PortConflictAndRetryUseOriginalPayload`.
fn port_conflict_and_retry_use_original_payload(m: &mut User) {
    let owner = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    assert!(owner >= 0, "socket(owner) failed: errno={}", -owner);

    let any = address4(m, AF_INET, 0, [0; 4]);
    assert_eq!(syscall(BIND, &[owner as usize, any.0, SOCKADDR_IN]), 0);

    let mut address = local4(m, owner as usize);
    let receiver = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    assert!(
        receiver >= 0,
        "socket(receiver) failed: errno={}",
        -receiver
    );

    // `address.sin_family = AF_UNSPEC;`
    address[SA_FAMILY..SA_FAMILY + 2].copy_from_slice(&(AF_UNSPEC as u16).to_ne_bytes());
    let payload = m.bytes(&address);
    assert_eq!(
        syscall(BIND, &[receiver as usize, payload.0, SOCKADDR_IN]),
        -EADDRINUSE
    );
    assert_eq!(port4(local4(m, receiver as usize)), 0);

    assert_eq!(syscall(CLOSE, &[owner as usize]), 0);

    assert_eq!(
        syscall(BIND, &[receiver as usize, payload.0, SOCKADDR_IN]),
        0
    );
    assert_eq!(port4(local4(m, receiver as usize)), port4(address));

    // `~Fd receiver`; `owner` was released above.
    syscall(CLOSE, &[receiver as usize]);
}

/// `UdpUnspecBind.RejectsNonzeroAddressWithoutChangingState`.
fn rejects_nonzero_address_without_changing_state(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    assert!(fd >= 0, "socket(AF_INET, SOCK_DGRAM) failed: errno={}", -fd);

    let unspecified = address4(m, AF_UNSPEC, 0, INADDR_LOOPBACK);
    assert_eq!(
        syscall(BIND, &[fd as usize, unspecified.0, SOCKADDR_IN]),
        -EAFNOSUPPORT
    );
    assert_eq!(port4(local4(m, fd as usize)), 0);

    let inet = address4(m, AF_INET, 0, INADDR_LOOPBACK);
    assert_eq!(syscall(BIND, &[fd as usize, inet.0, SOCKADDR_IN]), 0);
    let before = local4(m, fd as usize);

    assert_eq!(
        syscall(BIND, &[fd as usize, unspecified.0, SOCKADDR_IN]),
        -EAFNOSUPPORT
    );
    assert_eq!(port4(local4(m, fd as usize)), port4(before));

    // `~Fd`.
    syscall(CLOSE, &[fd as usize]);
}

/// `UdpUnspecBind.RepeatBindIsNotNoop`.
fn repeat_bind_is_not_noop(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);

    let address = address4(m, AF_UNSPEC, 0, [0; 4]);
    assert_eq!(syscall(BIND, &[fd as usize, address.0, SOCKADDR_IN]), 0);
    let before = local4(m, fd as usize);

    assert_eq!(
        syscall(BIND, &[fd as usize, address.0, SOCKADDR_IN]),
        -EINVAL
    );
    assert_eq!(port4(local4(m, fd as usize)), port4(before));

    // `~Fd`.
    syscall(CLOSE, &[fd as usize]);
}

/// `UdpUnspecBind.ProtocolMinimumLengthPrecedesFamily`.
fn protocol_minimum_length_precedes_family(m: &mut User) {
    for family in [AF_INET, AF_INET6] {
        for length in [0, 1, 2, 15, 16, 23, 24, 27, 28, 128] {
            let fd = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
            assert!(
                fd >= 0,
                "socket({family}, SOCK_DGRAM) failed: errno={}",
                -fd
            );

            let address = storage(m, AF_UNSPEC as u16);
            let result = syscall(BIND, &[fd as usize, address.0, length]);
            if family == AF_INET && length >= SOCKADDR_IN {
                assert_eq!(
                    result, 0,
                    "bind(AF_INET, {length}) failed: errno={}",
                    -result
                );
                assert_ne!(port4(local4(m, fd as usize)), 0);
            } else {
                let minimum = if family == AF_INET {
                    SOCKADDR_IN
                } else {
                    SOCKADDR_IN6_MIN
                };
                let error = if length < minimum {
                    EINVAL
                } else {
                    EAFNOSUPPORT
                };
                assert_eq!(result, -error, "bind({family}, {length})");
            }
            // `~Fd`.
            syscall(CLOSE, &[fd as usize]);
        }
    }
}

/// `UdpUnspecBind.NativeFamiliesAndMappedIPv6RemainDistinct`.
fn native_families_and_mapped_ipv6_remain_distinct(m: &mut User) {
    for family in [AF_INET, AF_INET6] {
        for input_family in [AF_INET, AF_INET6] {
            let fd = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
            let address = storage(m, input_family as u16);
            let result = syscall(BIND, &[fd as usize, address.0, SOCKADDR_STORAGE]);
            if family == input_family {
                assert_eq!(result, 0, "bind({family}) failed: errno={}", -result);
            } else {
                assert_eq!(result, -EAFNOSUPPORT);
            }
            // `~Fd`.
            syscall(CLOSE, &[fd as usize]);
        }
    }

    let mapped = syscall(SOCKET, &[AF_INET6, SOCK_DGRAM, 0]);
    let address = m.room::<u8>(SOCKADDR_IN6);
    address.put(&[0; SOCKADDR_IN6]);
    address.field::<u16>(SA_FAMILY).store(AF_INET6 as u16);
    assert_eq!(inet_pton(address.at(SIN6_ADDR), MAPPED_LOOPBACK), 1);
    assert_eq!(
        syscall(BIND, &[mapped as usize, address.0, SOCKADDR_IN6]),
        0
    );

    let old_layout = syscall(SOCKET, &[AF_INET6, SOCK_DGRAM, 0]);
    address.at(SIN6_ADDR).put(&IPV6_LOOPBACK);
    assert_eq!(syscall(BIND, &[old_layout as usize, address.0, 24]), 0);

    // `~Fd old_layout`, then `~Fd mapped`.
    syscall(CLOSE, &[old_layout as usize]);
    syscall(CLOSE, &[mapped as usize]);
}

/// `UdpUnspecBind.ProtectedCopyAndLengthErrors`.
fn protected_copy_and_length_errors(m: &mut User) {
    let fd = syscall(SOCKET, &[AF_INET, SOCK_DGRAM, 0]);
    assert!(PAGE_SIZE > 0);

    let page = ok(syscall(
        MMAP,
        &[
            0,
            PAGE_SIZE,
            PROT_NONE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    assert_eq!(syscall(BIND, &[fd as usize, page, SOCKADDR_IN]), -EFAULT);
    assert_eq!(syscall(BIND, &[fd as usize, page, 1]), -EFAULT);
    assert_eq!(syscall(BIND, &[fd as usize, page, 129]), -EINVAL);
    assert_eq!(syscall(BIND, &[usize::MAX, page, SOCKADDR_IN]), -EBADF);
    assert_eq!(syscall(MUNMAP, &[page, PAGE_SIZE]), 0);
    assert_eq!(port4(local4(m, fd as usize)), 0);

    // `~Fd`.
    syscall(CLOSE, &[fd as usize]);
}

/// `UdpUnspecBind.ConnectUnspecStillDisconnectsBothFamilies`.
fn connect_unspec_still_disconnects_both_families(m: &mut User) {
    for family in [AF_INET, AF_INET6] {
        let fd = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
        let (address, length) = if family == AF_INET {
            (address4(m, AF_INET, 12345, INADDR_LOOPBACK), SOCKADDR_IN)
        } else {
            (address6(m, AF_INET6, 12345, IPV6_LOOPBACK), SOCKADDR_IN6)
        };
        let result = syscall(CONNECT, &[fd as usize, address.0, length]);
        assert_eq!(result, 0, "connect({family}) failed: errno={}", -result);

        // `sockaddr unspecified {};`
        let unspecified = m.value(0u16);
        let result = syscall(CONNECT, &[fd as usize, unspecified.0, 2]);
        assert_eq!(result, 0, "connect(AF_UNSPEC) failed: errno={}", -result);

        let peer = m.room::<u8>(SOCKADDR_STORAGE);
        let peer_length = m.value(SOCKADDR_STORAGE as u32);
        assert_eq!(
            syscall(GETPEERNAME, &[fd as usize, peer.0, peer_length.0]),
            -ENOTCONN
        );

        // `~Fd`.
        syscall(CLOSE, &[fd as usize]);
    }
}

/// `UdpUnspecBind.EntireDeclaredAddressIsCopiedBeforeProtocolValidation`.
fn entire_declared_address_is_copied_before_protocol_validation() {
    assert!(PAGE_SIZE > 0);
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
    assert_eq!(
        syscall(MPROTECT, &[pages + PAGE_SIZE, PAGE_SIZE, PROT_NONE]),
        0
    );

    for family in [AF_INET, AF_INET6] {
        let prefix = if family == AF_INET {
            SOCKADDR_IN
        } else {
            SOCKADDR_IN6_MIN
        };
        let address = UPtr::<u8>::new(pages + PAGE_SIZE - prefix);
        for i in 0..prefix {
            address.at(i).store(0);
        }
        let input_family = if family == AF_INET {
            AF_UNSPEC
        } else {
            AF_INET6
        };
        address.field::<u16>(SA_FAMILY).store(input_family as u16);

        for length in [prefix, prefix + 1, 128] {
            let fd = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
            let result = syscall(BIND, &[fd as usize, address.0, length]);
            if length == prefix {
                assert_eq!(
                    result, 0,
                    "bind({family}, {length}) failed: errno={}",
                    -result
                );
            } else {
                assert_eq!(result, -EFAULT);
            }
            // `~Fd`.
            syscall(CLOSE, &[fd as usize]);
        }
    }
    assert_eq!(syscall(MUNMAP, &[pages, PAGE_SIZE * 2]), 0);
}

/// `UdpUnspecBind.UnknownFamilyAndFdErrorsHaveLinuxPriority`.
fn unknown_family_and_fd_errors_have_linux_priority(m: &mut User) {
    let address = storage(m, 0xffff);
    for family in [AF_INET, AF_INET6] {
        let fd = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
        assert_eq!(
            syscall(BIND, &[fd as usize, address.0, SOCKADDR_STORAGE]),
            -EAFNOSUPPORT
        );
        // `~Fd`.
        syscall(CLOSE, &[fd as usize]);
    }

    assert_eq!(syscall(BIND, &[usize::MAX, 0, 129]), -EBADF);

    let pipe_fds = m.room::<u32>(2);
    assert_eq!(syscall(PIPE2, &[pipe_fds.0, 0]), 0);
    let read_end = pipe_fds.at(0).load();
    let write_end = pipe_fds.at(1).load();
    assert_eq!(
        syscall(BIND, &[read_end as usize, 0, SOCKADDR_IN]),
        -ENOTSOCK
    );

    // `~Fd write_end`, then `~Fd read_end`.
    syscall(CLOSE, &[write_end as usize]);
    syscall(CLOSE, &[read_end as usize]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    ipv4_allocates_real_port_and_receives(&mut m);
    port_conflict_and_retry_use_original_payload(&mut m);
    rejects_nonzero_address_without_changing_state(&mut m);
    repeat_bind_is_not_noop(&mut m);
    protocol_minimum_length_precedes_family(&mut m);
    native_families_and_mapped_ipv6_remain_distinct(&mut m);
    protected_copy_and_length_errors(&mut m);
    connect_unspec_still_disconnects_both_families(&mut m);
    entire_declared_address_is_copied_before_protocol_validation();
    unknown_family_and_fd_errors_have_linux_priority(&mut m);
    exit_group(0)
}
