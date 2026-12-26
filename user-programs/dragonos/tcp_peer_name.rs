//! DragonOS, `tcp_peer_name.cc`: a peer query reports the live TCP transport
//! without consuming its errors or acknowledging a completed nonblocking
//! `connect`. A fresh, bound or listening socket, and one whose `connect` is
//! still pending, have no peer (`ENOTCONN`); a completed handshake reports the
//! destination but leaves the `connect` to be confirmed; a refused or reset
//! handshake reports its error once; after a reset there is no peer, even while
//! buffered data can still be read; `SHUT_RD` or `SHUT_WR` keep the peer until
//! the full close, for `AF_INET` and `AF_INET6`.
//! From `tcp_peer_name.cc`.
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
const GETPEERNAME: usize = 52;
const SETSOCKOPT: usize = 54;
const GETSOCKOPT: usize = 55;
const ACCEPT4: usize = 288;
const CLOCK_GETTIME: usize = 228;
const CLOCK_NANOSLEEP: usize = 230;

// Errors.
const ECONNABORTED: isize = 103;
const ECONNRESET: isize = 104;
const EISCONN: isize = 106;
const ENOTCONN: isize = 107;
const ECONNREFUSED: isize = 111;
const EALREADY: isize = 114;
const EINPROGRESS: isize = 115;

// Address families, protocols, socket types, and socket options.
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const SOCK_STREAM: usize = 1;
const SOCK_NONBLOCK: usize = 0x800;
const SOL_SOCKET: usize = 1;
const SO_ERROR: usize = 4;
const SO_LINGER: usize = 13;
const IPPROTO_IP: usize = 0;
const IPPROTO_IPV6: usize = 41;
const IP_MTU: usize = 14;
const IPV6_MTU: usize = 24;
const MSG_DONTWAIT: usize = 0x40;
const MSG_NOSIGNAL: usize = 0x4000;
const SHUT_RD: usize = 0;
const SHUT_WR: usize = 1;

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6; 8 bytes.
const POLLFD_SIZE: usize = 8;
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;
const POLLIN: i16 = 0x001;
const POLLOUT: i16 = 0x004;
const POLLERR: i16 = 0x008;

/// `struct sockaddr`: `sa_family` at 0.
const SA_FAMILY: usize = 0;
/// `struct sockaddr_in`: 16 bytes, `sin_port` at 2, `sin_addr` at 4.
const SOCKADDR_IN: usize = 16;
const SIN_PORT: usize = 2;
const SIN_ADDR: usize = 4;
/// `struct sockaddr_in6`: 28 bytes, `sin6_port` at 2, `sin6_addr` at 8,
/// `sin6_scope_id` at 24.
const SOCKADDR_IN6: usize = 28;
const SIN6_PORT: usize = 2;
const SIN6_ADDR: usize = 8;
const SIN6_SCOPE_ID: usize = 24;
/// `struct sockaddr_storage`: 128 bytes.
const SOCKADDR_STORAGE: usize = 128;
/// A zeroed `sockaddr_storage`, which `sockaddr_storage{}` is.
const ZERO_STORAGE: [u8; SOCKADDR_STORAGE] = [0; SOCKADDR_STORAGE];

/// `htonl(INADDR_LOOPBACK)`: 127.0.0.1, in network byte order.
const INADDR_LOOPBACK: [u8; 4] = [127, 0, 0, 1];
/// `in6addr_loopback`: `::1`, 16 bytes in network byte order.
const IN6ADDR_LOOPBACK: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

/// `sizeof(int)`, which `getsockopt` reports for `SO_ERROR` and the MTU.
const INT_SIZE: u32 = 4;
/// `struct linger`: `l_onoff` at 0, `l_linger` at 4; 8 bytes.
const LINGER_SIZE: usize = 8;

/// The `poll` timeout of `Wait`.
const TIMEOUT: usize = 3000;
/// The `poll` timeout of `PendingSynDoesNotExposeDestination`.
const SYN_TIMEOUT: usize = 20;

/// `CLOCK_MONOTONIC`, the clock of `std::chrono::steady_clock`.
const CLOCK_MONOTONIC: usize = 1;
/// `CLOCK_REALTIME`, which `clock_nanosleep` sleeps on.
const CLOCK_REALTIME: usize = 0;
/// `std::chrono::seconds(3)`, in nanoseconds.
const DEADLINE_NS: i64 = 3_000_000_000;
/// `std::chrono::milliseconds(1)`, in nanoseconds.
const PAUSE_NS: i64 = 1_000_000;

/// `std::chrono::steady_clock::now()`: `clock_gettime(CLOCK_MONOTONIC, ..)`,
/// in nanoseconds.
fn now_ns(spec: UPtr<[i64; 2]>) -> i64 {
    assert_eq!(syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, spec.0]), 0);
    let [sec, nsec] = spec.load();
    sec * 1_000_000_000 + nsec
}

/// The fixture: `listener_`, `client_`, `peer_`, `destination_` and `size_`;
/// `SetUp` in `new`, `TearDown` in `drop`.
struct Fixture {
    listener: isize,
    client: isize,
    peer: isize,
    destination: UPtr<u8>,
    size: usize,
}

impl Fixture {
    /// `SetUp`.
    fn new(m: &mut User, family: usize) -> Self {
        let listener = syscall(SOCKET, &[family, SOCK_STREAM | SOCK_NONBLOCK, 0]);
        let client = syscall(SOCKET, &[family, SOCK_STREAM | SOCK_NONBLOCK, 0]);
        assert!(
            listener >= 0,
            "socket(listener) failed: errno={}",
            -listener
        );
        assert!(client >= 0, "socket(client) failed: errno={}", -client);

        let destination = m.room::<u8>(SOCKADDR_STORAGE);
        destination.put(&ZERO_STORAGE);
        destination.field::<u16>(SA_FAMILY).store(family as u16);
        let size = if family == AF_INET {
            destination.at(SIN_ADDR).put(&INADDR_LOOPBACK);
            SOCKADDR_IN
        } else {
            destination.at(SIN6_ADDR).put(&IN6ADDR_LOOPBACK);
            SOCKADDR_IN6
        };

        let result = syscall(BIND, &[listener as usize, destination.0, size]);
        assert_eq!(result, 0, "bind() failed: errno={}", -result);

        // `socklen_t size_`, which `getsockname` writes back.
        let length = m.value(size as u32);
        let result = syscall(GETSOCKNAME, &[listener as usize, destination.0, length.0]);
        assert_eq!(result, 0, "getsockname() failed: errno={}", -result);
        let size = length.load() as usize;

        Fixture {
            listener,
            client,
            peer: -1,
            destination,
            size,
        }
    }
}

impl Drop for Fixture {
    /// `TearDown`: closes `peer_`, `client_` and `listener_`, skipping the
    /// ones that are already `-1`.
    fn drop(&mut self) {
        for fd in [self.peer, self.client, self.listener] {
            if fd >= 0 {
                syscall(CLOSE, &[fd as usize]);
            }
        }
    }
}

/// `Connect()`.
fn connect(f: &Fixture) -> isize {
    syscall(CONNECT, &[f.client as usize, f.destination.0, f.size])
}

/// `Wait`: `pollfd ready{fd, events, 0}`, and `poll(&ready, 1, 3000)` reports
/// one ready descriptor.
fn wait(m: &mut User, fd: isize, events: i16, wanted: i16) {
    let ready = m.room::<u8>(POLLFD_SIZE);
    ready.field::<i32>(POLLFD_FD).store(fd as i32);
    ready.field::<i16>(POLLFD_EVENTS).store(events);
    ready.field::<i16>(POLLFD_REVENTS).store(0);
    let result = syscall(POLL, &[ready.0, 1, TIMEOUT]);
    assert_eq!(result, 1, "poll() failed: errno={}", -result);
    let revents = ready.field::<i16>(POLLFD_REVENTS).load();
    assert_ne!(revents & wanted, 0, "revents={}", revents);
}

/// `NoPeer`: `getpeername` reports `ENOTCONN`.
fn no_peer(m: &mut User, fd: isize) {
    let actual = m.room::<u8>(SOCKADDR_STORAGE);
    actual.put(&ZERO_STORAGE);
    let size = m.value(SOCKADDR_STORAGE as u32);
    let result = syscall(GETPEERNAME, &[fd as usize, actual.0, size.0]);
    assert_eq!(result, -ENOTCONN, "getpeername() failed: errno={}", -result);
}

/// `PeerIs`: `getpeername` reports the family, port and address of `expected`.
fn peer_is(m: &mut User, fd: isize, expected: UPtr<u8>, family: usize) {
    let actual = m.room::<u8>(SOCKADDR_STORAGE);
    actual.put(&ZERO_STORAGE);
    let size = m.value(SOCKADDR_STORAGE as u32);
    let result = syscall(GETPEERNAME, &[fd as usize, actual.0, size.0]);
    assert_eq!(result, 0, "getpeername() failed: errno={}", -result);
    assert_eq!(
        actual.field::<u16>(SA_FAMILY).load(),
        expected.field::<u16>(SA_FAMILY).load()
    );
    if family == AF_INET {
        assert_eq!(
            actual.field::<u16>(SIN_PORT).load(),
            expected.field::<u16>(SIN_PORT).load()
        );
        let mut address = [0u8; 4];
        let mut wanted = [0u8; 4];
        actual.at(SIN_ADDR).get(&mut address);
        expected.at(SIN_ADDR).get(&mut wanted);
        assert_eq!(address, wanted);
        assert_eq!(size.load(), SOCKADDR_IN as u32);
    } else {
        assert_eq!(
            actual.field::<u16>(SIN6_PORT).load(),
            expected.field::<u16>(SIN6_PORT).load()
        );
        let mut address = [0u8; 16];
        let mut wanted = [0u8; 16];
        actual.at(SIN6_ADDR).get(&mut address);
        expected.at(SIN6_ADDR).get(&mut wanted);
        assert_eq!(address, wanted);
        assert_eq!(
            actual.field::<u32>(SIN6_SCOPE_ID).load(),
            expected.field::<u32>(SIN6_SCOPE_ID).load()
        );
        assert_eq!(size.load(), SOCKADDR_IN6 as u32);
    }
}

/// `ErrorIs`: `SO_ERROR` reports `expected`.
fn error_is(m: &mut User, client: isize, expected: i32) {
    let error = m.room::<i32>(1);
    error.store(-1);
    let size = m.value(INT_SIZE);
    let result = syscall(
        GETSOCKOPT,
        &[client as usize, SOL_SOCKET, SO_ERROR, error.0, size.0],
    );
    assert_eq!(result, 0, "getsockopt(SO_ERROR) failed: errno={}", -result);
    assert_eq!(error.load(), expected);
}

/// `Open`: `listen`, a nonblocking `connect`, the accepted `peer_`, and the
/// client's readiness to write.
fn open(m: &mut User, f: &mut Fixture) {
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 2]), 0);
    let result = connect(f);
    assert_eq!(result, -EINPROGRESS, "connect() failed: errno={}", -result);
    wait(m, f.listener, POLLIN, POLLIN);
    f.peer = syscall(ACCEPT4, &[f.listener as usize, 0, 0, SOCK_NONBLOCK]);
    assert!(f.peer >= 0, "accept4() failed: errno={}", -f.peer);
    wait(m, f.client, POLLOUT, POLLOUT);
}

/// `ResetPeer`: `SO_LINGER{1, 0}` on `peer_`, its close, and the client's
/// `POLLERR`.
fn reset_peer(m: &mut User, f: &mut Fixture) {
    let reset = m.value([1u32, 0u32]);
    let result = syscall(
        SETSOCKOPT,
        &[f.peer as usize, SOL_SOCKET, SO_LINGER, reset.0, LINGER_SIZE],
    );
    assert_eq!(result, 0, "setsockopt(SO_LINGER) failed: errno={}", -result);
    syscall(CLOSE, &[f.peer as usize]);
    f.peer = -1;
    wait(m, f.client, 0, POLLERR);
}

/// `FreshBoundAndListeningHaveNoPeer`.
fn fresh_bound_and_listening_have_no_peer(m: &mut User, family: usize) {
    let f = Fixture::new(m, family);
    no_peer(m, f.client);
    no_peer(m, f.listener);
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 1]), 0);
    no_peer(m, f.listener);
}

/// `PendingSynDoesNotExposeDestination`.
fn pending_syn_does_not_expose_destination(m: &mut User, family: usize) {
    let f = Fixture::new(m, family);
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 0]), 0);
    let blocker = syscall(SOCKET, &[family, SOCK_STREAM, 0]);
    assert!(blocker >= 0, "socket(blocker) failed: errno={}", -blocker);
    let result = syscall(CONNECT, &[blocker as usize, f.destination.0, f.size]);
    assert_eq!(result, 0, "connect(blocker) failed: errno={}", -result);
    let result = connect(&f);
    assert_eq!(result, -EINPROGRESS, "connect() failed: errno={}", -result);

    // `pollfd pending{client_.get(), POLLOUT, 0};`
    let pending = m.room::<u8>(POLLFD_SIZE);
    pending.field::<i32>(POLLFD_FD).store(f.client as i32);
    pending.field::<i16>(POLLFD_EVENTS).store(POLLOUT);
    pending.field::<i16>(POLLFD_REVENTS).store(0);
    assert_eq!(
        syscall(POLL, &[pending.0, 1, SYN_TIMEOUT]),
        0,
        "backlog must hold SYN_SENT"
    );

    no_peer(m, f.client);

    // `int mtu = 0; socklen_t size = sizeof(mtu);`
    let mtu = m.room::<i32>(1);
    mtu.store(0);
    let size = m.value(INT_SIZE);
    let level = if family == AF_INET {
        IPPROTO_IP
    } else {
        IPPROTO_IPV6
    };
    let option = if family == AF_INET { IP_MTU } else { IPV6_MTU };
    let result = syscall(
        GETSOCKOPT,
        &[f.client as usize, level, option, mtu.0, size.0],
    );
    assert_eq!(result, 0, "getsockopt(MTU) failed: errno={}", -result);
    assert!(mtu.load() > 0);
    error_is(m, f.client, 0);
    let result = connect(&f);
    assert_eq!(result, -EALREADY, "connect() failed: errno={}", -result);

    // `~Fd blocker`, before `TearDown`.
    syscall(CLOSE, &[blocker as usize]);
}

/// `CompletedHandshakeQueryDoesNotConfirmConnect`.
fn completed_handshake_query_does_not_confirm_connect(m: &mut User, family: usize) {
    let mut f = Fixture::new(m, family);
    open(m, &mut f);
    peer_is(m, f.client, f.destination, family);
    peer_is(m, f.client, f.destination, family);

    // `sockaddr_storage source{}; socklen_t size = sizeof(source);`
    let source = m.room::<u8>(SOCKADDR_STORAGE);
    source.put(&ZERO_STORAGE);
    let size = m.value(SOCKADDR_STORAGE as u32);
    let result = syscall(GETSOCKNAME, &[f.client as usize, source.0, size.0]);
    assert_eq!(result, 0, "getsockname() failed: errno={}", -result);
    peer_is(m, f.peer, source, family);
    let result = connect(&f);
    assert_eq!(result, 0, "connect() failed: errno={}", -result);
    let result = connect(&f);
    assert_eq!(result, -EISCONN, "connect() failed: errno={}", -result);
}

/// `RefusedHandshakeQueryDoesNotConsumeError`.
fn refused_handshake_query_does_not_consume_error(m: &mut User, family: usize) {
    let mut f = Fixture::new(m, family);
    let result = connect(&f);
    assert_eq!(result, -EINPROGRESS, "connect() failed: errno={}", -result);
    wait(m, f.client, 0, POLLERR);
    no_peer(m, f.client);
    no_peer(m, f.client);
    error_is(m, f.client, ECONNREFUSED as i32);
    no_peer(m, f.client);
    error_is(m, f.client, 0);
    let result = connect(&f);
    assert_eq!(result, -ECONNABORTED, "connect() failed: errno={}", -result);
    no_peer(m, f.client);
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 1]), 0);
    let result = connect(&f);
    assert_eq!(result, -EINPROGRESS, "connect() failed: errno={}", -result);
    wait(m, f.listener, POLLIN, POLLIN);
    f.peer = syscall(ACCEPT4, &[f.listener as usize, 0, 0, SOCK_NONBLOCK]);
    assert!(f.peer >= 0, "accept4() failed: errno={}", -f.peer);
    wait(m, f.client, POLLOUT, POLLOUT);
    peer_is(m, f.client, f.destination, family);
}

/// `ResetQueryDoesNotConsumeSocketError`.
fn reset_query_does_not_consume_socket_error(m: &mut User, family: usize) {
    let mut f = Fixture::new(m, family);
    open(m, &mut f);
    reset_peer(m, &mut f);
    no_peer(m, f.client);
    no_peer(m, f.client);
    error_is(m, f.client, ECONNRESET as i32);
    no_peer(m, f.client);
    error_is(m, f.client, 0);
}

/// `ResetQueryDoesNotConsumeReceiveError`.
fn reset_query_does_not_consume_receive_error(m: &mut User, family: usize) {
    let mut f = Fixture::new(m, family);
    open(m, &mut f);
    reset_peer(m, &mut f);
    no_peer(m, f.client);
    let byte = m.room::<u8>(1);
    let result = syscall(
        RECVFROM,
        &[f.client as usize, byte.0, 1, MSG_DONTWAIT, 0, 0],
    );
    assert_eq!(result, -ECONNRESET, "recv() failed: errno={}", -result);
    no_peer(m, f.client);
    error_is(m, f.client, 0);
}

/// `ResetAfterConnectConfirmationHasNoPeer`.
fn reset_after_connect_confirmation_has_no_peer(m: &mut User, family: usize) {
    let mut f = Fixture::new(m, family);
    open(m, &mut f);
    let result = connect(&f);
    assert_eq!(result, 0, "connect() failed: errno={}", -result);
    let result = connect(&f);
    assert_eq!(result, -EISCONN, "connect() failed: errno={}", -result);
    peer_is(m, f.client, f.destination, family);
    reset_peer(m, &mut f);
    no_peer(m, f.client);
    error_is(m, f.client, ECONNRESET as i32);
    no_peer(m, f.client);
}

/// `ResetPeerQueryPreservesBufferedDataAndReset`.
fn reset_peer_query_preserves_buffered_data_and_reset(m: &mut User, family: usize) {
    let mut f = Fixture::new(m, family);
    open(m, &mut f);

    // `const char payload[] = "before reset";`
    let payload = m.bytes(b"before reset\0");
    let result = syscall(
        SENDTO,
        &[f.peer as usize, payload.0, 13, MSG_NOSIGNAL, 0, 0],
    );
    assert_eq!(result, 13, "send() failed: errno={}", -result);
    wait(m, f.client, POLLIN, POLLIN);
    reset_peer(m, &mut f);
    no_peer(m, f.client);

    // `char received[sizeof(payload)]{};`
    let received = m.room::<u8>(13);
    received.put(&[0u8; 13]);
    let result = syscall(
        RECVFROM,
        &[f.client as usize, received.0, 13, MSG_DONTWAIT, 0, 0],
    );
    assert_eq!(result, 13, "recv() failed: errno={}", -result);
    let mut bytes = [0u8; 13];
    received.get(&mut bytes);
    assert_eq!(bytes, *b"before reset\0");
    no_peer(m, f.client);

    let result = syscall(
        RECVFROM,
        &[f.client as usize, received.0, 13, MSG_DONTWAIT, 0, 0],
    );
    assert_eq!(result, -ECONNRESET, "recv() failed: errno={}", -result);
    no_peer(m, f.client);
    error_is(m, f.client, 0);
}

/// `ReadShutdownPreservesPeer`.
fn read_shutdown_preserves_peer(m: &mut User, family: usize) {
    let mut f = Fixture::new(m, family);
    open(m, &mut f);
    assert_eq!(syscall(SHUTDOWN, &[f.client as usize, SHUT_RD]), 0);
    peer_is(m, f.client, f.destination, family);
}

/// `FinWaitAndCloseWaitPreservePeerUntilFullClose`.
fn fin_wait_and_close_wait_preserve_peer_until_full_close(m: &mut User, family: usize) {
    let mut f = Fixture::new(m, family);
    open(m, &mut f);
    assert_eq!(syscall(SHUTDOWN, &[f.client as usize, SHUT_WR]), 0);
    peer_is(m, f.client, f.destination, family);
    wait(m, f.peer, POLLIN, POLLIN);

    // `char byte;`
    let byte = m.room::<u8>(1);
    let result = syscall(RECVFROM, &[f.peer as usize, byte.0, 1, MSG_DONTWAIT, 0, 0]);
    assert_eq!(result, 0, "recv() failed: errno={}", -result);

    // `sockaddr_storage source{}; socklen_t size = sizeof(source);`
    let source = m.room::<u8>(SOCKADDR_STORAGE);
    source.put(&ZERO_STORAGE);
    let size = m.value(SOCKADDR_STORAGE as u32);
    let result = syscall(GETSOCKNAME, &[f.client as usize, source.0, size.0]);
    assert_eq!(result, 0, "getsockname() failed: errno={}", -result);
    peer_is(m, f.peer, source, family);
    assert_eq!(syscall(SHUTDOWN, &[f.peer as usize, SHUT_WR]), 0);
    wait(m, f.client, POLLIN, POLLIN);

    let result = syscall(
        RECVFROM,
        &[f.client as usize, byte.0, 1, MSG_DONTWAIT, 0, 0],
    );
    assert_eq!(result, 0, "recv() failed: errno={}", -result);

    // `const auto end = std::chrono::steady_clock::now() + seconds(3);`
    let spec = m.value([0i64; 2]);
    let end = now_ns(spec) + DEADLINE_NS;
    let actual = m.room::<u8>(SOCKADDR_STORAGE);
    let length = m.value(SOCKADDR_STORAGE as u32);
    let pause = m.value([0i64, PAUSE_NS]);
    loop {
        // `sockaddr_storage actual{}; socklen_t length = sizeof(actual);`
        actual.put(&ZERO_STORAGE);
        length.store(SOCKADDR_STORAGE as u32);
        let result = syscall(GETPEERNAME, &[f.client as usize, actual.0, length.0]);
        if result < 0 {
            assert_eq!(result, -ENOTCONN, "getpeername() failed: errno={}", -result);
            break;
        }
        assert!(now_ns(spec) < end);
        // `std::this_thread::sleep_for(std::chrono::milliseconds(1))`.
        syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, pause.0, pause.0]);
    }
    no_peer(m, f.client);
}

pub fn main() {
    let mut m = User::new(0x8000);
    for family in [AF_INET, AF_INET6] {
        fresh_bound_and_listening_have_no_peer(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        pending_syn_does_not_expose_destination(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        completed_handshake_query_does_not_confirm_connect(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        refused_handshake_query_does_not_consume_error(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        reset_query_does_not_consume_socket_error(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        reset_query_does_not_consume_receive_error(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        reset_after_connect_confirmation_has_no_peer(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        reset_peer_query_preserves_buffered_data_and_reset(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        read_shutdown_preserves_peer(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        fin_wait_and_close_wait_preserve_peer_until_full_close(&mut m, family);
    }
    exit_group(0)
}
