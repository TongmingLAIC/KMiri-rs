//! DragonOS, `tcp_connect_completion.cc`: a nonblocking `connect` that has
//! completed makes the peer's first data, and its first `FIN`, visible to the
//! `poll` and `recv` of the client without a send, a `recv`, a second
//! `connect` or a `shutdown` on the client, for `AF_INET` and `AF_INET6`.
//! From `tcp_connect_completion.cc`.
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
const GETSOCKOPT: usize = 55;
const ACCEPT4: usize = 288;

// Errors.
const EINPROGRESS: isize = 115;

// Address families, socket types, and socket options.
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const SOCK_STREAM: usize = 1;
const SOCK_NONBLOCK: usize = 0x800;
const SOL_SOCKET: usize = 1;
const SO_ERROR: usize = 4;
const MSG_NOSIGNAL: usize = 0x4000;
const SHUT_WR: usize = 1;

// What `poll` asks for, and what it may report.
const POLLIN: i16 = 0x001;
const POLLOUT: i16 = 0x004;
const POLLERR: i16 = 0x008;
const POLLHUP: i16 = 0x010;
const POLLRDHUP: i16 = 0x2000;
/// The timeout of every `poll` of the test, in milliseconds.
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
/// A zeroed `sockaddr_storage`, which `address{}` is.
const ZERO_STORAGE: [u8; SOCKADDR_STORAGE] = [0; SOCKADDR_STORAGE];

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6; 8 bytes.
const POLLFD_SIZE: usize = 8;
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;

/// `sizeof(int)`, which `getsockopt` reports for `SO_ERROR`.
const INT_SIZE: u32 = 4;

/// `constexpr char payload[] = "first peer bytes"`, with its final 0.
const PAYLOAD: [u8; 17] = *b"first peer bytes\0";

/// `Wait`: polls `fd` for `requested`, and returns the `revents` that `poll`
/// reported, which the C stores through its `returned` pointer.
fn wait(m: &mut User, fd: isize, requested: i16) -> i16 {
    // `pollfd event{fd, requested, 0}`.
    let event = m.room::<u8>(POLLFD_SIZE);
    event.field::<i32>(POLLFD_FD).store(fd as i32);
    event.field::<i16>(POLLFD_EVENTS).store(requested);
    event.field::<i16>(POLLFD_REVENTS).store(0);
    let ready = syscall(POLL, &[event.0, 1, TIMEOUT]);
    assert_eq!(ready, 1, "poll() failed: errno={}", -ready);
    let revents = event.field::<i16>(POLLFD_REVENTS).load();
    assert_ne!(revents & requested, 0, "poll() returned {revents:#x}");
    revents
}

/// The fixture: `listener_`, `client_`, and the `accepted_` connection that its
/// `SetUp` makes.
struct Connection {
    listener: isize,
    client: isize,
    accepted: isize,
}

impl Connection {
    /// `SetUp`: a listener bound to the loopback address of `family`, a client
    /// whose nonblocking `connect` has completed, and the accepted connection.
    fn new(m: &mut User, family: usize) -> Connection {
        let listener = syscall(SOCKET, &[family, SOCK_STREAM | SOCK_NONBLOCK, 0]);
        let client = syscall(SOCKET, &[family, SOCK_STREAM | SOCK_NONBLOCK, 0]);
        assert!(listener >= 0, "socket() failed: errno={}", -listener);
        assert!(client >= 0, "socket() failed: errno={}", -client);

        // `sockaddr_storage address{}`, with the loopback address of the family.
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

        // `socklen_t size`, which `getsockname` writes back.
        let size_ptr = m.value(size as u32);
        assert_eq!(
            syscall(GETSOCKNAME, &[listener as usize, address.0, size_ptr.0]),
            0
        );
        let size = size_ptr.load() as usize;

        assert_eq!(syscall(LISTEN, &[listener as usize, 1]), 0);

        let result = syscall(CONNECT, &[client as usize, address.0, size]);
        if result < 0 {
            assert_eq!(result, -EINPROGRESS, "connect() failed: errno={}", -result);
        }
        wait(m, client, POLLOUT);

        // `int error = -1; socklen_t error_size = sizeof(error);`
        let error = m.room::<i32>(1);
        let error_size = m.value(INT_SIZE);
        error.store(-1);
        assert_eq!(
            syscall(
                GETSOCKOPT,
                &[client as usize, SOL_SOCKET, SO_ERROR, error.0, error_size.0]
            ),
            0
        );
        let error = error.load();
        assert_eq!(error, 0, "connect() did not complete: error={}", error);

        wait(m, listener, POLLIN);

        let accepted = syscall(ACCEPT4, &[listener as usize, 0, 0, SOCK_NONBLOCK]);
        assert!(accepted >= 0, "accept4() failed: errno={}", -accepted);

        // Do not send, recv, repeat connect, or shutdown on the client here:
        // any of these could conceal a missing connection-completion handoff.
        Connection {
            listener,
            client,
            accepted,
        }
    }
}

impl Drop for Connection {
    /// `~TcpConnectCompletion`, which destroys `accepted_`, `client_` and then
    /// `listener_`.
    fn drop(&mut self) {
        syscall(CLOSE, &[self.accepted as usize]);
        syscall(CLOSE, &[self.client as usize]);
        syscall(CLOSE, &[self.listener as usize]);
    }
}

/// `FirstPeerDataIsReadableWithoutClientSend`.
fn first_peer_data_is_readable_without_client_send(m: &mut User, family: usize) {
    let connection = Connection::new(m, family);
    let payload = m.bytes(&PAYLOAD);
    let sent = syscall(
        SENDTO,
        &[
            connection.accepted as usize,
            payload.0,
            PAYLOAD.len(),
            MSG_NOSIGNAL,
            0,
            0,
        ],
    );
    assert_eq!(
        sent,
        PAYLOAD.len() as isize,
        "send() failed: errno={}",
        -sent
    );

    wait(m, connection.client, POLLIN);

    // `char received[sizeof(payload)]{}`.
    let received = m.value([0u8; PAYLOAD.len()]);
    let mut total = 0;
    while total < PAYLOAD.len() {
        wait(m, connection.client, POLLIN);
        let count = syscall(
            RECVFROM,
            &[
                connection.client as usize,
                received.field::<u8>(total).0,
                PAYLOAD.len() - total,
                0,
                0,
                0,
            ],
        );
        assert!(count > 0, "recv() failed: errno={}", -count);
        total += count as usize;
    }
    assert_eq!(received.load(), PAYLOAD);
}

/// `FirstPeerFinIsReadableWithoutClientSend`.
fn first_peer_fin_is_readable_without_client_send(m: &mut User, family: usize) {
    let connection = Connection::new(m, family);
    assert_eq!(
        syscall(SHUTDOWN, &[connection.accepted as usize, SHUT_WR]),
        0
    );

    let events = wait(m, connection.client, POLLIN | POLLRDHUP);
    assert_ne!(events & POLLIN, 0);
    assert_ne!(events & POLLRDHUP, 0);
    assert_eq!(
        events & (POLLERR | POLLHUP),
        0,
        "peer half-close is not full hangup"
    );

    // `char byte`, which both `recv`s leave alone: each reports the EOF.
    let byte = m.room::<u8>(1);
    let count = syscall(RECVFROM, &[connection.client as usize, byte.0, 1, 0, 0, 0]);
    assert_eq!(count, 0, "recv() failed: errno={}", -count);

    // EOF is level-triggered, including after the application consumes it.
    wait(m, connection.client, POLLIN);
    assert_eq!(
        syscall(RECVFROM, &[connection.client as usize, byte.0, 1, 0, 0, 0]),
        0
    );
}

pub fn main() {
    let mut m = User::new(0x8000);
    for family in [AF_INET, AF_INET6] {
        first_peer_data_is_readable_without_client_send(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        first_peer_fin_is_readable_without_client_send(&mut m, family);
    }
    exit_group(0)
}
