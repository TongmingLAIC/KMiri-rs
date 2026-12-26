//! What a timerfd does: which clocks and flags `timerfd_create` takes, the
//! zeroed state it starts in, how `read` and `readv` check the count and the
//! buffer before they consume an expiration, one-shot and periodic expiry,
//! absolute and past deadlines, what `timerfd_settime` reports of the timer it
//! replaces, and what `dup`, `epoll`, `lseek`, `pread` and `write` do with a
//! timerfd; and how a zero-length scalar read differs from an empty vector on
//! an eventfd or a signalfd.
//! From `timerfd_semantics.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const POLL: usize = 7;
const LSEEK: usize = 8;
const PREAD64: usize = 17;
const READV: usize = 19;
const DUP: usize = 32;
const FCNTL: usize = 72;
const CLOCK_GETTIME: usize = 228;
const CLOCK_NANOSLEEP: usize = 230;
const EPOLL_WAIT: usize = 232;
const EPOLL_CTL: usize = 233;
const TIMERFD_CREATE: usize = 283;
const TIMERFD_SETTIME: usize = 286;
const TIMERFD_GETTIME: usize = 287;
const SIGNALFD4: usize = 289;
const EVENTFD2: usize = 290;
const EPOLL_CREATE1: usize = 291;

// Errors.
const EINTR: isize = 4;
const EAGAIN: isize = 11;
const EFAULT: isize = 14;
const EINVAL: isize = 22;
const ESPIPE: isize = 29;

// Clocks.
const CLOCK_REALTIME: usize = 0;
const CLOCK_MONOTONIC: usize = 1;
const CLOCK_PROCESS_CPUTIME_ID: usize = 2;
const CLOCK_BOOTTIME: usize = 7;

// The flags of the calls.
const O_NONBLOCK: usize = 0x800;
const O_CLOEXEC: usize = 0x80000;
const TFD_NONBLOCK: usize = O_NONBLOCK;
const TFD_CLOEXEC: usize = O_CLOEXEC;
const TFD_TIMER_ABSTIME: usize = 1;
const EFD_NONBLOCK: usize = O_NONBLOCK;
const EFD_CLOEXEC: usize = O_CLOEXEC;
const SFD_NONBLOCK: usize = O_NONBLOCK;
const SFD_CLOEXEC: usize = O_CLOEXEC;
const EPOLL_CLOEXEC: usize = O_CLOEXEC;
const EPOLLIN: u32 = 0x001;
const EPOLL_CTL_ADD: usize = 1;
const POLLIN: i16 = 0x001;

// The commands of `fcntl`.
const F_GETFD: usize = 1;
const F_GETFL: usize = 3;
const F_SETFL: usize = 4;
const FD_CLOEXEC: usize = 1;

// `lseek`.
const SEEK_SET: usize = 0;

// The structures of the kernel interface.
/// `struct itimerspec`: `it_interval` at 0, `it_value` at 16.
const IT_VALUE: usize = 16;
const IT_INTERVAL_SEC: usize = 0;
const IT_INTERVAL_NSEC: usize = 8;
const IT_VALUE_SEC: usize = 16;
const IT_VALUE_NSEC: usize = 24;
/// `struct epoll_event`: `events` at 0, `data` at 4; 12 bytes.
const EPOLL_EVENT: usize = 12;
const EPOLL_EVENTS: usize = 0;
const EPOLL_DATA: usize = 4;
/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6; 8 bytes.
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;
/// `sigset_t` and `struct signalfd_siginfo` are both 128 bytes.
const SIGSET: usize = 128;
const SIGNALFD_SIGINFO: usize = 128;

/// `AddMilliseconds`: adds `ms` to the `timespec` `(sec, nsec)`.
fn add_milliseconds(sec: i64, nsec: i64, ms: i64) -> (i64, i64) {
    let nsec = nsec + ms * 1_000_000;
    let sec = sec + nsec / 1_000_000_000;
    (sec, nsec % 1_000_000_000)
}

/// `clock_gettime(clock, ts)`, with the assertion of the test.
fn clock_gettime(clock: usize, ts: UPtr<[i64; 2]>) {
    assert_eq!(syscall(CLOCK_GETTIME, &[clock, ts.0]), 0);
}

/// `TimerFdSemantics.CreateValidationAndInitialState`.
fn create_validation_and_initial_state(m: &mut User) {
    assert_eq!(
        syscall(TIMERFD_CREATE, &[CLOCK_PROCESS_CPUTIME_ID, 0]),
        -EINVAL
    );
    assert_eq!(
        syscall(TIMERFD_CREATE, &[CLOCK_MONOTONIC, 0x4000_0000]),
        -EINVAL
    );

    let fd = syscall(
        TIMERFD_CREATE,
        &[CLOCK_MONOTONIC, TFD_NONBLOCK | TFD_CLOEXEC],
    );
    assert!(fd >= 0);
    let fd = fd as usize;
    assert_ne!(syscall(FCNTL, &[fd, F_GETFD, 0]) & FD_CLOEXEC as isize, 0);

    let current = m.value([0i64; 4]);
    assert_eq!(syscall(TIMERFD_GETTIME, &[fd, current.0]), 0);
    assert_eq!(current.field::<i64>(IT_VALUE_SEC).load(), 0);
    assert_eq!(current.field::<i64>(IT_VALUE_NSEC).load(), 0);

    let ticks = m.value(0u64);
    assert_eq!(syscall(READ, &[fd, ticks.0, 0]), -EINVAL);
    assert_eq!(syscall(READ, &[fd, 0, 1]), -EINVAL);
    assert_eq!(syscall(READ, &[fd, ticks.0, 7]), -EINVAL);
    assert_eq!(syscall(READ, &[fd, ticks.0, 8]), -EAGAIN);

    // The count is checked before the pointer, but the protected copy that
    // reports EFAULT consumes the pending expiration.
    let expired = m.value([0i64, 0, 0, 1]);
    assert_eq!(
        syscall(TIMERFD_SETTIME, &[fd, TFD_TIMER_ABSTIME, expired.0, 0]),
        0
    );
    let ready = m.value([fd as i32, POLLIN as i32]);
    assert_eq!(syscall(POLL, &[ready.0, 1, 1000]), 1);
    assert_ne!(ready.field::<i16>(POLLFD_REVENTS).load() & POLLIN, 0);
    assert_eq!(syscall(READ, &[fd, 0, 0]), -EINVAL);
    assert_eq!(syscall(READ, &[fd, 0, 8]), -EFAULT);
    assert_eq!(syscall(READ, &[fd, ticks.0, 8]), -EAGAIN);
    syscall(CLOSE, &[fd]);
}

/// `TimerFdSemantics.OneShotPollReadAndReset`.
fn one_shot_poll_read_and_reset(m: &mut User) {
    let fd = syscall(TIMERFD_CREATE, &[CLOCK_MONOTONIC, TFD_NONBLOCK]);
    assert!(fd >= 0);
    let fd = fd as usize;
    let value = m.value([0i64, 0, 0, 50_000_000]);
    assert_eq!(syscall(TIMERFD_SETTIME, &[fd, 0, value.0, 0]), 0);

    let pfd = m.value([fd as i32, POLLIN as i32]);
    assert_eq!(syscall(POLL, &[pfd.0, 1, 1000]), 1);
    assert_eq!(pfd.field::<i16>(POLLFD_REVENTS).load(), POLLIN);

    let ticks = m.value(0u64);
    assert_eq!(syscall(READ, &[fd, ticks.0, 8]), 8);
    assert_eq!(ticks.load(), 1);
    assert_eq!(syscall(READ, &[fd, ticks.0, 8]), -EAGAIN);
    syscall(CLOSE, &[fd]);
}

/// `TimerFdSemantics.RepeatedShortOneShotsAfterCancel`.
fn repeated_short_one_shots_after_cancel(m: &mut User) {
    let fd = syscall(
        TIMERFD_CREATE,
        &[CLOCK_MONOTONIC, TFD_NONBLOCK | TFD_CLOEXEC],
    );
    assert!(fd >= 0);
    let fd = fd as usize;
    let disarmed = m.value([0i64; 4]);
    let short_timer = m.value([0i64, 0, 0, 1]);
    let pending = m.value([0i64, 0, 60, 0]);
    for i in 0..64 {
        assert_eq!(syscall(TIMERFD_SETTIME, &[fd, 0, pending.0, 0]), 0);
        assert_eq!(syscall(TIMERFD_SETTIME, &[fd, 0, disarmed.0, 0]), 0);
        assert_eq!(syscall(TIMERFD_SETTIME, &[fd, 0, short_timer.0, 0]), 0);
        let ready = m.value([fd as i32, POLLIN as i32]);
        assert_eq!(syscall(POLL, &[ready.0, 1, 1000]), 1, "iteration={i}");
        assert_ne!(ready.field::<i16>(POLLFD_REVENTS).load() & POLLIN, 0);
        let ticks = m.value(0u64);
        assert_eq!(syscall(READ, &[fd, ticks.0, 8]), 8);
        assert_eq!(ticks.load(), 1);
    }
    syscall(CLOSE, &[fd]);
}

/// `TimerFdSemantics.VectoredReadUsesScalarFallbackSemantics`.
fn vectored_read_uses_scalar_fallback_semantics(m: &mut User) {
    let fd = syscall(TIMERFD_CREATE, &[CLOCK_MONOTONIC, TFD_NONBLOCK]);
    assert!(fd >= 0);
    let fd = fd as usize;

    let expired = m.value([0i64, 0, 0, 1]);
    assert_eq!(
        syscall(TIMERFD_SETTIME, &[fd, TFD_TIMER_ABSTIME, expired.0, 0]),
        0
    );
    let ready = m.value([fd as i32, POLLIN as i32]);
    assert_eq!(syscall(POLL, &[ready.0, 1, 1000]), 1);

    let halves = m.value([0u32; 2]);
    let split = m.value([halves.0, 4, halves.at(1).0, 4]);
    assert_eq!(syscall(READV, &[fd, split.0, 2]), -EINVAL);

    let ticks = m.value(0u64);
    assert_eq!(syscall(READ, &[fd, ticks.0, 8]), 8);
    assert_eq!(ticks.load(), 1);

    assert_eq!(
        syscall(TIMERFD_SETTIME, &[fd, TFD_TIMER_ABSTIME, expired.0, 0]),
        0
    );
    ready.field::<i16>(POLLFD_REVENTS).store(0);
    assert_eq!(syscall(POLL, &[ready.0, 1, 1000]), 1);

    let invalid = m.value([0usize, 8]);
    assert_eq!(syscall(READV, &[fd, invalid.0, 1]), -EFAULT);
    assert_eq!(syscall(READ, &[fd, ticks.0, 8]), -EAGAIN);
    syscall(CLOSE, &[fd]);
}

/// `TimerFdSemantics.PeriodicAccumulatesMissedExpirations`.
fn periodic_accumulates_missed_expirations(m: &mut User) {
    let fd = syscall(TIMERFD_CREATE, &[CLOCK_BOOTTIME, 0]);
    assert!(fd >= 0);
    let fd = fd as usize;
    let value = m.value([0i64, 20_000_000, 0, 20_000_000]);
    assert_eq!(syscall(TIMERFD_SETTIME, &[fd, 0, value.0, 0]), 0);
    // `usleep(95 * 1000)`.
    let sleep = m.value([0i64, 95_000_000]);
    syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, sleep.0, 0]);

    let ticks = m.value(0u64);
    assert_eq!(syscall(READ, &[fd, ticks.0, 8]), 8);
    assert!(ticks.load() >= 3);

    let current = m.value([0i64; 4]);
    assert_eq!(syscall(TIMERFD_GETTIME, &[fd, current.0]), 0);
    assert_eq!(
        current.field::<i64>(IT_INTERVAL_SEC).load(),
        value.field::<i64>(IT_INTERVAL_SEC).load()
    );
    assert_eq!(
        current.field::<i64>(IT_INTERVAL_NSEC).load(),
        value.field::<i64>(IT_INTERVAL_NSEC).load()
    );
    assert!(current.field::<i64>(IT_VALUE_SEC).load() >= 0);
    assert!(current.field::<i64>(IT_VALUE_NSEC).load() >= 0);
    assert!(current.field::<i64>(IT_VALUE_NSEC).load() < 1_000_000_000);

    let ready = m.value([fd as i32, POLLIN as i32]);
    assert_eq!(syscall(POLL, &[ready.0, 1, 1000]), 1);
    assert_ne!(ready.field::<i16>(POLLFD_REVENTS).load() & POLLIN, 0);
    let next_ticks = m.value(0u64);
    assert_eq!(syscall(READ, &[fd, next_ticks.0, 8]), 8);
    assert!(next_ticks.load() >= 1);
    syscall(CLOSE, &[fd]);
}

/// `TimerFdSemantics.RealtimePeriodicRearmsAfterLazyExpiration`.
fn realtime_periodic_rearms_after_lazy_expiration(m: &mut User) {
    let fd = syscall(TIMERFD_CREATE, &[CLOCK_REALTIME, TFD_NONBLOCK]);
    assert!(fd >= 0);
    let fd = fd as usize;

    let now = m.value([0i64, 0]);
    clock_gettime(CLOCK_REALTIME, now);
    let [sec, nsec] = now.load();
    let (sec, nsec) = add_milliseconds(sec, nsec, 20);
    let value = m.value([0i64, 20_000_000, sec, nsec]);
    assert_eq!(
        syscall(TIMERFD_SETTIME, &[fd, TFD_TIMER_ABSTIME, value.0, 0]),
        0
    );
    // `usleep(55 * 1000)`.
    let sleep = m.value([0i64, 55_000_000]);
    syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, sleep.0, 0]);

    let ticks = m.value(0u64);
    assert_eq!(syscall(READ, &[fd, ticks.0, 8]), 8);
    assert!(ticks.load() >= 1);

    let current = m.value([0i64; 4]);
    assert_eq!(syscall(TIMERFD_GETTIME, &[fd, current.0]), 0);
    assert_eq!(
        current.field::<i64>(IT_INTERVAL_SEC).load(),
        value.field::<i64>(IT_INTERVAL_SEC).load()
    );
    assert_eq!(
        current.field::<i64>(IT_INTERVAL_NSEC).load(),
        value.field::<i64>(IT_INTERVAL_NSEC).load()
    );
    assert!(current.field::<i64>(IT_VALUE_SEC).load() >= 0);
    assert!(current.field::<i64>(IT_VALUE_NSEC).load() >= 0);
    assert!(current.field::<i64>(IT_VALUE_NSEC).load() < 1_000_000_000);

    let ready = m.value([fd as i32, POLLIN as i32]);
    assert_eq!(syscall(POLL, &[ready.0, 1, 1000]), 1);
    let next_ticks = m.value(0u64);
    assert_eq!(syscall(READ, &[fd, next_ticks.0, 8]), 8);
    assert!(next_ticks.load() >= 1);
    syscall(CLOSE, &[fd]);
}

/// `TimerFdSemantics.AbsoluteAndPastDeadlines`.
fn absolute_and_past_deadlines(m: &mut User) {
    let fd = syscall(TIMERFD_CREATE, &[CLOCK_MONOTONIC, TFD_NONBLOCK]);
    assert!(fd >= 0);
    let fd = fd as usize;
    let value = m.value([0i64; 4]);
    let ts = value.field::<[i64; 2]>(IT_VALUE);
    clock_gettime(CLOCK_MONOTONIC, ts);
    let [sec, nsec] = ts.load();
    let (sec, nsec) = add_milliseconds(sec, nsec, 40);
    value.field::<i64>(IT_VALUE_SEC).store(sec);
    value.field::<i64>(IT_VALUE_NSEC).store(nsec);
    assert_eq!(
        syscall(TIMERFD_SETTIME, &[fd, TFD_TIMER_ABSTIME, value.0, 0]),
        0
    );

    let pfd = m.value([fd as i32, POLLIN as i32]);
    assert_eq!(syscall(POLL, &[pfd.0, 1, 1000]), 1);
    let ticks = m.value(0u64);
    assert_eq!(syscall(READ, &[fd, ticks.0, 8]), 8);
    assert_eq!(ticks.load(), 1);

    value.store([0, 0, 0, 1]);
    assert_eq!(
        syscall(TIMERFD_SETTIME, &[fd, TFD_TIMER_ABSTIME, value.0, 0]),
        0
    );
    pfd.field::<i16>(POLLFD_REVENTS).store(0);
    assert_eq!(syscall(POLL, &[pfd.0, 1, 1000]), 1);
    assert_ne!(pfd.field::<i16>(POLLFD_REVENTS).load() & POLLIN, 0);
    assert_eq!(syscall(READ, &[fd, ticks.0, 8]), 8);
    assert_eq!(ticks.load(), 1);
    syscall(CLOSE, &[fd]);
}

/// `TimerFdSemantics.BoottimeOneShotsReachTheirClockDeadline`.
fn boottime_one_shots_reach_their_clock_deadline(m: &mut User) {
    let fd = syscall(
        TIMERFD_CREATE,
        &[CLOCK_BOOTTIME, TFD_NONBLOCK | TFD_CLOEXEC],
    );
    assert!(fd >= 0);
    let fd = fd as usize;

    for _ in 0..32 {
        let timer = m.value([0i64; 4]);
        let ts = timer.field::<[i64; 2]>(IT_VALUE);
        clock_gettime(CLOCK_BOOTTIME, ts);
        let [sec, nsec] = ts.load();
        let (sec, nsec) = add_milliseconds(sec, nsec, 11);
        timer.field::<i64>(IT_VALUE_SEC).store(sec);
        timer.field::<i64>(IT_VALUE_NSEC).store(nsec);
        assert_eq!(
            syscall(TIMERFD_SETTIME, &[fd, TFD_TIMER_ABSTIME, timer.0, 0]),
            0
        );

        let ready = m.value([fd as i32, POLLIN as i32]);
        assert_eq!(syscall(POLL, &[ready.0, 1, 1000]), 1);
        assert_ne!(ready.field::<i16>(POLLFD_REVENTS).load() & POLLIN, 0);
        let after = m.value([0i64, 0]);
        clock_gettime(CLOCK_BOOTTIME, after);
        let [after_sec, after_nsec] = after.load();
        assert!(after_sec > sec || (after_sec == sec && after_nsec >= nsec));

        let ticks = m.value(0u64);
        assert_eq!(syscall(READ, &[fd, ticks.0, 8]), 8);
        assert_eq!(ticks.load(), 1);
    }

    let past = m.value([0i64, 0, 0, 1]);
    assert_eq!(
        syscall(TIMERFD_SETTIME, &[fd, TFD_TIMER_ABSTIME, past.0, 0]),
        0
    );
    let ready = m.value([fd as i32, POLLIN as i32]);
    assert_eq!(syscall(POLL, &[ready.0, 1, 0]), 1);
    let ticks = m.value(0u64);
    assert_eq!(syscall(READ, &[fd, ticks.0, 8]), 8);
    assert_eq!(ticks.load(), 1);
    syscall(CLOSE, &[fd]);
}

/// `TimerFdSemantics.SameDeadlineTimersRemainIndependent`.
fn same_deadline_timers_remain_independent(m: &mut User) {
    const KTIMER_COUNT: usize = 32;

    let mut fds = [-1isize; KTIMER_COUNT];
    let poll_fds = m.room::<[i32; 2]>(KTIMER_COUNT);

    let value = m.value([0i64; 4]);
    let ts = value.field::<[i64; 2]>(IT_VALUE);
    clock_gettime(CLOCK_MONOTONIC, ts);
    let [sec, nsec] = ts.load();
    let (sec, nsec) = add_milliseconds(sec, nsec, 500);
    value.field::<i64>(IT_VALUE_SEC).store(sec);
    value.field::<i64>(IT_VALUE_NSEC).store(nsec);

    for i in 0..KTIMER_COUNT {
        let fd = syscall(TIMERFD_CREATE, &[CLOCK_MONOTONIC, TFD_NONBLOCK]);
        assert!(fd >= 0);
        fds[i] = fd;
        let fd = fd as usize;
        assert_eq!(
            syscall(TIMERFD_SETTIME, &[fd, TFD_TIMER_ABSTIME, value.0, 0]),
            0
        );
        poll_fds.at(i).field::<i32>(POLLFD_FD).store(fd as i32);
        poll_fds.at(i).field::<i16>(POLLFD_EVENTS).store(POLLIN);
        poll_fds.at(i).field::<i16>(POLLFD_REVENTS).store(0);
    }

    let disarm = m.value([0i64; 4]);
    for i in (0..KTIMER_COUNT).step_by(2) {
        assert_eq!(
            syscall(TIMERFD_SETTIME, &[fds[i] as usize, 0, disarm.0, 0]),
            0
        );
    }

    // Equal deadlines are not atomically visible to poll: collect each active
    // timer once under one monotonic timeout budget.
    let deadline = m.value([0i64, 0]);
    clock_gettime(CLOCK_MONOTONIC, deadline);
    let [deadline_sec, deadline_nsec] = deadline.load();
    let (deadline_sec, deadline_nsec) = add_milliseconds(deadline_sec, deadline_nsec, 2000);
    let mut completed = 0usize;
    while completed < KTIMER_COUNT / 2 {
        let now = m.value([0i64, 0]);
        clock_gettime(CLOCK_MONOTONIC, now);
        let [now_sec, now_nsec] = now.load();
        let remaining_ns = (deadline_sec - now_sec) * 1_000_000_000 + deadline_nsec - now_nsec;
        assert!(remaining_ns > 0, "completed timers: {completed}");
        let timeout_ms = ((remaining_ns + 999_999) / 1_000_000) as i32;
        let ready = syscall(POLL, &[poll_fds.0, KTIMER_COUNT, timeout_ms as usize]);
        if ready == -EINTR {
            continue;
        }
        assert!(ready > 0, "completed timers: {completed}");
        for i in 0..KTIMER_COUNT {
            let revents = poll_fds.at(i).field::<i16>(POLLFD_REVENTS).load();
            if revents == 0 {
                continue;
            }
            assert_eq!(revents, POLLIN);
            assert_eq!(i % 2, 1, "disarmed timer became readable: {i}");
            let ticks = m.value(0u64);
            assert_eq!(syscall(READ, &[fds[i] as usize, ticks.0, 8]), 8);
            assert_eq!(ticks.load(), 1);
            poll_fds.at(i).field::<i32>(POLLFD_FD).store(-1);
            completed += 1;
        }
    }
    assert_eq!(completed, KTIMER_COUNT / 2);
    // Cancelled timers must stay empty; consumed one-shots must not fire twice.
    for i in 0..KTIMER_COUNT {
        let ticks = m.value(0u64);
        assert_eq!(syscall(READ, &[fds[i] as usize, ticks.0, 8]), -EAGAIN);
    }
    // The destructors of `UniqueFd fds[32]` run from the last to the first.
    for i in (0..KTIMER_COUNT).rev() {
        syscall(CLOSE, &[fds[i] as usize]);
    }
}

/// `TimerFdSemantics.GetOldDisarmAndFcntlNonblock`.
fn get_old_disarm_and_fcntl_nonblock(m: &mut User) {
    let fd = syscall(TIMERFD_CREATE, &[CLOCK_REALTIME, 0]);
    assert!(fd >= 0);
    let fd = fd as usize;
    let first = m.value([1i64, 0, 2, 0]);
    assert_eq!(syscall(TIMERFD_SETTIME, &[fd, 0, first.0, 0]), 0);

    let disarm = m.value([0i64; 4]);
    let old = m.value([0i64; 4]);
    assert_eq!(syscall(TIMERFD_SETTIME, &[fd, 0, disarm.0, old.0]), 0);
    assert_eq!(old.field::<i64>(IT_INTERVAL_SEC).load(), 1);
    assert!(
        old.field::<i64>(IT_VALUE_SEC).load() > 0 || old.field::<i64>(IT_VALUE_NSEC).load() > 0
    );

    let flags = syscall(FCNTL, &[fd, F_GETFL, 0]);
    assert_eq!(
        syscall(FCNTL, &[fd, F_SETFL, (flags as usize) | O_NONBLOCK]),
        0
    );
    let ticks = m.value(0u64);
    assert_eq!(syscall(READ, &[fd, ticks.0, 8]), -EAGAIN);
    syscall(CLOSE, &[fd]);
}

/// `TimerFdSemantics.EpollDupAndIoRestrictions`.
fn epoll_dup_and_io_restrictions(m: &mut User) {
    let fd = syscall(TIMERFD_CREATE, &[CLOCK_MONOTONIC, TFD_NONBLOCK]);
    let duplicate = syscall(DUP, &[fd as usize]);
    let epoll_fd = syscall(EPOLL_CREATE1, &[EPOLL_CLOEXEC]);
    assert!(fd >= 0);
    assert!(duplicate >= 0);
    assert!(epoll_fd >= 0);
    let fd = fd as usize;
    let duplicate = duplicate as usize;
    let epoll_fd = epoll_fd as usize;

    let event = m.bytes(&[0; EPOLL_EVENT]);
    event.field::<u32>(EPOLL_EVENTS).store(EPOLLIN);
    // `event.data.fd = fd.get()`: the upper half of the union stays zero.
    event.field::<u32>(EPOLL_DATA).store(fd as u32);
    assert_eq!(
        syscall(EPOLL_CTL, &[epoll_fd, EPOLL_CTL_ADD, fd, event.0]),
        0
    );

    let value = m.value([0i64, 0, 0, 30_000_000]);
    assert_eq!(syscall(TIMERFD_SETTIME, &[duplicate, 0, value.0, 0]), 0);
    let ready = m.bytes(&[0; EPOLL_EVENT]);
    assert_eq!(syscall(EPOLL_WAIT, &[epoll_fd, ready.0, 1, 1000]), 1);
    assert_ne!(ready.field::<u32>(EPOLL_EVENTS).load() & EPOLLIN, 0);

    let ticks = m.value(0u64);
    assert_eq!(syscall(READ, &[duplicate, ticks.0, 8]), 8);
    assert_eq!(ticks.load(), 1);
    assert_eq!(syscall(LSEEK, &[fd, 123, SEEK_SET]), 0);
    assert_eq!(syscall(PREAD64, &[fd, ticks.0, 8, 0]), -ESPIPE);
    assert_eq!(syscall(WRITE, &[fd, ticks.0, 8]), -EINVAL);
    syscall(CLOSE, &[epoll_fd]);
    syscall(CLOSE, &[duplicate]);
    syscall(CLOSE, &[fd]);
}

/// `ReadOwnerAdmission.EventFdEmptyScalarDoesNotConsumeCounter`.
fn eventfd_empty_scalar_does_not_consume_counter(m: &mut User) {
    for flags in [0usize, EFD_NONBLOCK] {
        let fd = syscall(EVENTFD2, &[7, flags | EFD_CLOEXEC]);
        assert!(fd >= 0);
        let fd = fd as usize;
        assert_eq!(syscall(READ, &[fd, 0, 0]), -EINVAL);
        let empty = m.value([0usize, 0]);
        assert_eq!(syscall(READV, &[fd, empty.0, 1]), 0);
        let value = m.value(0u64);
        assert_eq!(syscall(READ, &[fd, value.0, 8]), 8);
        assert_eq!(value.load(), 7);
        assert_eq!(syscall(READ, &[fd, 0, 0]), -EINVAL);
        syscall(CLOSE, &[fd]);
    }
}

/// `ReadOwnerAdmission.SignalFdEmptyScalarValidatesRecordSize`.
fn signalfd_empty_scalar_validates_record_size(m: &mut User) {
    // `sigemptyset(&mask)`.
    let mask = m.value([0u8; SIGSET]);
    assert_eq!(mask.load(), [0u8; SIGSET]);
    for flags in [0usize, SFD_NONBLOCK] {
        let fd = syscall(SIGNALFD4, &[usize::MAX, mask.0, 8, flags | SFD_CLOEXEC]);
        assert!(fd >= 0);
        let fd = fd as usize;
        assert_eq!(syscall(READ, &[fd, 0, 0]), -EINVAL);
        let empty = m.value([0usize, 0]);
        assert_eq!(syscall(READV, &[fd, empty.0, 1]), 0);
        if (flags & SFD_NONBLOCK) != 0 {
            let record = m.value([0u8; SIGNALFD_SIGINFO]);
            assert_eq!(syscall(READ, &[fd, record.0, SIGNALFD_SIGINFO]), -EAGAIN);
        }
        syscall(CLOSE, &[fd]);
    }
}

pub fn main() {
    let mut m = User::new(0x8000);
    create_validation_and_initial_state(&mut m);
    one_shot_poll_read_and_reset(&mut m);
    repeated_short_one_shots_after_cancel(&mut m);
    vectored_read_uses_scalar_fallback_semantics(&mut m);
    periodic_accumulates_missed_expirations(&mut m);
    realtime_periodic_rearms_after_lazy_expiration(&mut m);
    absolute_and_past_deadlines(&mut m);
    boottime_one_shots_reach_their_clock_deadline(&mut m);
    same_deadline_timers_remain_independent(&mut m);
    get_old_disarm_and_fcntl_nonblock(&mut m);
    epoll_dup_and_io_restrictions(&mut m);
    eventfd_empty_scalar_does_not_consume_counter(&mut m);
    signalfd_empty_scalar_validates_record_size(&mut m);
    exit_group(0)
}
