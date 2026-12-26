//! DragonOS, `tcp_listen_backlog.cc`: a listening TCP socket admits the
//! backlog that `listen` was given. `backlog + 1` connections that are made
//! before the first `accept` are all accepted, and the next `accept4` fails
//! with `EAGAIN`; and `listen` with a backlog of 4096, repeated eight times
//! on each of eight sockets that no connection reaches, succeeds.
//! From `tcp_listen_backlog.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const POLL: usize = 7;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const BIND: usize = 49;
const LISTEN: usize = 50;
const GETSOCKNAME: usize = 51;
const GETPEERNAME: usize = 52;
const GETSOCKOPT: usize = 55;
const ACCEPT4: usize = 288;

// Errors.
const EINPROGRESS: isize = 115;
const EAGAIN: isize = 11;

// Address families, socket types, and socket options.
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const SOCK_STREAM: usize = 1;
const SOCK_NONBLOCK: usize = 0x800;
const SOL_SOCKET: usize = 1;
const SO_ERROR: usize = 4;

// What `struct pollfd` asks for, and the timeout of the test's polls.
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
/// A zeroed `sockaddr_storage`, which `peer{}` is.
const ZERO_STORAGE: [u8; SOCKADDR_STORAGE] = [0; SOCKADDR_STORAGE];

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6.
const POLLFD_SIZE: usize = 8;
const FD: usize = 0;
const EVENTS: usize = 4;
const REVENTS: usize = 6;

/// `sizeof(int)`, which `getsockopt` reports for `SO_ERROR`.
const INT_SIZE: u32 = 4;

/// The backlog of the allocation test, whose slots no connection reaches.
const LARGE_BACKLOG: usize = 4096;
/// The largest case: a listener, `backlog + 1` clients, and as many accepted
/// connections.
const MAX_DESCRIPTORS: usize = 2 * 256 + 3;

/// `Descriptors`: the descriptors that a test case has made, in the order in
/// which `~Descriptors` closes them.
struct Descriptors<const N: usize> {
    values: [isize; N],
    len: usize,
}

impl<const N: usize> Descriptors<N> {
    fn new() -> Self {
        Descriptors {
            values: [-1; N],
            len: 0,
        }
    }

    /// `Add`: keeps `fd` when it is one, and returns it.
    fn add(&mut self, fd: isize) -> isize {
        if fd >= 0 {
            self.values[self.len] = fd;
            self.len += 1;
        }
        fd
    }

    /// `~Descriptors`.
    fn close_all(&self) {
        for &fd in &self.values[..self.len] {
            syscall(CLOSE, &[fd as usize]);
        }
    }
}

/// `TcpListenBacklogAllocation.RepeatedLargeBacklogNeedsNoChildren`.
fn repeated_large_backlog_needs_no_children(m: &mut User) {
    let mut descriptors = Descriptors::<8>::new();
    // No connection demand: this should only allocate a small number of idle
    // slots, not 8 * 4097 complete TCP receive/transmit buffer pairs.
    for _ in 0..8 {
        let listener = descriptors.add(syscall(SOCKET, &[AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0]));
        assert!(listener >= 0, "socket() failed: errno={}", -listener);
        // `sockaddr_in address{}`, with the loopback address.
        let address = m.room::<u8>(SOCKADDR_IN);
        address.field::<u16>(SA_FAMILY).store(AF_INET as u16);
        address.at(SIN_ADDR).put(&INADDR_LOOPBACK);
        assert_eq!(
            syscall(BIND, &[listener as usize, address.0, SOCKADDR_IN]),
            0
        );
        for _ in 0..8 {
            assert_eq!(syscall(LISTEN, &[listener as usize, LARGE_BACKLOG]), 0);
        }
    }
    descriptors.close_all();
}

/// `IPv4AndIPv6/TcpListenBacklog.AdmitsRequestedCapacityBeforeAnyAccept`.
fn admits_requested_capacity_before_any_accept(m: &mut User, family: usize, backlog: usize) {
    let mut descriptors = Descriptors::<MAX_DESCRIPTORS>::new();
    let listener = descriptors.add(syscall(SOCKET, &[family, SOCK_STREAM | SOCK_NONBLOCK, 0]));
    assert!(listener >= 0, "socket() failed: errno={}", -listener);

    // `sockaddr_storage storage{}`, with the loopback address of the family.
    let storage = m.room::<u8>(SOCKADDR_STORAGE);
    storage.field::<u16>(SA_FAMILY).store(family as u16);
    let size = if family == AF_INET {
        storage.at(SIN_ADDR).put(&INADDR_LOOPBACK);
        SOCKADDR_IN
    } else {
        // `in6addr_loopback`, which is `::1`.
        storage.at(SIN6_ADDR + 15).store(1);
        SOCKADDR_IN6
    };
    assert_eq!(syscall(BIND, &[listener as usize, storage.0, size]), 0);

    // `socklen_t size`, which `getsockname` writes back.
    let size_ptr = m.value(size as u32);
    assert_eq!(
        syscall(GETSOCKNAME, &[listener as usize, storage.0, size_ptr.0]),
        0
    );
    let size = size_ptr.load() as usize;

    assert_eq!(syscall(LISTEN, &[listener as usize, backlog]), 0);

    // What each connection, and each accept, fills in.
    let event = m.room::<u8>(POLLFD_SIZE);
    let error = m.room::<i32>(1);
    let length = m.room::<u32>(1);
    let peer = m.room::<u8>(SOCKADDR_STORAGE);
    let peer_length = m.room::<u32>(1);

    for index in 0..=backlog {
        let client = descriptors.add(syscall(SOCKET, &[family, SOCK_STREAM | SOCK_NONBLOCK, 0]));
        assert!(client >= 0, "socket() failed: errno={}", -client);
        let connected = syscall(CONNECT, &[client as usize, storage.0, size]);
        if connected < 0 {
            assert_eq!(connected, -EINPROGRESS, "connection {index}");
        }
        // `pollfd event{client, POLLOUT, 0}`.
        event.field::<i32>(FD).store(client as i32);
        event.field::<i16>(EVENTS).store(POLLOUT);
        event.field::<i16>(REVENTS).store(0);
        assert_eq!(
            syscall(POLL, &[event.0, 1, TIMEOUT]),
            1,
            "connection {index}"
        );
        // `int error = -1; socklen_t length = sizeof(error);`
        error.store(-1);
        length.store(INT_SIZE);
        assert_eq!(
            syscall(
                GETSOCKOPT,
                &[client as usize, SOL_SOCKET, SO_ERROR, error.0, length.0]
            ),
            0
        );
        assert_eq!(error.load(), 0, "connection {index}");
        // `sockaddr_storage peer{}; length = sizeof(peer);`
        peer.put(&ZERO_STORAGE);
        peer_length.store(SOCKADDR_STORAGE as u32);
        assert_eq!(
            syscall(GETPEERNAME, &[client as usize, peer.0, peer_length.0]),
            0
        );
    }

    // Do not infer server admission solely from the client SYN/SYN-ACK path:
    // every advertised slot must eventually yield a real accepted connection.
    for index in 0..=backlog {
        // `pollfd event{listener, POLLIN, 0}`.
        event.field::<i32>(FD).store(listener as i32);
        event.field::<i16>(EVENTS).store(POLLIN);
        event.field::<i16>(REVENTS).store(0);
        assert_eq!(syscall(POLL, &[event.0, 1, TIMEOUT]), 1, "accept {index}");
        let accepted = descriptors.add(syscall(ACCEPT4, &[listener as usize, 0, 0, SOCK_NONBLOCK]));
        assert!(accepted >= 0, "accept4() failed: errno={}", -accepted);
    }

    // `descriptors.Add(..)` keeps nothing here, since the call fails.
    let extra = descriptors.add(syscall(ACCEPT4, &[listener as usize, 0, 0, SOCK_NONBLOCK]));
    assert_eq!(extra, -EAGAIN);

    descriptors.close_all();
}

pub fn main() {
    let mut m = User::new(0x8000);
    repeated_large_backlog_needs_no_children(&mut m);
    for (family, backlog) in [
        (AF_INET, 32),
        (AF_INET, 256),
        (AF_INET6, 32),
        (AF_INET6, 256),
    ] {
        admits_requested_capacity_before_any_accept(&mut m, family, backlog);
    }
    exit_group(0)
}
