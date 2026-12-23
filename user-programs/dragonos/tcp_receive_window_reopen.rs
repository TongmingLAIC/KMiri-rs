//! DragonOS, `tcp_receive_window_reopen.cc`: a TCP sender that stops with
//! `EAGAIN` because the receiver's window is full becomes writable again when
//! the receiver reads what is already there; the receiver gets the bytes that
//! the sender wrote, and drains all of them.
//! From `tcp_receive_window_reopen.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const POLL: usize = 7;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const ACCEPT: usize = 43;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const BIND: usize = 49;
const LISTEN: usize = 50;
const GETSOCKNAME: usize = 51;
const FCNTL: usize = 72;
const CLOCK_GETTIME: usize = 228;

// Errors.
const EAGAIN: isize = 11;

// Address families, socket types, and the flags of `fcntl`, `send` and `recv`.
const AF_INET: usize = 2;
const SOCK_STREAM: usize = 1;
const F_GETFL: usize = 3;
const F_SETFL: usize = 4;
const O_NONBLOCK: usize = 0x800;
const MSG_DONTWAIT: usize = 0x40;

// What `poll` asks for, and what it may report.
const POLLIN: i16 = 0x001;
const POLLOUT: i16 = 0x004;
const POLLERR: i16 = 0x008;
const POLLHUP: i16 = 0x010;
const POLLNVAL: i16 = 0x020;

/// `htonl(INADDR_LOOPBACK)`: 127.0.0.1, in network byte order.
const INADDR_LOOPBACK: [u8; 4] = [127, 0, 0, 1];

/// `struct sockaddr`: `sa_family` at 0.
const SA_FAMILY: usize = 0;
/// `struct sockaddr_in`: `sin_addr` at 4, 16 bytes.
const SIN_ADDR: usize = 4;
const SOCKADDR_IN: usize = 16;

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6.
const POLLFD_SIZE: usize = 8;
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;

/// `CLOCK_MONOTONIC`, the clock of `std::chrono::steady_clock`.
const CLOCK_MONOTONIC: usize = 1;
/// `std::chrono::seconds(2)`, in nanoseconds: every deadline of the test.
const DEADLINE_NS: i64 = 2_000_000_000;
/// `kSafetyLimit`: the most that the sender writes before it must have seen
/// backpressure, 8 MiB.
const SAFETY_LIMIT: usize = 8 * 1024 * 1024;
/// `std::array<uint8_t, 4096> write_buffer`.
const WRITE_SIZE: usize = 4096;
/// `std::array<uint8_t, 32768> read_buffer`.
const READ_SIZE: usize = 32768;
/// The timeout of the poll that looks for stable backpressure.
const FILL_POLL_MS: usize = 50;
/// The four iterations of the test.
const ITERATIONS: usize = 4;

/// `PatternByte(offset)`.
fn pattern_byte(offset: usize) -> u8 {
    (offset.wrapping_mul(131).wrapping_add(17) & 0xff) as u8
}

/// `FillPattern(&write_buffer, offset)`.
fn fill_pattern(buffer: UPtr<u8>, offset: usize) {
    for index in 0..WRITE_SIZE {
        buffer.at(index).store(pattern_byte(offset + index));
    }
}

/// `VerifyPattern(read_buffer.data(), consumed, bytes_consumed)`.
fn verify_pattern(buffer: UPtr<u8>, length: usize, offset: usize) {
    for index in 0..length {
        assert_eq!(
            buffer.at(index).load(),
            pattern_byte(offset + index),
            "data mismatch at stream offset {}",
            offset + index
        );
    }
}

/// `Clock::now()`: `clock_gettime(CLOCK_MONOTONIC, ..)`, in nanoseconds.
fn now_ns(spec: UPtr<[i64; 2]>) -> i64 {
    assert_eq!(syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, spec.0]), 0);
    let [sec, nsec] = spec.load();
    sec * 1_000_000_000 + nsec
}

/// `duration_cast<std::chrono::milliseconds>(ns)`, which truncates.
fn milliseconds(ns: i64) -> i64 {
    ns / 1_000_000
}

/// `struct pollfd{fd, events, 0}`.
fn set_pollfd(buffer: UPtr<u8>, fd: isize, events: i16) {
    buffer.field::<i32>(POLLFD_FD).store(fd as i32);
    buffer.field::<i16>(POLLFD_EVENTS).store(events);
    buffer.field::<i16>(POLLFD_REVENTS).store(0);
}

/// The `revents` that the kernel wrote into a `pollfd`.
fn revents(buffer: UPtr<u8>) -> i16 {
    buffer.field::<i16>(POLLFD_REVENTS).load()
}

/// `TcpPair`: the listener, the sender and the accepted connection of one case.
struct TcpPair {
    listener: isize,
    sender: isize,
    receiver: isize,
}

impl TcpPair {
    /// `MakeTcpPair()`.
    fn new(m: &mut User) -> TcpPair {
        let listener = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
        assert!(listener >= 0, "socket() failed: errno={}", -listener);

        // `sockaddr_in address{}`, with the loopback address and no port.
        let address = m.room::<u8>(SOCKADDR_IN);
        address.field::<u16>(SA_FAMILY).store(AF_INET as u16);
        address.at(SIN_ADDR).put(&INADDR_LOOPBACK);
        assert_eq!(
            syscall(BIND, &[listener as usize, address.0, SOCKADDR_IN]),
            0
        );
        assert_eq!(syscall(LISTEN, &[listener as usize, 1]), 0);

        // `socklen_t address_len = sizeof(address)`.
        let address_len = m.value(SOCKADDR_IN as u32);
        assert_eq!(
            syscall(GETSOCKNAME, &[listener as usize, address.0, address_len.0]),
            0
        );

        let sender = syscall(SOCKET, &[AF_INET, SOCK_STREAM, 0]);
        assert!(sender >= 0, "socket() failed: errno={}", -sender);
        assert_eq!(
            syscall(CONNECT, &[sender as usize, address.0, SOCKADDR_IN]),
            0
        );

        let receiver = syscall(ACCEPT, &[listener as usize, 0, 0]);
        assert!(receiver >= 0, "accept() failed: errno={}", -receiver);

        TcpPair {
            listener,
            sender,
            receiver,
        }
    }
}

impl Drop for TcpPair {
    /// `~TcpPair`, which destroys `receiver`, `sender` and then `listener`.
    fn drop(&mut self) {
        syscall(CLOSE, &[self.receiver as usize]);
        syscall(CLOSE, &[self.sender as usize]);
        syscall(CLOSE, &[self.listener as usize]);
    }
}

/// `TcpReceiveWindowReopen.ReceiverProgressMakesBlockedSenderWritable`.
fn receiver_progress_makes_blocked_sender_writable(m: &mut User) {
    // What the four iterations use: `write_buffer`, `read_buffer`, the
    // `timespec` of the clock, and the `pollfd` of each poll.
    let write_buffer = m.room::<u8>(WRITE_SIZE);
    let read_buffer = m.room::<u8>(READ_SIZE);
    let spec = m.value([0i64; 2]);
    let blocked = m.room::<u8>(POLLFD_SIZE);
    let readable = m.room::<u8>(POLLFD_SIZE);
    let writable = m.room::<u8>(POLLFD_SIZE);

    for _ in 0..ITERATIONS {
        let pair = TcpPair::new(m);
        assert!(pair.sender >= 0);
        assert!(pair.receiver >= 0);

        let flags = syscall(FCNTL, &[pair.sender as usize, F_GETFL, 0]);
        assert!(flags >= 0, "fcntl() failed: errno={}", -flags);
        assert_eq!(
            syscall(
                FCNTL,
                &[pair.sender as usize, F_SETFL, flags as usize | O_NONBLOCK]
            ),
            0
        );

        let mut bytes_sent = 0;
        let mut reached_backpressure = false;

        // `const auto fill_deadline = Clock::now() + seconds(2);`
        let fill_deadline = now_ns(spec) + DEADLINE_NS;
        while bytes_sent < SAFETY_LIMIT && now_ns(spec) < fill_deadline {
            fill_pattern(write_buffer, bytes_sent);
            let written = syscall(
                SENDTO,
                &[
                    pair.sender as usize,
                    write_buffer.0,
                    WRITE_SIZE,
                    MSG_DONTWAIT,
                    0,
                    0,
                ],
            );
            if written > 0 {
                bytes_sent += written as usize;
                continue;
            }
            if written == -EAGAIN {
                // EAGAIN describes send-buffer capacity at that instant. ACKs
                // can free it before the peer's application reads anything, so
                // keep filling while writable: stable backpressure is what the
                // receiver must reopen.
                set_pollfd(blocked, pair.sender, POLLOUT);
                let ready = syscall(POLL, &[blocked.0, 1, FILL_POLL_MS]);
                assert!(ready >= 0, "poll() failed: errno={}", -ready);
                assert_eq!(revents(blocked) & (POLLERR | POLLHUP | POLLNVAL), 0);
                if ready == 0 {
                    reached_backpressure = true;
                    break;
                }
                assert_ne!(revents(blocked) & POLLOUT, 0);
                continue;
            }
            // `FAIL() << "send failed while filling the receive window: " ..`
            assert!(
                written > 0 || written == -EAGAIN,
                "send failed while filling the receive window: errno={}",
                -written
            );
        }
        assert!(
            reached_backpressure,
            "sender did not observe stable backpressure before the safety limit/deadline"
        );

        let receiver_flags = syscall(FCNTL, &[pair.receiver as usize, F_GETFL, 0]);
        assert!(
            receiver_flags >= 0,
            "fcntl() failed: errno={}",
            -receiver_flags
        );
        assert_eq!(
            syscall(
                FCNTL,
                &[
                    pair.receiver as usize,
                    F_SETFL,
                    receiver_flags as usize | O_NONBLOCK
                ]
            ),
            0
        );

        let mut bytes_consumed = 0;
        // `const auto deadline = Clock::now() + seconds(2);`
        let deadline = now_ns(spec) + DEADLINE_NS;

        // Establish the causal boundary explicitly: drain only receiver data
        // that is already available before observing sender writability again.
        // A single fixed-size recv is insufficient on Linux because POLLOUT
        // depends on the dynamically sized send-buffer low-water threshold.
        while now_ns(spec) < deadline {
            let consumed = syscall(
                RECVFROM,
                &[
                    pair.receiver as usize,
                    read_buffer.0,
                    READ_SIZE,
                    MSG_DONTWAIT,
                    0,
                    0,
                ],
            );
            if consumed == -EAGAIN {
                if bytes_consumed > 0 {
                    break;
                }
                let remaining = milliseconds(deadline - now_ns(spec));
                set_pollfd(readable, pair.receiver, POLLIN);
                let ready = syscall(POLL, &[readable.0, 1, remaining.max(1) as usize]);
                assert!(ready >= 0, "poll() failed: errno={}", -ready);
                assert_eq!(revents(readable) & (POLLERR | POLLHUP | POLLNVAL), 0);
                continue;
            }
            assert!(consumed > 0, "recv() failed: errno={}", -consumed);
            verify_pattern(read_buffer, consumed as usize, bytes_consumed);
            bytes_consumed += consumed as usize;
        }
        assert!(
            bytes_consumed > 0,
            "receiver did not consume data before the deadline"
        );

        // `const auto writable_deadline = Clock::now() + seconds(2);`
        let writable_deadline = now_ns(spec) + DEADLINE_NS;
        let remaining = milliseconds(writable_deadline - now_ns(spec));
        set_pollfd(writable, pair.sender, POLLOUT);
        let writable_ready = syscall(POLL, &[writable.0, 1, remaining.max(1) as usize]);
        assert!(
            writable_ready >= 0,
            "poll() failed: errno={}",
            -writable_ready
        );
        assert_eq!(revents(writable) & (POLLERR | POLLHUP | POLLNVAL), 0);
        assert_ne!(
            revents(writable) & POLLOUT,
            0,
            "sender did not become writable after receiver consumed {} bytes",
            bytes_consumed
        );

        // `const auto drain_deadline = Clock::now() + seconds(2);`
        let drain_deadline = now_ns(spec) + DEADLINE_NS;
        while bytes_consumed < bytes_sent && now_ns(spec) < drain_deadline {
            let remaining = milliseconds(drain_deadline - now_ns(spec));
            set_pollfd(readable, pair.receiver, POLLIN);
            let ready = syscall(POLL, &[readable.0, 1, remaining.max(1) as usize]);
            assert!(ready >= 0, "poll() failed: errno={}", -ready);
            assert_eq!(revents(readable) & (POLLERR | POLLHUP | POLLNVAL), 0);
            if revents(readable) & POLLIN == 0 {
                continue;
            }

            let wanted = READ_SIZE.min(bytes_sent - bytes_consumed);
            let consumed = syscall(
                RECVFROM,
                &[
                    pair.receiver as usize,
                    read_buffer.0,
                    wanted,
                    MSG_DONTWAIT,
                    0,
                    0,
                ],
            );
            if consumed == -EAGAIN {
                continue;
            }
            assert!(consumed > 0, "recv() failed: errno={}", -consumed);
            verify_pattern(read_buffer, consumed as usize, bytes_consumed);
            bytes_consumed += consumed as usize;
        }

        assert_eq!(
            bytes_consumed, bytes_sent,
            "receiver did not drain all bytes accepted before backpressure"
        );
    }
}

pub fn main() {
    let mut m = User::new(0x10000);
    receiver_progress_makes_blocked_sender_writable(&mut m);
    exit_group(0)
}
