//! DragonOS, `tcp_listener_overflow.cc`: a TCP listener recovers after its
//! accept queue overflows. Every connection of a burst is eventually accepted
//! and echoed, with backlog 8 and with backlog 0; a listener of one address
//! family refuses a connection of the other family on the same port; and a
//! listener that is closed refuses a new connection to its port.
//! From `tcp_listener_overflow.cc`.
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
const EINPROGRESS: isize = 115;
const ECONNREFUSED: isize = 111;

// Address families, socket types, protocols and options.
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const SOCK_STREAM: usize = 1;
const SOCK_NONBLOCK: usize = 0x800;
const SOL_SOCKET: usize = 1;
const SO_ERROR: usize = 4;
const IPPROTO_IPV6: usize = 41;
const IPV6_V6ONLY: usize = 26;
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
const SIN_PORT: usize = 2;
const SIN_ADDR: usize = 4;
/// `struct sockaddr_in6`: 28 bytes, `sin6_port` at 2, `sin6_addr` at 8.
const SOCKADDR_IN6: usize = 28;
const SIN6_PORT: usize = 2;
const SIN6_ADDR: usize = 8;
/// `struct sockaddr_storage`: 128 bytes.
const SOCKADDR_STORAGE: usize = 128;

/// `htonl(INADDR_LOOPBACK)`: 127.0.0.1, in network byte order.
const INADDR_LOOPBACK: [u8; 4] = [127, 0, 0, 1];
/// `in6addr_loopback`: `::1`, 16 bytes in network byte order.
const IN6ADDR_LOOPBACK: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

/// The largest burst of the tests (`Recover(8, 16)`).
const MAX_COUNT: usize = 16;
/// The most descriptors that one case owns: the listener, `MAX_COUNT` clients,
/// `MAX_COUNT` accepted connections, and the socket of `ExpectRefused`.
const MAX_OWNED: usize = 1 + 2 * MAX_COUNT + 1;

/// `CLOCK_MONOTONIC`, the clock of `std::chrono::steady_clock`.
const CLOCK_MONOTONIC: usize = 1;
/// `Clock::now() + std::chrono::milliseconds(150)`.
const HOLD_NS: i64 = 150_000_000;
/// `Clock::now() + std::chrono::seconds(7)`.
const DEADLINE_NS: i64 = 7_000_000_000;

/// `Clock::now()`: `clock_gettime(CLOCK_MONOTONIC, ..)`, in nanoseconds.
fn now_ns(spec: UPtr<[i64; 2]>) -> i64 {
    assert_eq!(syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, spec.0]), 0);
    let [sec, nsec] = spec.load();
    sec * 1_000_000_000 + nsec
}

/// `struct pollfd{fd, events, 0}` in the `i`-th place of `buffer`.
fn set_pollfd(buffer: UPtr<u8>, i: usize, fd: i32, events: i16) {
    let at = buffer.at(i * POLLFD_SIZE);
    at.field::<i32>(FD).store(fd);
    at.field::<i16>(EVENTS).store(events);
    at.field::<i16>(REVENTS).store(0);
}

/// The `revents` that the kernel wrote into the `i`-th `pollfd` of `buffer`.
fn revents(buffer: UPtr<u8>, i: usize) -> i16 {
    buffer.at(i * POLLFD_SIZE).field::<i16>(REVENTS).load()
}

/// The fixture of the test: `SetUp` in `new`, `TearDown` in `close`.
struct Fixture {
    /// `std::vector<int> owned`, which `TearDown` closes in order.
    owned: [isize; MAX_OWNED],
    owned_len: usize,
    listener: isize,
    /// `sockaddr_storage address`.
    address: UPtr<u8>,
    /// `socklen_t length`.
    length: UPtr<u32>,
    /// The `timespec` that `Clock::now()` fills.
    spec: UPtr<[i64; 2]>,
}

impl Fixture {
    /// `Socket(family)`: a non-blocking stream socket, which `TearDown` closes.
    fn socket(&mut self, family: usize) -> isize {
        let fd = syscall(SOCKET, &[family, SOCK_STREAM | SOCK_NONBLOCK, 0]);
        if fd >= 0 {
            self.owned[self.owned_len] = fd;
            self.owned_len += 1;
        }
        fd
    }

    /// `SetUp`.
    fn new(m: &mut User, param: usize) -> Self {
        // `sockaddr_storage address{}` and `socklen_t length`.
        let address = m.room::<u8>(SOCKADDR_STORAGE);
        address.put(&[0; SOCKADDR_STORAGE]);
        let length = m.value(0u32);
        let spec = m.value([0i64; 2]);
        let mut fixture = Fixture {
            owned: [-1; MAX_OWNED],
            owned_len: 0,
            listener: -1,
            address,
            length,
            spec,
        };

        let ipv6 = param & 1 != 0;
        fixture.listener = fixture.socket(if ipv6 { AF_INET6 } else { AF_INET });
        assert!(
            fixture.listener >= 0,
            "socket() failed: errno={}",
            -fixture.listener
        );

        if ipv6 {
            // `int one = 1;`
            let one = m.value(1i32);
            assert_eq!(
                syscall(
                    SETSOCKOPT,
                    &[
                        fixture.listener as usize,
                        IPPROTO_IPV6,
                        IPV6_V6ONLY,
                        one.0,
                        4
                    ]
                ),
                0
            );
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

        let size = fixture.length.load() as usize;
        assert_eq!(
            syscall(BIND, &[fixture.listener as usize, fixture.address.0, size]),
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
        if ipv6 {
            fixture.address.at(SIN6_ADDR).put(&IN6ADDR_LOOPBACK);
        } else {
            fixture.address.at(SIN_ADDR).put(&INADDR_LOOPBACK);
        }
        fixture
    }

    /// `owned.push_back(fd)`.
    fn push(&mut self, fd: isize) {
        self.owned[self.owned_len] = fd;
        self.owned_len += 1;
    }

    /// `for (int& fd : owned) if (fd == listener) fd = -1;`
    fn forget(&mut self, fd: isize) {
        for i in 0..self.owned_len {
            if self.owned[i] == fd {
                self.owned[i] = -1;
            }
        }
    }

    /// `TearDown`.
    fn close(self) {
        for i in 0..self.owned_len {
            let fd = self.owned[i];
            if fd >= 0 {
                syscall(CLOSE, &[fd as usize]);
            }
        }
    }

    /// `ExpectRefused(target, size)`.
    fn expect_refused(&mut self, m: &mut User, target: UPtr<u8>, size: usize) {
        let family = target.field::<u16>(SA_FAMILY).load() as usize;
        let fd = self.socket(family);
        assert!(fd >= 0, "socket() failed: errno={}", -fd);
        let result = syscall(CONNECT, &[fd as usize, target.0, size]);
        if result == -ECONNREFUSED {
            return;
        }
        // `ASSERT_EQ(-1, result)` and `ASSERT_EQ(EINPROGRESS, errno)`.
        assert_eq!(result, -EINPROGRESS);
        // `pollfd p{fd, POLLOUT, 0}`.
        let p = m.room::<u8>(POLLFD_SIZE);
        set_pollfd(p, 0, fd as i32, POLLOUT);
        assert_eq!(syscall(POLL, &[p.0, 1, 2000]), 1);
        // `int error = 0; socklen_t n = sizeof(error);`
        let error = m.value(0i32);
        let n = m.value(4u32);
        assert_eq!(
            syscall(
                GETSOCKOPT,
                &[fd as usize, SOL_SOCKET, SO_ERROR, error.0, n.0]
            ),
            0
        );
        assert_eq!(error.load(), ECONNREFUSED as i32);
    }
}

/// `Recover(backlog, count)`.
fn recover(m: &mut User, f: &mut Fixture, backlog: usize, count: usize) {
    assert_eq!(syscall(LISTEN, &[f.listener as usize, backlog]), 0);

    // `std::vector<int> clients` and its three `std::vector<bool>`s.
    let mut clients = [-1isize; MAX_COUNT];
    let mut connected = [false; MAX_COUNT];
    let mut sent = [false; MAX_COUNT];
    let mut echoed = [false; MAX_COUNT];
    let size = f.length.load() as usize;
    for i in 0..count {
        let family = f.address.field::<u16>(SA_FAMILY).load() as usize;
        let fd = f.socket(family);
        assert!(fd >= 0, "socket() failed: errno={}", -fd);
        clients[i] = fd;
        let result = syscall(CONNECT, &[fd as usize, f.address.0, size]);
        assert!(
            result == 0 || result == -EINPROGRESS,
            "connect failed: errno={}",
            -result
        );
        connected[i] = result == 0;
    }

    // What the loops use.
    let pending = m.room::<u8>(POLLFD_SIZE * MAX_COUNT);
    let events = m.room::<u8>(POLLFD_SIZE * (1 + 2 * MAX_COUNT));
    let error = m.value(-1i32);
    let n = m.value(4u32);
    let byte = m.room::<u8>(1);
    let x = m.bytes(b"x");
    let y = m.bytes(b"y");
    let spec = f.spec;

    // `auto hold = Clock::now() + milliseconds(150);`
    let hold = now_ns(spec) + HOLD_NS;
    // `while (Clock::now() < hold)`.
    loop {
        if now_ns(spec) >= hold {
            break;
        }
        // `pending` is made again each time, with the flags that hold now.
        for i in 0..count {
            set_pollfd(
                pending,
                i,
                if connected[i] { -1 } else { clients[i] as i32 },
                POLLOUT,
            );
        }
        assert!(syscall(POLL, &[pending.0, count, 20]) >= 0);
        for i in 0..count {
            if revents(pending, i) != 0 {
                // `int error = -1; socklen_t n = sizeof(error);`
                error.store(-1);
                n.store(4);
                assert_eq!(
                    syscall(
                        GETSOCKOPT,
                        &[clients[i] as usize, SOL_SOCKET, SO_ERROR, error.0, n.0]
                    ),
                    0
                );
                assert_eq!(
                    error.load(),
                    0,
                    "live saturated listener must not reset new SYN"
                );
                connected[i] = true;
            }
        }
    }

    let mut accepted = [-1isize; MAX_COUNT];
    let mut accepted_len = 0usize;
    let mut replied = [false; MAX_COUNT];
    let mut completed = 0usize;
    // `auto deadline = Clock::now() + seconds(7);`
    let deadline = now_ns(spec) + DEADLINE_NS;
    // `while (completed < count && Clock::now() < deadline)`
    loop {
        if completed >= count {
            break;
        }
        if now_ns(spec) >= deadline {
            break;
        }
        // `events` is made again each time, with the flags that hold now.
        set_pollfd(events, 0, f.listener as i32, POLLIN);
        for i in 0..count {
            set_pollfd(
                events,
                1 + i,
                if echoed[i] { -1 } else { clients[i] as i32 },
                if sent[i] { POLLIN } else { POLLOUT },
            );
        }
        for i in 0..accepted_len {
            set_pollfd(
                events,
                1 + count + i,
                if replied[i] { -1 } else { accepted[i] as i32 },
                POLLIN,
            );
        }
        assert!(syscall(POLL, &[events.0, 1 + count + accepted_len, 50]) >= 0);

        for i in 0..count {
            if revents(events, 1 + i) == 0 {
                continue;
            }
            if !sent[i] {
                // `int error = -1; socklen_t n = sizeof(error);`
                error.store(-1);
                n.store(4);
                assert_eq!(
                    syscall(
                        GETSOCKOPT,
                        &[clients[i] as usize, SOL_SOCKET, SO_ERROR, error.0, n.0]
                    ),
                    0
                );
                assert_eq!(error.load(), 0);
                assert_eq!(
                    syscall(SENDTO, &[clients[i] as usize, x.0, 1, MSG_NOSIGNAL, 0, 0]),
                    1
                );
                sent[i] = true;
            } else {
                // `char byte = 0;`
                byte.store(0);
                assert_eq!(
                    syscall(RECVFROM, &[clients[i] as usize, byte.0, 1, 0, 0, 0]),
                    1
                );
                assert_eq!(byte.load(), b'y');
                echoed[i] = true;
                completed += 1;
            }
        }
        for i in 0..accepted_len {
            if revents(events, 1 + count + i) == 0 {
                continue;
            }
            byte.store(0);
            assert_eq!(
                syscall(RECVFROM, &[accepted[i] as usize, byte.0, 1, 0, 0, 0]),
                1
            );
            assert_eq!(byte.load(), b'x');
            assert_eq!(
                syscall(SENDTO, &[accepted[i] as usize, y.0, 1, MSG_NOSIGNAL, 0, 0]),
                1
            );
            replied[i] = true;
        }

        // `while (accepted.size() < count)`.
        while accepted_len < count {
            let fd = syscall(ACCEPT4, &[f.listener as usize, 0, 0, SOCK_NONBLOCK]);
            if fd < 0 {
                assert_eq!(fd, -EAGAIN);
                break;
            }
            f.push(fd);
            accepted[accepted_len] = fd;
            replied[accepted_len] = false;
            accepted_len += 1;
        }
    }

    assert_eq!(
        completed, count,
        "TCP retransmission did not recover the burst"
    );
    assert_eq!(accepted_len, count);
    assert_eq!(syscall(CLOSE, &[f.listener as usize]), 0);
    f.forget(f.listener);
    let address = f.address;
    let length = f.length.load() as usize;
    f.expect_refused(m, address, length);
}

/// `TcpListenerOverflow.BurstRecoversAfterAccept`.
fn burst_recovers_after_accept(m: &mut User, param: usize) {
    let mut fixture = Fixture::new(m, param);
    recover(m, &mut fixture, 8, 16);
    fixture.close();
}

/// `TcpListenerOverflow.ZeroBacklogRecoversAfterAccept`.
fn zero_backlog_recovers_after_accept(m: &mut User, param: usize) {
    let mut fixture = Fixture::new(m, param);
    recover(m, &mut fixture, 0, 2);
    fixture.close();
}

/// `TcpListenerOverflow.OtherAddressFamilyRemainsRefused`.
fn other_address_family_remains_refused(m: &mut User, param: usize) {
    let mut fixture = Fixture::new(m, param);
    assert_eq!(syscall(LISTEN, &[fixture.listener as usize, 8]), 0);

    // `sockaddr_storage target{}`.
    let target = m.room::<u8>(SOCKADDR_STORAGE);
    target.put(&[0; SOCKADDR_STORAGE]);
    if fixture.address.field::<u16>(SA_FAMILY).load() as usize == AF_INET6 {
        target.field::<u16>(SA_FAMILY).store(AF_INET as u16);
        target.at(SIN_ADDR).put(&INADDR_LOOPBACK);
        target
            .field::<u16>(SIN_PORT)
            .store(fixture.address.field::<u16>(SIN6_PORT).load());
        fixture.expect_refused(m, target, SOCKADDR_IN);
    } else {
        target.field::<u16>(SA_FAMILY).store(AF_INET6 as u16);
        target.at(SIN6_ADDR).put(&IN6ADDR_LOOPBACK);
        target
            .field::<u16>(SIN6_PORT)
            .store(fixture.address.field::<u16>(SIN_PORT).load());
        fixture.expect_refused(m, target, SOCKADDR_IN6);
    }
    fixture.close();
}

pub fn main() {
    let mut m = User::new(0x8000);
    // gtest runs the first test with every parameter, then the next test.
    for param in 0..4 {
        burst_recovers_after_accept(&mut m, param);
    }
    for param in 0..4 {
        zero_backlog_recovers_after_accept(&mut m, param);
    }
    for param in 0..4 {
        other_address_family_remains_refused(&mut m, param);
    }
    exit_group(0)
}
