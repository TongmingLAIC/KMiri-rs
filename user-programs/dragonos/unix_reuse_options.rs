//! DragonOS, `unix_reuse_options.cc`: `SO_REUSEADDR` is a per-socket boolean
//! that a `dup` shares, `SO_REUSEPORT` is refused on a Unix socket, a
//! `getsockopt` copies only the bytes that the caller asks for, and a listener
//! that sets `SO_REUSEADDR` does not share its path with another socket, and the
//! socket that `accept` returns does not inherit the option.
//! From `unix_reuse_options.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const DUP: usize = 32;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const ACCEPT: usize = 43;
const BIND: usize = 49;
const LISTEN: usize = 50;
const SOCKETPAIR: usize = 53;
const SETSOCKOPT: usize = 54;
const GETSOCKOPT: usize = 55;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;

// Errors.
const EINVAL: isize = 22;
const EOPNOTSUPP: isize = 95;
const EADDRINUSE: isize = 98;

// Address families, socket types, and socket options.
const AF_UNIX: usize = 1;
const SOCK_STREAM: usize = 1;
const SOCK_DGRAM: usize = 2;
const SOCK_SEQPACKET: usize = 5;
const SOL_SOCKET: usize = 1;
const SO_REUSEADDR: usize = 2;
const SO_REUSEPORT: usize = 15;

/// `struct sockaddr_un`: `sun_family` at 0, `sun_path` at 2, 110 bytes.
const SUN_FAMILY: usize = 0;
const SUN_PATH_OFFSET: usize = 2;
const SUN_PATH_SIZE: usize = 108;
const SOCKADDR_UN_SIZE: usize = 110;

/// `char directory[] = "/tmp/dkc003-XXXXXX"`, with the random six fixed to
/// `AAAAAA`.
const DIRECTORY: &str = "/tmp/dkc003-AAAAAA";
/// `const std::string path = std::string(directory) + "/socket"`.
const SOCKET_PATH: &str = "/tmp/dkc003-AAAAAA/socket";

/// `sizeof(int)`: the size of every option value here.
const INT_SIZE: usize = 4;

/// `ReadIntOption`: the option as an `int`, with the result of `getsockopt`
/// and the length that it reports asserted.
fn read_int_option(m: &mut User, fd: isize, option: usize) -> i32 {
    let value = m.value(-1i32);
    let length = m.value(INT_SIZE as u32);
    let result = syscall(
        GETSOCKOPT,
        &[fd as usize, SOL_SOCKET, option, value.0, length.0],
    );
    assert_eq!(result, 0, "getsockopt failed: errno={}", -result);
    assert_eq!(length.load(), INT_SIZE as u32);
    value.load()
}

/// `UnixReuseOptions.PerSocketBooleanStateAndReuseportBoundary`, for one of
/// `SOCK_STREAM`, `SOCK_DGRAM` and `SOCK_SEQPACKET`.
fn per_socket_boolean_state_and_reuseport_boundary(m: &mut User, kind: usize) {
    // `int pair[2] = {-1, -1}`.
    let pair = m.room::<i32>(2);
    pair.at(0).store(-1);
    pair.at(1).store(-1);
    let made = syscall(SOCKETPAIR, &[AF_UNIX, kind, 0, pair.0]);
    assert_eq!(made, 0, "socketpair failed: errno={}", -made);
    let first = pair.at(0).load() as isize;
    let second = pair.at(1).load() as isize;

    assert_eq!(read_int_option(m, first, SO_REUSEADDR), 0);
    assert_eq!(read_int_option(m, second, SO_REUSEADDR), 0);
    assert_eq!(read_int_option(m, first, SO_REUSEPORT), 0);
    // `Fd alias(dup(first.value))`.
    let alias = syscall(DUP, &[first as usize]);
    assert!(alias >= 0, "dup failed: errno={}", -alias);

    for value in [1i32, -2, 0] {
        let option_value = m.value(value);
        let set = syscall(
            SETSOCKOPT,
            &[
                first as usize,
                SOL_SOCKET,
                SO_REUSEADDR,
                option_value.0,
                INT_SIZE,
            ],
        );
        assert_eq!(set, 0, "setsockopt(SO_REUSEADDR) failed: errno={}", -set);
        assert_eq!(read_int_option(m, first, SO_REUSEADDR), (value != 0) as i32);
        assert_eq!(read_int_option(m, alias, SO_REUSEADDR), (value != 0) as i32);
        assert_eq!(read_int_option(m, second, SO_REUSEADDR), 0);
    }

    // `int one = 1`.
    let one = m.value(1i32);
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[first as usize, SOL_SOCKET, SO_REUSEPORT, one.0, INT_SIZE]
        ),
        -EOPNOTSUPP
    );
    assert_eq!(read_int_option(m, first, SO_REUSEPORT), 0);
    // `int zero = 0`.
    let zero = m.value(0i32);
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[first as usize, SOL_SOCKET, SO_REUSEPORT, zero.0, INT_SIZE]
        ),
        0
    );
    assert_eq!(read_int_option(m, first, SO_REUSEPORT), 0);

    // `sizeof(one) - 1`, which is too small for an `int`.
    for option in [SO_REUSEADDR, SO_REUSEPORT] {
        assert_eq!(
            syscall(
                SETSOCKOPT,
                &[first as usize, SOL_SOCKET, option, one.0, INT_SIZE - 1]
            ),
            -EINVAL
        );
    }

    // `~Fd alias`, `~Fd second`, `~Fd first`.
    syscall(CLOSE, &[alias as usize]);
    syscall(CLOSE, &[second as usize]);
    syscall(CLOSE, &[first as usize]);
}

/// `UnixReuseOptions.GetsockoptCopiesOnlyRequestedBytes`, for one of
/// `SOCK_STREAM`, `SOCK_DGRAM` and `SOCK_SEQPACKET`.
fn getsockopt_copies_only_requested_bytes(m: &mut User, kind: usize) {
    let socket_fd = syscall(SOCKET, &[AF_UNIX, kind, 0]);
    assert!(socket_fd >= 0, "socket failed: errno={}", -socket_fd);
    // `int one = 1`.
    let one = m.value(1i32);
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                socket_fd as usize,
                SOL_SOCKET,
                SO_REUSEADDR,
                one.0,
                INT_SIZE
            ]
        ),
        0
    );

    // `std::array<unsigned char, 8> bytes`.
    let bytes = m.room::<u8>(8);
    let one_bytes = one.load().to_le_bytes();
    let mut copied_bytes = [0u8; 8];
    for capacity in [0u32, 1, 2, 3, 4, 8] {
        bytes.put(&[0x7a; 8]);
        // `socklen_t length = capacity`.
        let length = m.value(capacity);
        let result = syscall(
            GETSOCKOPT,
            &[
                socket_fd as usize,
                SOL_SOCKET,
                SO_REUSEADDR,
                bytes.0,
                length.0,
            ],
        );
        assert_eq!(
            result, 0,
            "capacity={capacity}: getsockopt failed: errno={}",
            -result
        );
        // `const size_t copied = std::min<size_t>(capacity, sizeof(one))`.
        let copied = capacity.min(INT_SIZE as u32);
        assert_eq!(length.load(), copied);
        bytes.get(&mut copied_bytes);
        assert_eq!(
            &copied_bytes[..copied as usize],
            &one_bytes[..copied as usize]
        );
        for index in copied as usize..copied_bytes.len() {
            assert_eq!(copied_bytes[index], 0x7a, "capacity={capacity}");
        }
    }

    // `~Fd socket_fd`.
    syscall(CLOSE, &[socket_fd as usize]);
}

/// `UnixReuseOptions.ListenerStateDoesNotChangePathOwnershipOrAcceptedSocket`.
fn listener_state_does_not_change_path_ownership_or_accepted_socket(m: &mut User) {
    // `mkdtemp(directory)`, which makes the directory; the random six of the
    // template is `AAAAAA`.
    let directory = m.str(DIRECTORY);
    let made = syscall(MKDIR, &[directory, 0o700]);
    assert_eq!(made, 0, "mkdtemp failed: errno={}", -made);

    // `const std::string path = std::string(directory) + "/socket"`.
    let path = m.str(SOCKET_PATH);

    let listener = syscall(SOCKET, &[AF_UNIX, SOCK_STREAM, 0]);
    let duplicate = syscall(SOCKET, &[AF_UNIX, SOCK_STREAM, 0]);
    let client = syscall(SOCKET, &[AF_UNIX, SOCK_STREAM, 0]);
    assert!(
        listener >= 0,
        "socket(listener) failed: errno={}",
        -listener
    );
    assert!(
        duplicate >= 0,
        "socket(duplicate) failed: errno={}",
        -duplicate
    );
    assert!(client >= 0, "socket(client) failed: errno={}", -client);

    // `int one = 1`.
    let one = m.value(1i32);
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[listener as usize, SOL_SOCKET, SO_REUSEADDR, one.0, INT_SIZE]
        ),
        0
    );
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                duplicate as usize,
                SOL_SOCKET,
                SO_REUSEADDR,
                one.0,
                INT_SIZE
            ]
        ),
        0
    );

    // `sockaddr_un address{}`.
    let address = m.room::<u8>(SOCKADDR_UN_SIZE);
    address.put(&[0u8; SOCKADDR_UN_SIZE]);
    address.field::<u16>(SUN_FAMILY).store(AF_UNIX as u16);
    assert!(
        SOCKET_PATH.len() < SUN_PATH_SIZE,
        "path does not fit in sun_path"
    );
    // `memcpy(address.sun_path, path.c_str(), path.size() + 1)`.
    address.at(SUN_PATH_OFFSET).put(SOCKET_PATH.as_bytes());
    address.at(SUN_PATH_OFFSET + SOCKET_PATH.len()).store(0);
    // `offsetof(sockaddr_un, sun_path) + path.size() + 1`.
    let length = SUN_PATH_OFFSET + SOCKET_PATH.len() + 1;

    let bound = syscall(BIND, &[listener as usize, address.0, length]);
    assert_eq!(bound, 0, "bind(listener) failed: errno={}", -bound);
    assert_eq!(
        syscall(BIND, &[duplicate as usize, address.0, length]),
        -EADDRINUSE
    );
    assert_eq!(syscall(LISTEN, &[listener as usize, 1]), 0, "listen failed");
    assert_eq!(read_int_option(m, listener, SO_REUSEADDR), 1);
    assert_eq!(
        syscall(CONNECT, &[client as usize, address.0, length]),
        0,
        "connect failed"
    );
    let accepted = syscall(ACCEPT, &[listener as usize, 0, 0]);
    assert!(accepted >= 0, "accept failed: errno={}", -accepted);
    assert_eq!(read_int_option(m, accepted, SO_REUSEADDR), 0);

    // `int zero = 0`.
    let zero = m.value(0i32);
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                listener as usize,
                SOL_SOCKET,
                SO_REUSEADDR,
                zero.0,
                INT_SIZE
            ]
        ),
        0
    );
    assert_eq!(read_int_option(m, listener, SO_REUSEADDR), 0);
    assert_eq!(read_int_option(m, accepted, SO_REUSEADDR), 0);

    assert_eq!(syscall(UNLINK, &[path]), 0, "unlink failed");
    assert_eq!(syscall(RMDIR, &[directory]), 0, "rmdir failed");

    // `~Fd accepted`, `~Fd client`, `~Fd duplicate`, `~Fd listener`.
    syscall(CLOSE, &[accepted as usize]);
    syscall(CLOSE, &[client as usize]);
    syscall(CLOSE, &[duplicate as usize]);
    syscall(CLOSE, &[listener as usize]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    // gtest runs the test that is not parameterized first.
    listener_state_does_not_change_path_ownership_or_accepted_socket(&mut m);
    // `SocketTypes/UnixReuseOptions.PerSocketBooleanStateAndReuseportBoundary`.
    for kind in [SOCK_STREAM, SOCK_DGRAM, SOCK_SEQPACKET] {
        per_socket_boolean_state_and_reuseport_boundary(&mut m, kind);
    }
    // `SocketTypes/UnixReuseOptions.GetsockoptCopiesOnlyRequestedBytes`.
    for kind in [SOCK_STREAM, SOCK_DGRAM, SOCK_SEQPACKET] {
        getsockopt_copies_only_requested_bytes(&mut m, kind);
    }
    exit_group(0)
}
