//! DragonOS, `tcp_relisten.cc`: a TCP listener keeps the connections that are
//! pending when it listens again. Repeated `listen` and a shrink to zero keep
//! them; a grow from zero admits several connections; a zero backlog admits no
//! second connection; large and negative backlogs are clamped; a connected
//! socket refuses `listen` with `EINVAL`; and the listener keeps working after
//! pending connections are reset while it shrank.
//! From `tcp_relisten.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const POLL: usize = 7;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const BIND: usize = 49;
const LISTEN: usize = 50;
const GETSOCKNAME: usize = 51;
const SETSOCKOPT: usize = 54;
const GETSOCKOPT: usize = 55;
const ACCEPT4: usize = 288;
const CLOCK_GETTIME: usize = 228;

// Errors.
const EAGAIN: isize = 11;
const EINVAL: isize = 22;
const ECONNABORTED: isize = 103;
const ECONNRESET: isize = 104;
const EINPROGRESS: isize = 115;

// Address families, socket types and options.
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const SOCK_STREAM: usize = 1;
const SOCK_NONBLOCK: usize = 0x800;
const SOL_SOCKET: usize = 1;
const SO_ERROR: usize = 4;
const SO_LINGER: usize = 13;
const MSG_NOSIGNAL: usize = 0x4000;

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6.
const POLLFD_SIZE: usize = 8;
const FD: usize = 0;
const EVENTS: usize = 4;
const REVENTS: usize = 6;
const POLLIN: i16 = 0x001;
const POLLOUT: i16 = 0x004;

/// `struct sockaddr`: `sa_family` at 0.
const SA_FAMILY: usize = 0;
/// `struct sockaddr_in`: 16 bytes, `sin_port` at 2, `sin_addr` at 4.
const SOCKADDR_IN: usize = 16;
const SIN_ADDR: usize = 4;
/// `struct sockaddr_in6`: 28 bytes, `sin6_port` at 2, `sin6_addr` at 8.
const SOCKADDR_IN6: usize = 28;
const SIN6_ADDR: usize = 8;
/// `struct sockaddr_storage`: 128 bytes.
const SOCKADDR_STORAGE: usize = 128;

/// `htonl(INADDR_LOOPBACK)`: 127.0.0.1, in network byte order.
const INADDR_LOOPBACK: [u8; 4] = [127, 0, 0, 1];
/// `in6addr_loopback`: `::1`, 16 bytes in network byte order.
const IN6ADDR_LOOPBACK: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

/// `struct linger`: `l_onoff` at 0, `l_linger` at 4; 8 bytes.
const LINGER_SIZE: usize = 8;
const L_ONOFF: usize = 0;
const L_LINGER: usize = 4;

/// The most descriptors that one case owns is 13, in
/// `GrowAgainAfterPendingShrink`: the listener, six clients and six accepted
/// connections.
const MAX_FDS: usize = 16;

/// `CLOCK_MONOTONIC`, the clock of `std::chrono::steady_clock`.
const CLOCK_MONOTONIC: usize = 1;
/// `std::chrono::seconds(2)`.
const DEADLINE_NS: i64 = 2_000_000_000;

/// `steady_clock::now()`: `clock_gettime(CLOCK_MONOTONIC, ..)`, in nanoseconds.
fn now_ns(spec: UPtr<[i64; 2]>) -> i64 {
    assert_eq!(syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, spec.0]), 0);
    let [sec, nsec] = spec.load();
    sec * 1_000_000_000 + nsec
}

/// `ceil<milliseconds>(deadline - steady_clock::now()).count()`, as an `int`.
fn remaining_ms(spec: UPtr<[i64; 2]>, deadline: i64) -> i32 {
    let diff = deadline - now_ns(spec);
    let ms = if diff >= 0 {
        (diff + 999_999) / 1_000_000
    } else {
        -((-diff) / 1_000_000)
    };
    ms as i32
}

/// `struct pollfd{fd, events, 0}` in the `i`-th place of `buffer`.
fn set_pollfd(buffer: UPtr<u8>, i: usize, fd: i32, events: i16) {
    let at = buffer.at(i * POLLFD_SIZE);
    at.field::<i32>(FD).store(fd);
    at.field::<i16>(EVENTS).store(events);
    at.field::<i16>(REVENTS).store(0);
}

/// The fixture of the test: `SetUp` in `new`, `TearDown` in `close`.
struct Fixture {
    /// `std::vector<int> fds`, which `TearDown` closes in reverse order.
    fds: [isize; MAX_FDS],
    fds_len: usize,
    listener: isize,
    family: usize,
    /// `sockaddr_storage address`.
    address: UPtr<u8>,
    /// `socklen_t length`.
    length: UPtr<u32>,
    /// The `pollfd` and the values that `Connect` and `AcceptData` use.
    pollfd: UPtr<u8>,
    error: UPtr<i32>,
    n: UPtr<u32>,
    byte: UPtr<u8>,
    /// `linger reset{1, 0}`.
    linger: UPtr<u8>,
    /// The `timespec` that `steady_clock::now()` fills.
    spec: UPtr<[i64; 2]>,
    x: UPtr<u8>,
    y: UPtr<u8>,
}

impl Fixture {
    /// `Socket(nonblock)`: a stream socket, which `TearDown` closes.
    fn socket(&mut self, nonblock: bool) -> isize {
        let flags = SOCK_STREAM | if nonblock { SOCK_NONBLOCK } else { 0 };
        let fd = syscall(SOCKET, &[self.family, flags, 0]);
        if fd >= 0 {
            self.fds[self.fds_len] = fd;
            self.fds_len += 1;
        }
        fd
    }

    /// `SetUp`.
    fn new(m: &mut User, param: usize) -> Self {
        // `sockaddr_storage address{}` and `socklen_t length`.
        let address = m.room::<u8>(SOCKADDR_STORAGE);
        address.put(&[0; SOCKADDR_STORAGE]);
        let length = m.value(0u32);
        let pollfd = m.room::<u8>(POLLFD_SIZE);
        let error = m.value(-1i32);
        let n = m.value(4u32);
        let byte = m.room::<u8>(1);
        let linger = m.room::<u8>(LINGER_SIZE);
        let spec = m.value([0i64; 2]);
        let x = m.bytes(b"x");
        let y = m.bytes(b"y");
        let mut fixture = Fixture {
            fds: [-1; MAX_FDS],
            fds_len: 0,
            listener: -1,
            family: if param & 1 != 0 { AF_INET6 } else { AF_INET },
            address,
            length,
            pollfd,
            error,
            n,
            byte,
            linger,
            spec,
            x,
            y,
        };

        fixture.listener = fixture.socket(true);
        assert!(
            fixture.listener >= 0,
            "socket() failed: errno={}",
            -fixture.listener
        );

        if fixture.family == AF_INET6 {
            fixture
                .address
                .field::<u16>(SA_FAMILY)
                .store(AF_INET6 as u16);
            if param & 2 == 0 {
                fixture.address.at(SIN6_ADDR).put(&IN6ADDR_LOOPBACK);
            }
            fixture.length.store(SOCKADDR_IN6 as u32);
        } else {
            fixture
                .address
                .field::<u16>(SA_FAMILY)
                .store(AF_INET as u16);
            if param & 2 == 0 {
                fixture.address.at(SIN_ADDR).put(&INADDR_LOOPBACK);
            }
            fixture.length.store(SOCKADDR_IN as u32);
        }

        assert_eq!(
            syscall(
                BIND,
                &[
                    fixture.listener as usize,
                    fixture.address.0,
                    fixture.length.load() as usize
                ]
            ),
            0
        );
        assert_eq!(
            syscall(
                GETSOCKNAME,
                &[
                    fixture.listener as usize,
                    fixture.address.0,
                    fixture.length.0
                ]
            ),
            0
        );
        // `SetUp` ends with the loopback address of the family.
        if fixture.family == AF_INET6 {
            fixture.address.at(SIN6_ADDR).put(&IN6ADDR_LOOPBACK);
        } else {
            fixture.address.at(SIN_ADDR).put(&INADDR_LOOPBACK);
        }
        fixture
    }

    /// `fds.push_back(fd)`.
    fn push(&mut self, fd: isize) {
        self.fds[self.fds_len] = fd;
        self.fds_len += 1;
    }

    /// `for (int& owned : fds) if (owned == fd) owned = -1;`
    fn forget(&mut self, fd: isize) {
        for i in 0..self.fds_len {
            if self.fds[i] == fd {
                self.fds[i] = -1;
            }
        }
    }

    /// `TearDown`: `close` of every entry, `-1` included.
    fn close(self) {
        for i in (0..self.fds_len).rev() {
            syscall(CLOSE, &[self.fds[i] as usize]);
        }
    }

    /// `linger reset{1, 0}`.
    fn linger_reset(&mut self) {
        self.linger.field::<i32>(L_ONOFF).store(1);
        self.linger.field::<i32>(L_LINGER).store(0);
    }

    /// `Connect()`: a non-blocking client of the listener.
    fn connect(&mut self) -> isize {
        let fd = self.socket(true);
        assert!(fd >= 0, "socket() failed: errno={}", -fd);
        let result = syscall(
            CONNECT,
            &[fd as usize, self.address.0, self.length.load() as usize],
        );
        assert!(
            result == 0 || result == -EINPROGRESS,
            "connect failed: errno={}",
            -result
        );
        set_pollfd(self.pollfd, 0, fd as i32, POLLOUT);
        assert_eq!(syscall(POLL, &[self.pollfd.0, 1, 2000]), 1);
        // `int error = -1; socklen_t n = sizeof(error);`
        self.error.store(-1);
        self.n.store(4);
        assert_eq!(
            syscall(
                GETSOCKOPT,
                &[fd as usize, SOL_SOCKET, SO_ERROR, self.error.0, self.n.0]
            ),
            0
        );
        assert_eq!(self.error.load(), 0);
        fd
    }

    /// `AcceptData()`.
    fn accept_data(&mut self) {
        set_pollfd(self.pollfd, 0, self.listener as i32, POLLIN);
        assert_eq!(syscall(POLL, &[self.pollfd.0, 1, 2000]), 1);
        let accepted = syscall(ACCEPT4, &[self.listener as usize, 0, 0, SOCK_NONBLOCK]);
        assert!(accepted >= 0, "accept4 failed: errno={}", -accepted);
        self.push(accepted);
        set_pollfd(self.pollfd, 0, accepted as i32, POLLIN);
        assert_eq!(syscall(POLL, &[self.pollfd.0, 1, 2000]), 1);
        // `char byte = 0;`
        self.byte.store(0);
        assert_eq!(
            syscall(RECVFROM, &[accepted as usize, self.byte.0, 1, 0, 0, 0]),
            1
        );
        assert_eq!(self.byte.load(), b'x');
    }

    /// `AcceptAndExchange(peer)`.
    fn accept_and_exchange(&mut self, peer: isize) {
        assert_eq!(
            syscall(SENDTO, &[peer as usize, self.x.0, 1, MSG_NOSIGNAL, 0, 0]),
            1
        );
        self.accept_data();
    }

    /// `Drain(peers)`: feed every peer, then accept every connection.
    fn drain(&mut self, peers: &[isize]) {
        for &peer in peers {
            assert_eq!(
                syscall(SENDTO, &[peer as usize, self.x.0, 1, MSG_NOSIGNAL, 0, 0]),
                1
            );
        }
        for _ in 0..peers.len() {
            self.accept_data();
        }
    }
}

/// `receive_marker(expected)`: accept children until `expected` is delivered.
fn receive_marker(f: &mut Fixture, expected: u8, reset_children: &mut i32) {
    // `const auto deadline = steady_clock::now() + seconds(2);`
    let deadline = now_ns(f.spec) + DEADLINE_NS;
    let mut delivered = false;
    loop {
        // `const int timeout = remaining_ms();`
        let timeout = remaining_ms(f.spec, deadline);
        assert!(timeout > 0, "waiting for {}", expected as char);
        let child = syscall(ACCEPT4, &[f.listener as usize, 0, 0, SOCK_NONBLOCK]);
        if child < 0 {
            if child == -ECONNABORTED {
                continue;
            }
            assert_eq!(child, -EAGAIN);
            if delivered {
                return;
            }
            set_pollfd(f.pollfd, 0, f.listener as i32, POLLIN);
            assert_eq!(
                syscall(POLL, &[f.pollfd.0, 1, timeout as usize]),
                1,
                "waiting for {}",
                expected as char
            );
            continue;
        }
        f.push(child);
        set_pollfd(f.pollfd, 0, child as i32, POLLIN);
        let read_timeout = remaining_ms(f.spec, deadline);
        assert!(read_timeout > 0);
        assert_eq!(syscall(POLL, &[f.pollfd.0, 1, read_timeout as usize]), 1);
        // `char byte = 0;`
        f.byte.store(0);
        let count = syscall(RECVFROM, &[child as usize, f.byte.0, 1, 0, 0, 0]);
        if count == 1 {
            assert!(!delivered);
            assert_eq!(f.byte.load(), expected);
            delivered = true;
        } else {
            assert!(count == 0 || count == -ECONNRESET);
            *reset_children += 1;
            assert!(*reset_children <= 2);
        }
    }
}

/// `TcpRelisten.RepeatedListenPreservesPendingConnection`.
fn repeated_listen_preserves_pending_connection(f: &mut Fixture) {
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 4]), 0);
    let peer = f.connect();
    for _ in 0..3 {
        assert_eq!(
            syscall(LISTEN, &[f.listener as usize, 4]),
            0,
            "listen failed"
        );
    }
    f.accept_and_exchange(peer);
    let peer = f.connect();
    f.accept_and_exchange(peer);
}

/// `TcpRelisten.GrowFromZeroAdmitsMultipleConnections`.
fn grow_from_zero_admits_multiple_connections(f: &mut Fixture) {
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 0]), 0);
    assert_eq!(
        syscall(LISTEN, &[f.listener as usize, 4]),
        0,
        "listen failed"
    );
    let mut peers = [-1isize; 3];
    for peer in &mut peers {
        *peer = f.connect();
    }
    f.drain(&peers);
}

/// `TcpRelisten.ShrinkPreservesPendingConnections`.
fn shrink_preserves_pending_connections(f: &mut Fixture) {
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 4]), 0);
    let mut peers = [-1isize; 3];
    for peer in &mut peers {
        *peer = f.connect();
    }
    assert_eq!(
        syscall(LISTEN, &[f.listener as usize, 0]),
        0,
        "listen failed"
    );
    f.drain(&peers);
    let peer = f.connect();
    f.accept_and_exchange(peer);
}

/// `TcpRelisten.ShrinkEmptyListenerToZero`.
fn shrink_empty_listener_to_zero(f: &mut Fixture) {
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 4]), 0);
    assert_eq!(
        syscall(LISTEN, &[f.listener as usize, 0]),
        0,
        "listen failed"
    );
    let first = f.connect();
    let extra = f.socket(true);
    assert!(extra >= 0, "socket() failed: errno={}", -extra);
    assert_eq!(
        syscall(
            CONNECT,
            &[extra as usize, f.address.0, f.length.load() as usize]
        ),
        -EINPROGRESS
    );
    set_pollfd(f.pollfd, 0, extra as i32, POLLOUT);
    assert_eq!(
        syscall(POLL, &[f.pollfd.0, 1, 150]),
        0,
        "full zero backlog should not admit or reset SYN"
    );
    f.accept_and_exchange(first);
}

/// `TcpRelisten.LargeAndNegativeBacklogAreClamped`.
fn large_and_negative_backlog_are_clamped(f: &mut Fixture) {
    for backlog in [i32::MAX, -1, 65536, 0, 511] {
        assert_eq!(
            syscall(LISTEN, &[f.listener as usize, backlog as usize]),
            0,
            "listen({backlog}) failed"
        );
    }
    let peer = f.connect();
    f.accept_and_exchange(peer);
}

/// `TcpRelisten.RepeatedZeroDoesNotAdmitAnotherConnection`.
fn repeated_zero_does_not_admit_another_connection(f: &mut Fixture) {
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 0]), 0);
    let first = f.connect();
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 0]), 0);
    let extra = f.socket(true);
    assert!(extra >= 0, "socket() failed: errno={}", -extra);
    assert_eq!(
        syscall(
            CONNECT,
            &[extra as usize, f.address.0, f.length.load() as usize]
        ),
        -EINPROGRESS
    );
    set_pollfd(f.pollfd, 0, extra as i32, POLLOUT);
    assert_eq!(syscall(POLL, &[f.pollfd.0, 1, 150]), 0);
    f.accept_and_exchange(first);
}

/// `TcpRelisten.GrowAgainAfterPendingShrink`.
fn grow_again_after_pending_shrink(f: &mut Fixture) {
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 4]), 0);
    let mut peers = [f.connect(), f.connect(), f.connect()];
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 0]), 0);
    f.drain(&peers);
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 4]), 0);
    peers = [f.connect(), f.connect(), f.connect()];
    f.drain(&peers);
}

/// `TcpRelisten.CancelPendingDuringShrink`.
fn cancel_pending_during_shrink(f: &mut Fixture) {
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 4]), 0);
    let cancelled = f.connect();
    let survivor = f.connect();
    let cancelled2 = f.connect();
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 0]), 0);
    for fd in [cancelled, cancelled2] {
        f.linger_reset();
        assert_eq!(
            syscall(
                SETSOCKOPT,
                &[fd as usize, SOL_SOCKET, SO_LINGER, f.linger.0, LINGER_SIZE]
            ),
            0
        );
        assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
        f.forget(fd);
    }
    let mut reset_children = 0;
    assert_eq!(
        syscall(SENDTO, &[survivor as usize, f.x.0, 1, MSG_NOSIGNAL, 0, 0]),
        1
    );
    receive_marker(f, b'x', &mut reset_children);
    let next = f.connect();
    assert_eq!(
        syscall(SENDTO, &[next as usize, f.y.0, 1, MSG_NOSIGNAL, 0, 0]),
        1
    );
    receive_marker(f, b'y', &mut reset_children);
}

/// `TcpRelisten.ConnectedSocketStillRejectsListen`.
fn connected_socket_still_rejects_listen(f: &mut Fixture) {
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 4]), 0);
    let peer = f.connect();
    assert_eq!(syscall(LISTEN, &[peer as usize, 4]), -EINVAL);
    f.accept_and_exchange(peer);
}

/// `TcpRelisten.ShrinkAfterLastPendingResetKeepsListening`.
fn shrink_after_last_pending_reset_keeps_listening(f: &mut Fixture) {
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 4]), 0);
    for _ in 0..3 {
        let peer = f.connect();
        f.accept_and_exchange(peer);
    }
    let cancelled = f.connect();
    f.linger_reset();
    assert_eq!(
        syscall(
            SETSOCKOPT,
            &[
                cancelled as usize,
                SOL_SOCKET,
                SO_LINGER,
                f.linger.0,
                LINGER_SIZE
            ]
        ),
        0
    );
    assert_eq!(syscall(CLOSE, &[cancelled as usize]), 0);
    f.forget(cancelled);
    assert_eq!(syscall(LISTEN, &[f.listener as usize, 0]), 0);
    for _ in 0..4 {
        let child = syscall(ACCEPT4, &[f.listener as usize, 0, 0, SOCK_NONBLOCK]);
        if child < 0 {
            assert!(child == -EAGAIN || child == -ECONNABORTED);
            break;
        }
        f.push(child);
    }
    let peer = f.connect();
    f.accept_and_exchange(peer);
}

pub fn main() {
    let mut m = User::new(0x8000);
    // gtest runs the first test with every parameter, then the next test.
    for param in 0..4 {
        let mut f = Fixture::new(&mut m, param);
        repeated_listen_preserves_pending_connection(&mut f);
        f.close();
    }
    for param in 0..4 {
        let mut f = Fixture::new(&mut m, param);
        grow_from_zero_admits_multiple_connections(&mut f);
        f.close();
    }
    for param in 0..4 {
        let mut f = Fixture::new(&mut m, param);
        shrink_preserves_pending_connections(&mut f);
        f.close();
    }
    for param in 0..4 {
        let mut f = Fixture::new(&mut m, param);
        shrink_empty_listener_to_zero(&mut f);
        f.close();
    }
    for param in 0..4 {
        let mut f = Fixture::new(&mut m, param);
        large_and_negative_backlog_are_clamped(&mut f);
        f.close();
    }
    for param in 0..4 {
        let mut f = Fixture::new(&mut m, param);
        repeated_zero_does_not_admit_another_connection(&mut f);
        f.close();
    }
    for param in 0..4 {
        let mut f = Fixture::new(&mut m, param);
        grow_again_after_pending_shrink(&mut f);
        f.close();
    }
    for param in 0..4 {
        let mut f = Fixture::new(&mut m, param);
        cancel_pending_during_shrink(&mut f);
        f.close();
    }
    for param in 0..4 {
        let mut f = Fixture::new(&mut m, param);
        connected_socket_still_rejects_listen(&mut f);
        f.close();
    }
    for param in 0..4 {
        let mut f = Fixture::new(&mut m, param);
        shrink_after_last_pending_reset_keeps_listening(&mut f);
        f.close();
    }
    exit_group(0)
}
