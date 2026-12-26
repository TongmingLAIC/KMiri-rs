//! Asterinas, `time/timerfd/timerfd_readiness.c`: a timerfd is readable for
//! `epoll` once it has expired, and no longer after it is disarmed, read or
//! armed anew. From `timerfd_readiness.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const EPOLL_WAIT: usize = 232;
const EPOLL_CTL: usize = 233;
const TIMERFD_CREATE: usize = 283;
const TIMERFD_SETTIME: usize = 286;
const EPOLL_CREATE1: usize = 291;

// Errors.
const EAGAIN: isize = 11;

// Timers and `epoll`.
const CLOCK_MONOTONIC: usize = 1;
const TFD_NONBLOCK: usize = 0o4000;
const EPOLL_CTL_ADD: usize = 1;
const EPOLLIN: u32 = 1;

// `struct epoll_event` is packed: `events`, then the eight bytes of `data`.
const EPOLL_EVENT_SIZE: usize = 12;
const EVENTS: usize = 0;
const DATA_LOW: usize = 4;
const DATA_HIGH: usize = 8;

/// The descriptors and the memory that the test keeps in global variables.
#[derive(Clone, Copy)]
struct Globals {
    tfd: usize,
    epfd: usize,
    ev: UPtr<u8>,
    /// `struct itimerspec`: the interval and the first expiration, each in
    /// seconds and nanoseconds.
    ten_ms: UPtr<[i64; 4]>,
    disarmed: UPtr<[i64; 4]>,
    ticks: UPtr<u64>,
}

impl Globals {
    fn settime(self, value: UPtr<[i64; 4]>) {
        assert_eq!(syscall(TIMERFD_SETTIME, &[self.tfd, 0, value.0, 0]), 0);
    }

    /// `epoll_wait` for one event.
    fn wait(self, timeout_ms: usize) -> isize {
        syscall(EPOLL_WAIT, &[self.epfd, self.ev.0, 1, timeout_ms])
    }

    fn read(self) -> isize {
        syscall(READ, &[self.tfd, self.ticks.0, 8])
    }
}

/// `setup_create`: a timerfd, watched by an `epoll` instance.
fn setup_create(m: &mut User) -> Globals {
    let tfd = ok(syscall(TIMERFD_CREATE, &[CLOCK_MONOTONIC, TFD_NONBLOCK]));
    let epfd = ok(syscall(EPOLL_CREATE1, &[0]));

    let add = m.room::<u8>(EPOLL_EVENT_SIZE);
    add.field::<u32>(EVENTS).store(EPOLLIN);
    add.field::<u32>(DATA_LOW).store(tfd as u32);
    add.field::<u32>(DATA_HIGH).store(0);
    assert_eq!(syscall(EPOLL_CTL, &[epfd, EPOLL_CTL_ADD, tfd, add.0]), 0);

    Globals {
        tfd,
        epfd,
        ev: m.room(EPOLL_EVENT_SIZE),
        ten_ms: m.value([0, 0, 0, 10 * 1000 * 1000]),
        disarmed: m.value([0; 4]),
        ticks: m.room(1),
    }
}

fn test_disarm_clears_readiness(g: Globals) {
    g.settime(g.ten_ms);
    assert_eq!(g.wait(1000), 1);

    // Disarming resets the expiration count, so the fd is no longer readable.
    g.settime(g.disarmed);
    assert_eq!(g.wait(0), 0);
    assert_eq!(g.read(), -EAGAIN);
}

fn test_read_clears_readiness(g: Globals) {
    g.settime(g.ten_ms);
    assert_eq!(g.wait(1000), 1);

    assert_eq!(g.read(), 8);
    assert_eq!(g.ticks.load(), 1);
    assert_eq!(g.wait(0), 0);
}

fn test_rearm_restores_readiness(g: Globals) {
    g.settime(g.ten_ms);
    assert_eq!(g.wait(1000), 1);

    // Rearming also resets the count; the fd becomes readable again only when
    // the new timeout expires.
    g.settime(g.ten_ms);
    assert_eq!(g.wait(0), 0);
    assert_eq!(g.wait(1000), 1);
    assert_eq!(g.read(), 8);
    assert_eq!(g.ticks.load(), 1);
}

fn test_cleanup(g: Globals) {
    assert_eq!(syscall(CLOSE, &[g.epfd]), 0);
    assert_eq!(syscall(CLOSE, &[g.tfd]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let g = setup_create(&mut m);
    test_disarm_clears_readiness(g);
    test_read_clears_readiness(g);
    test_rearm_restores_readiness(g);
    test_cleanup(g);
    exit_group(0)
}
