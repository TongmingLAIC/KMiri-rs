//! DragonOS, `unix_epoll_readiness.cc`: what makes a unix socket ready for
//! `epoll`. A connected `SOCK_STREAM` or `SOCK_SEQPACKET` socket reports
//! `EPOLLOUT` at once; a listener that asks for `EPOLLRDNORM | EPOLLET` wakes
//! for each connection that it has not accepted yet; and a socket whose send
//! buffer is full reports `EPOLLWRBAND` when the peer drains the buffer or
//! closes its end.
//! From `unix_epoll_readiness.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const GETPID: usize = 39;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const BIND: usize = 49;
const LISTEN: usize = 50;
const SOCKETPAIR: usize = 53;
const FCNTL: usize = 72;
const EPOLL_WAIT: usize = 232;
const EPOLL_CTL: usize = 233;
const ACCEPT4: usize = 288;
const EPOLL_CREATE1: usize = 291;

// Errors.
const EAGAIN: isize = 11;

// Address families and socket types.
const AF_UNIX: usize = 1;
const SOCK_STREAM: usize = 1;
const SOCK_SEQPACKET: usize = 5;
const SOCK_NONBLOCK: usize = 0x800;

// The commands of `fcntl`, and the flag that `SetNonblocking` sets.
const F_GETFL: usize = 3;
const F_SETFL: usize = 4;
const O_NONBLOCK: usize = 0x800;

// What `epoll_ctl` does, what `epoll_create1` takes, and the events.
const EPOLL_CTL_ADD: usize = 1;
const EPOLL_CLOEXEC: usize = 0x80000;
const EPOLLOUT: u32 = 0x004;
const EPOLLRDNORM: u32 = 0x040;
const EPOLLWRBAND: u32 = 0x200;
const EPOLLET: u32 = 0x8000_0000;

// The flags of `send` and of `recv`.
const MSG_DONTWAIT: usize = 0x40;
const MSG_NOSIGNAL: usize = 0x4000;

/// `struct epoll_event`: `events` at 0 and `data` at 4; 12 bytes.
const EPOLL_EVENT_SIZE: usize = 12;
const EPOLL_EVENTS: usize = 0;

/// `struct sockaddr_un`: `sun_family` at 0 and `sun_path` at 2; 110 bytes.
const SOCKADDR_UN: usize = 110;
const SUN_FAMILY: usize = 0;
const SUN_PATH: usize = 2;
/// `sizeof(sun_path)`.
const SUN_PATH_LEN: usize = 108;

/// The default timeout of `WaitEvents`, in milliseconds.
const TIMEOUT_MS: usize = 500;
/// The 4096 bytes that `FillSendBuffer` sends and that the drain loop reads.
const CHUNK: usize = 4096;
/// The rounds that `FillSendBuffer` and the drain loop have at most.
const FILL_ROUNDS: usize = 1024;
const DRAIN_ROUNDS: usize = 1024;

/// `WaitEvents`: waits for one event of `epfd`, puts its `events` in `events`
/// when there is one, and returns what `epoll_wait` did.
fn wait_events(m: &mut User, epfd: isize, events: &mut u32, timeout_ms: usize) -> isize {
    // `epoll_event event = {}`.
    let event = m.bytes(&[0; EPOLL_EVENT_SIZE]);
    let count = syscall(EPOLL_WAIT, &[epfd as usize, event.0, 1, timeout_ms]);
    if count == 1 {
        *events = event.field::<u32>(EPOLL_EVENTS).load();
    }
    count
}

/// `SetNonblocking`: sets `O_NONBLOCK` on `fd`, as `fcntl` can.
fn set_nonblocking(fd: i32) -> bool {
    let flags = syscall(FCNTL, &[fd as usize, F_GETFL, 0]);
    flags >= 0
        && syscall(
            FCNTL,
            &[fd as usize, F_SETFL, (flags as usize) | O_NONBLOCK],
        ) == 0
}

/// `FillSendBuffer`: sends 4096 zero bytes at a time until `send` fails, and
/// says whether it failed with `EAGAIN`, which means that the buffer is full.
fn fill_send_buffer(m: &mut User, fd: i32) -> bool {
    // `std::array<char, 4096> data = {}`.
    let data = m.bytes(&[0; CHUNK]);
    for _ in 0..FILL_ROUNDS {
        let written = syscall(
            SENDTO,
            &[
                fd as usize,
                data.0,
                CHUNK,
                MSG_DONTWAIT | MSG_NOSIGNAL,
                0,
                0,
            ],
        );
        if written < 0 {
            return written == -EAGAIN;
        }
        if written == 0 {
            return false;
        }
    }
    false
}

/// `UnixEpollReadiness.ConnectedSocketIsInitiallyWritable`.
fn connected_socket_is_initially_writable(m: &mut User) {
    for kind in [SOCK_STREAM, SOCK_SEQPACKET] {
        // `int sockets[2] = {-1, -1};`.
        let sockets = m.value([-1i32, -1i32]);
        let pair = syscall(SOCKETPAIR, &[AF_UNIX, kind, 0, sockets.0]);
        assert_eq!(pair, 0, "socketpair() failed: errno={}", -pair);
        let [first, second] = sockets.load();

        let epfd = syscall(EPOLL_CREATE1, &[EPOLL_CLOEXEC]);
        assert!(epfd >= 0, "epoll_create1() failed: errno={}", -epfd);

        // `epoll_event event = {}; event.events = EPOLLOUT | EPOLLET;`.
        let event = m.bytes(&[0; EPOLL_EVENT_SIZE]);
        event.field::<u32>(EPOLL_EVENTS).store(EPOLLOUT | EPOLLET);
        let added = syscall(
            EPOLL_CTL,
            &[epfd as usize, EPOLL_CTL_ADD, first as usize, event.0],
        );
        assert_eq!(
            added, 0,
            "epoll_ctl(EPOLL_CTL_ADD) failed: errno={}",
            -added
        );

        let mut events = 0;
        assert_eq!(wait_events(m, epfd, &mut events, TIMEOUT_MS), 1);
        assert_ne!(events & EPOLLOUT, 0);

        syscall(CLOSE, &[epfd as usize]);
        syscall(CLOSE, &[first as usize]);
        syscall(CLOSE, &[second as usize]);
    }
}

/// `UnixEpollReadiness.ListenerWakesRdnormEdgeSubscriber`.
fn listener_wakes_rdnorm_edge_subscriber(m: &mut User) {
    let listener = syscall(SOCKET, &[AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK, 0]);
    assert!(listener >= 0, "socket() failed: errno={}", -listener);

    // `sockaddr_un address = {}`, with an abstract name that ends in the pid.
    let address = m.bytes(&[0; SOCKADDR_UN]);
    address.field::<u16>(SUN_FAMILY).store(AF_UNIX as u16);
    address.at(SUN_PATH).store(0u8);
    let pid = syscall(GETPID, &[]) as usize;
    let name_length = put_text(address.at(SUN_PATH + 1), format_args!("dkc014-epoll-{pid}"));
    assert!(name_length > 0);
    assert!(name_length < SUN_PATH_LEN - 1);
    let length = SUN_PATH + 1 + name_length;

    let bound = syscall(BIND, &[listener as usize, address.0, length]);
    assert_eq!(bound, 0, "bind() failed: errno={}", -bound);
    assert_eq!(syscall(LISTEN, &[listener as usize, 4]), 0);

    let epfd = syscall(EPOLL_CREATE1, &[EPOLL_CLOEXEC]);
    assert!(epfd >= 0, "epoll_create1() failed: errno={}", -epfd);
    let event = m.bytes(&[0; EPOLL_EVENT_SIZE]);
    event
        .field::<u32>(EPOLL_EVENTS)
        .store(EPOLLRDNORM | EPOLLET);
    let added = syscall(
        EPOLL_CTL,
        &[epfd as usize, EPOLL_CTL_ADD, listener as usize, event.0],
    );
    assert_eq!(
        added, 0,
        "epoll_ctl(EPOLL_CTL_ADD) failed: errno={}",
        -added
    );

    let mut events = 0;
    assert_eq!(wait_events(m, epfd, &mut events, 0), 0);

    for _ in 0..2 {
        let client = syscall(SOCKET, &[AF_UNIX, SOCK_STREAM, 0]);
        assert!(client >= 0, "socket() failed: errno={}", -client);
        let connected = syscall(CONNECT, &[client as usize, address.0, length]);
        assert_eq!(connected, 0, "connect() failed: errno={}", -connected);
        assert_eq!(wait_events(m, epfd, &mut events, TIMEOUT_MS), 1);
        assert_ne!(events & EPOLLRDNORM, 0);

        let accepted = syscall(ACCEPT4, &[listener as usize, 0, 0, SOCK_NONBLOCK]);
        assert!(accepted >= 0, "accept4() failed: errno={}", -accepted);
        syscall(CLOSE, &[accepted as usize]);
        syscall(CLOSE, &[client as usize]);
    }

    syscall(CLOSE, &[epfd as usize]);
    syscall(CLOSE, &[listener as usize]);
}

/// `UnixEpollReadiness.WriteBandWakesAfterBufferDrain`.
fn write_band_wakes_after_buffer_drain(m: &mut User) {
    let sockets = m.value([-1i32, -1i32]);
    let pair = syscall(SOCKETPAIR, &[AF_UNIX, SOCK_STREAM, 0, sockets.0]);
    assert_eq!(pair, 0, "socketpair() failed: errno={}", -pair);
    let [sender, receiver] = sockets.load();
    assert!(set_nonblocking(sender));
    assert!(fill_send_buffer(m, sender));

    let epfd = syscall(EPOLL_CREATE1, &[EPOLL_CLOEXEC]);
    assert!(epfd >= 0, "epoll_create1() failed: errno={}", -epfd);
    let event = m.bytes(&[0; EPOLL_EVENT_SIZE]);
    event
        .field::<u32>(EPOLL_EVENTS)
        .store(EPOLLWRBAND | EPOLLET);
    let added = syscall(
        EPOLL_CTL,
        &[epfd as usize, EPOLL_CTL_ADD, sender as usize, event.0],
    );
    assert_eq!(
        added, 0,
        "epoll_ctl(EPOLL_CTL_ADD) failed: errno={}",
        -added
    );

    let mut events = 0;
    assert_eq!(wait_events(m, epfd, &mut events, 0), 0);

    // `std::array<char, 4096> data = {}`.
    let data = m.bytes(&[0; CHUNK]);
    let mut saw_write_band = false;
    let mut i = 0;
    while i < DRAIN_ROUNDS && !saw_write_band {
        i += 1;
        let received = syscall(
            RECVFROM,
            &[receiver as usize, data.0, CHUNK, MSG_DONTWAIT, 0, 0],
        );
        assert!(received > 0, "recv() failed: errno={}", -received);
        if wait_events(m, epfd, &mut events, 0) == 1 {
            saw_write_band = events & EPOLLWRBAND != 0;
        }
    }
    assert!(saw_write_band);

    syscall(CLOSE, &[epfd as usize]);
    syscall(CLOSE, &[sender as usize]);
    syscall(CLOSE, &[receiver as usize]);
}

/// `UnixEpollReadiness.WriteBandWakesAfterPeerClose`.
fn write_band_wakes_after_peer_close(m: &mut User) {
    let sockets = m.value([-1i32, -1i32]);
    let pair = syscall(SOCKETPAIR, &[AF_UNIX, SOCK_STREAM, 0, sockets.0]);
    assert_eq!(pair, 0, "socketpair() failed: errno={}", -pair);
    let [sender, receiver] = sockets.load();
    assert!(set_nonblocking(sender));
    assert!(fill_send_buffer(m, sender));

    let epfd = syscall(EPOLL_CREATE1, &[EPOLL_CLOEXEC]);
    assert!(epfd >= 0, "epoll_create1() failed: errno={}", -epfd);
    let event = m.bytes(&[0; EPOLL_EVENT_SIZE]);
    event
        .field::<u32>(EPOLL_EVENTS)
        .store(EPOLLWRBAND | EPOLLET);
    let added = syscall(
        EPOLL_CTL,
        &[epfd as usize, EPOLL_CTL_ADD, sender as usize, event.0],
    );
    assert_eq!(
        added, 0,
        "epoll_ctl(EPOLL_CTL_ADD) failed: errno={}",
        -added
    );

    let mut events = 0;
    assert_eq!(wait_events(m, epfd, &mut events, 0), 0);

    syscall(CLOSE, &[receiver as usize]);
    assert_eq!(wait_events(m, epfd, &mut events, TIMEOUT_MS), 1);
    assert_ne!(events & EPOLLWRBAND, 0);

    syscall(CLOSE, &[epfd as usize]);
    syscall(CLOSE, &[sender as usize]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    connected_socket_is_initially_writable(&mut m);
    listener_wakes_rdnorm_edge_subscriber(&mut m);
    write_band_wakes_after_buffer_drain(&mut m);
    write_band_wakes_after_peer_close(&mut m);
    exit_group(0)
}
