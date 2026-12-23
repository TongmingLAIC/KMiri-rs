//! DragonOS, `tcp_connect_confirmation.cc`: a nonblocking `connect` whose
//! handshake has completed must still be confirmed by a second `connect`,
//! which reports 0 and then `EISCONN`; peer data, a peer `FIN`, and a
//! `SO_ERROR` query do not consume that confirmation, while a blocking
//! `connect`, a `shutdown`, and the accepted socket are confirmed already.
//! A reset that arrives before the confirmation makes the client retryable
//! again, for `AF_INET` and `AF_INET6`.
//! From `tcp_connect_confirmation.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const POLL: usize = 7;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const SHUTDOWN: usize = 48;
const BIND: usize = 49;
const LISTEN: usize = 50;
const GETSOCKNAME: usize = 51;
const SETSOCKOPT: usize = 54;
const GETSOCKOPT: usize = 55;
const ACCEPT4: usize = 288;

// Errors.
const ECONNABORTED: isize = 103;
const ECONNRESET: isize = 104;
const EISCONN: isize = 106;
const EINPROGRESS: isize = 115;

// Address families, socket types, and socket options.
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const SOCK_STREAM: usize = 1;
const SOCK_NONBLOCK: usize = 0x800;
const SOL_SOCKET: usize = 1;
const SO_ERROR: usize = 4;
const SO_LINGER: usize = 13;
const MSG_NOSIGNAL: usize = 0x4000;
const SHUT_RD: usize = 0;
const SHUT_WR: usize = 1;

// What `poll` asks for, and the timeout of every `poll` of the test.
const POLLIN: i16 = 0x001;
const POLLOUT: i16 = 0x004;
const TIMEOUT: usize = 3000;

/// `htonl(INADDR_LOOPBACK)`: 127.0.0.1, in network byte order.
const INADDR_LOOPBACK: [u8; 4] = [127, 0, 0, 1];

/// `struct sockaddr`: `sa_family` at 0, in `sockaddr_in` as in `sockaddr_in6`.
const SA_FAMILY: usize = 0;
/// `struct sockaddr_in`: `sin_addr` at 4, 16 bytes.
const SOCKADDR_IN: usize = 16;
const SIN_ADDR: usize = 4;
/// `struct sockaddr_in6`: `sin6_addr` at 8, 28 bytes.
const SOCKADDR_IN6: usize = 28;
const SIN6_ADDR: usize = 8;
/// `struct sockaddr_storage`: 128 bytes.
const SOCKADDR_STORAGE: usize = 128;
/// A zeroed `sockaddr_storage`, which `address_{}` is.
const ZERO_STORAGE: [u8; SOCKADDR_STORAGE] = [0; SOCKADDR_STORAGE];

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6; 8 bytes.
const POLLFD_SIZE: usize = 8;
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;

/// `sizeof(int)`, which `getsockopt` reports for `SO_ERROR`.
const INT_SIZE: u32 = 4;

/// `struct linger`: `l_onoff` at 0, `l_linger` at 4; 8 bytes.
const LINGER_SIZE: usize = 8;

/// `Wait`: `pollfd p{fd, events, 0}`, and `poll(&p, 1, 3000)` reports one
/// ready descriptor.
fn wait(m: &mut User, fd: isize, events: i16) {
    let event = m.room::<u8>(POLLFD_SIZE);
    event.field::<i32>(POLLFD_FD).store(fd as i32);
    event.field::<i16>(POLLFD_EVENTS).store(events);
    event.field::<i16>(POLLFD_REVENTS).store(0);
    assert_eq!(syscall(POLL, &[event.0, 1, TIMEOUT]), 1);
}

/// The fixture: `listener_`, `client_`, `peer_`, `address_` and `length_`.
struct Connection {
    listener: isize,
    client: isize,
    peer: isize,
    address: UPtr<u8>,
    length: usize,
}

impl Drop for Connection {
    /// `TearDown`: closes `client_`, `peer_` and `listener_`, skipping the
    /// ones that are already `-1`.
    fn drop(&mut self) {
        for fd in [self.client, self.peer, self.listener] {
            if fd >= 0 {
                syscall(CLOSE, &[fd as usize]);
            }
        }
    }
}

/// `Again`: `connect(client_, &address_, length_)`.
fn again(client: isize, address: UPtr<u8>, length: usize) -> isize {
    syscall(CONNECT, &[client as usize, address.0, length])
}

/// `ConfirmOnce`: the first `connect` confirms the connection with 0, and the
/// second reports `EISCONN`.
fn confirm_once(connection: &Connection) {
    let result = again(connection.client, connection.address, connection.length);
    assert_eq!(result, 0, "connect() failed: errno={}", -result);
    let result = again(connection.client, connection.address, connection.length);
    assert_eq!(result, -EISCONN, "connect() failed: errno={}", -result);
}

/// `Open`: a listener bound to the loopback address of `family`, and a client
/// whose `connect` has completed.
fn open(m: &mut User, family: usize, nonblocking: bool) -> Connection {
    let listener = syscall(SOCKET, &[family, SOCK_STREAM, 0]);
    assert!(listener >= 0, "socket() failed: errno={}", -listener);

    // `sockaddr_storage address_{}`, with the loopback address of the family.
    let address = m.room::<u8>(SOCKADDR_STORAGE);
    address.put(&ZERO_STORAGE);
    address.field::<u16>(SA_FAMILY).store(family as u16);
    let size = if family == AF_INET {
        address.at(SIN_ADDR).put(&INADDR_LOOPBACK);
        SOCKADDR_IN
    } else {
        // `in6addr_loopback`, which is `::1`.
        address.at(SIN6_ADDR + 15).store(1);
        SOCKADDR_IN6
    };
    assert_eq!(syscall(BIND, &[listener as usize, address.0, size]), 0);

    // `socklen_t length_`, which `getsockname` writes back.
    let length = m.value(size as u32);
    assert_eq!(
        syscall(GETSOCKNAME, &[listener as usize, address.0, length.0]),
        0
    );
    let length = length.load() as usize;

    assert_eq!(syscall(LISTEN, &[listener as usize, 2]), 0);

    let kind = SOCK_STREAM | if nonblocking { SOCK_NONBLOCK } else { 0 };
    let client = syscall(SOCKET, &[family, kind, 0]);
    assert!(client >= 0, "socket() failed: errno={}", -client);

    // `int result = Again();`
    let result = again(client, address, length);
    if nonblocking {
        assert_eq!(result, -EINPROGRESS, "connect() failed: errno={}", -result);
    } else {
        assert_eq!(result, 0, "connect() failed: errno={}", -result);
    }

    wait(m, listener, POLLIN);
    let peer = syscall(ACCEPT4, &[listener as usize, 0, 0, SOCK_NONBLOCK]);
    assert!(peer >= 0, "accept4() failed: errno={}", -peer);
    wait(m, client, POLLOUT);

    Connection {
        listener,
        client,
        peer,
        address,
        length,
    }
}

/// `PeerFinDoesNotConfirmConnect`.
fn peer_fin_does_not_confirm_connect(m: &mut User, family: usize) {
    let connection = open(m, family, true);
    assert_eq!(syscall(SHUTDOWN, &[connection.peer as usize, SHUT_WR]), 0);
    wait(m, connection.client, POLLIN);
    // `char byte;`, which `recv` leaves alone: it reports the EOF.
    let byte = m.room::<u8>(1);
    assert_eq!(
        syscall(RECVFROM, &[connection.client as usize, byte.0, 1, 0, 0, 0]),
        0
    );
    confirm_once(&connection);
}

/// `DataAndSocketErrorQueryDoNotConfirmConnect`.
fn data_and_socket_error_query_do_not_confirm_connect(m: &mut User, family: usize) {
    let connection = open(m, family, true);

    // `int error = -1; socklen_t size = sizeof(error);`
    let error = m.room::<i32>(1);
    error.store(-1);
    let size = m.value(INT_SIZE);
    assert_eq!(
        syscall(
            GETSOCKOPT,
            &[
                connection.client as usize,
                SOL_SOCKET,
                SO_ERROR,
                error.0,
                size.0
            ]
        ),
        0
    );
    assert_eq!(error.load(), 0);

    // `char byte = 'c';`
    let byte = m.value(b'c');
    assert_eq!(
        syscall(
            SENDTO,
            &[connection.client as usize, byte.0, 1, MSG_NOSIGNAL, 0, 0]
        ),
        1
    );
    wait(m, connection.peer, POLLIN);
    assert_eq!(
        syscall(RECVFROM, &[connection.peer as usize, byte.0, 1, 0, 0, 0]),
        1
    );
    assert_eq!(
        syscall(
            SENDTO,
            &[connection.peer as usize, byte.0, 1, MSG_NOSIGNAL, 0, 0]
        ),
        1
    );
    wait(m, connection.client, POLLIN);
    assert_eq!(
        syscall(RECVFROM, &[connection.client as usize, byte.0, 1, 0, 0, 0]),
        1
    );
    confirm_once(&connection);
}

/// `BlockingConnectAlreadyConfirmed`.
fn blocking_connect_already_confirmed(m: &mut User, family: usize) {
    let connection = open(m, family, false);
    let result = again(connection.client, connection.address, connection.length);
    assert_eq!(result, -EISCONN, "connect() failed: errno={}", -result);
}

/// `ShutdownConfirmsConnect`.
fn shutdown_confirms_connect(m: &mut User, family: usize) {
    let connection = open(m, family, true);
    assert_eq!(syscall(SHUTDOWN, &[connection.client as usize, SHUT_RD]), 0);
    let result = again(connection.client, connection.address, connection.length);
    assert_eq!(result, -EISCONN, "connect() failed: errno={}", -result);
}

/// `AcceptedSocketAlreadyConfirmed`.
fn accepted_socket_already_confirmed(m: &mut User, family: usize) {
    let connection = open(m, family, true);
    let result = again(connection.peer, connection.address, connection.length);
    assert_eq!(result, -EISCONN, "connect() failed: errno={}", -result);
}

/// `ResetBeforeConfirmationRestoresRetryableSocket`.
fn reset_before_confirmation_restores_retryable_socket(m: &mut User, family: usize) {
    let mut connection = open(m, family, true);

    // `linger reset{1, 0}`.
    let reset = m.value([1u32, 0u32]);
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                connection.peer as usize,
                SOL_SOCKET,
                SO_LINGER,
                reset.0,
                LINGER_SIZE
            ]
        ),
        0
    );
    assert_eq!(syscall(CLOSE, &[connection.peer as usize]), 0);
    connection.peer = -1;

    wait(m, connection.client, POLLIN);
    // Consume the reset through `recv` before `connect`: Linux then falls back
    // to `ECONNABORTED`, rather than reporting success or permanently
    // `EISCONN`.
    let byte = m.room::<u8>(1);
    assert_eq!(
        syscall(RECVFROM, &[connection.client as usize, byte.0, 1, 0, 0, 0]),
        -ECONNRESET
    );
    let result = again(connection.client, connection.address, connection.length);
    assert_eq!(result, -ECONNABORTED, "connect() failed: errno={}", -result);
    let result = again(connection.client, connection.address, connection.length);
    assert_eq!(result, -EINPROGRESS, "connect() failed: errno={}", -result);

    wait(m, connection.listener, POLLIN);
    connection.peer = syscall(
        ACCEPT4,
        &[connection.listener as usize, 0, 0, SOCK_NONBLOCK],
    );
    assert!(
        connection.peer >= 0,
        "accept4() failed: errno={}",
        -connection.peer
    );
}

pub fn main() {
    let mut m = User::new(0x8000);
    for family in [AF_INET, AF_INET6] {
        peer_fin_does_not_confirm_connect(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        data_and_socket_error_query_do_not_confirm_connect(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        blocking_connect_already_confirmed(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        shutdown_confirms_connect(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        accepted_socket_already_confirmed(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        reset_before_confirmation_restores_retryable_socket(&mut m, family);
    }
    exit_group(0)
}
