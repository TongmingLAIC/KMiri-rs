//! Asterinas, `io/epoll/epoll_cycle.c`: an epoll file cannot be the target of
//! any `epoll_ctl` command, whether it is referred to by the same fd or by a
//! duplicated one.
//! From `io/epoll/epoll_cycle.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const DUP: usize = 32;
const EPOLL_CTL: usize = 233;
const EPOLL_CREATE1: usize = 291;

// Errors.
const EINVAL: isize = 22;

// What `epoll_ctl` does, and the event that the test asks for.
const EPOLL_CTL_ADD: usize = 1;
const EPOLL_CTL_DEL: usize = 2;
const EPOLL_CTL_MOD: usize = 3;
const EPOLLIN: u32 = 0x001;

/// `struct epoll_event`: `events` at 0 and `data` at 4; 12 bytes.
const EPOLL_EVENT_SIZE: usize = 12;
const EPOLL_EVENTS: usize = 0;

/// `test_epoll_self_disallowed`: no command of `epoll_ctl` takes an epoll
/// file as its target, through the fd that made it or through a duplicate.
fn epoll_self_disallowed(m: &mut User) {
    // `struct epoll_event ev = { .events = EPOLLIN, .data.u64 = 0 };`
    let ev = m.bytes(&[0; EPOLL_EVENT_SIZE]);
    ev.field::<u32>(EPOLL_EVENTS).store(EPOLLIN);

    let epfd = ok(syscall(EPOLL_CREATE1, &[0]));
    let dup_epfd = ok(syscall(DUP, &[epfd]));

    assert_eq!(
        syscall(EPOLL_CTL, &[epfd, EPOLL_CTL_ADD, epfd, ev.0]),
        -EINVAL
    );
    assert_eq!(
        syscall(EPOLL_CTL, &[epfd, EPOLL_CTL_ADD, dup_epfd, ev.0]),
        -EINVAL
    );
    assert_eq!(
        syscall(EPOLL_CTL, &[dup_epfd, EPOLL_CTL_ADD, epfd, ev.0]),
        -EINVAL
    );

    assert_eq!(syscall(EPOLL_CTL, &[epfd, EPOLL_CTL_DEL, epfd, 0]), -EINVAL);
    assert_eq!(
        syscall(EPOLL_CTL, &[epfd, EPOLL_CTL_DEL, dup_epfd, 0]),
        -EINVAL
    );
    assert_eq!(
        syscall(EPOLL_CTL, &[dup_epfd, EPOLL_CTL_DEL, epfd, 0]),
        -EINVAL
    );

    assert_eq!(
        syscall(EPOLL_CTL, &[epfd, EPOLL_CTL_MOD, epfd, ev.0]),
        -EINVAL
    );
    assert_eq!(
        syscall(EPOLL_CTL, &[epfd, EPOLL_CTL_MOD, dup_epfd, ev.0]),
        -EINVAL
    );
    assert_eq!(
        syscall(EPOLL_CTL, &[dup_epfd, EPOLL_CTL_MOD, epfd, ev.0]),
        -EINVAL
    );

    assert_eq!(syscall(CLOSE, &[epfd]), 0);
    assert_eq!(syscall(CLOSE, &[dup_epfd]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    epoll_self_disallowed(&mut m);
    exit_group(0)
}
