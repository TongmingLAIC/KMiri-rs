//! Asterinas, `process/sched/sched_param_getset.c`: the scheduling policy and
//! priority of a process are read and set, with the errors for bad pids,
//! policies, priorities and pointers, and each policy has its range of
//! priorities. From `sched_param_getset.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const SCHED_SETPARAM: usize = 142;
const SCHED_GETPARAM: usize = 143;
const SCHED_SETSCHEDULER: usize = 144;
const SCHED_GETSCHEDULER: usize = 145;
const SCHED_GET_PRIORITY_MAX: usize = 146;
const SCHED_GET_PRIORITY_MIN: usize = 147;
const CLOCK_NANOSLEEP: usize = 230;

// Errors.
const ESRCH: isize = 3;
const EFAULT: isize = 14;
const EINVAL: isize = 22;

// Scheduling policies.
const SCHED_OTHER: usize = 0;
const SCHED_FIFO: usize = 1;
const SCHED_RR: usize = 2;
const SCHED_IDLE: usize = 5;

const CLOCK_REALTIME: usize = 0;

/// A negative pid, or policy, as the `int` that arrives.
const NEGATIVE: usize = -100isize as usize;
/// A number that is no process, policy or priority.
const HUGE: usize = 1_234_567_890;

/// `usleep(microseconds)`.
fn usleep(m: &mut User, microseconds: i64) {
    let time = m.value([microseconds / 1_000_000, microseconds % 1_000_000 * 1000]);
    syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, time.0, 0]);
}

fn test_sched_param(m: &mut User) {
    // `struct sched_param` is its `sched_priority`.
    let param = m.room::<i32>(1);
    let get_param = |pid: usize, at: usize| syscall(SCHED_GETPARAM, &[pid, at]);
    let set_scheduler =
        |pid: usize, policy: usize, at: usize| syscall(SCHED_SETSCHEDULER, &[pid, policy, at]);
    let set_param = |pid: usize, at: usize| syscall(SCHED_SETPARAM, &[pid, at]);

    assert_eq!(syscall(SCHED_GETSCHEDULER, &[NEGATIVE]), -EINVAL);
    assert_eq!(syscall(SCHED_GETSCHEDULER, &[HUGE]), -ESRCH);
    assert_eq!(syscall(SCHED_GETSCHEDULER, &[0]), SCHED_OTHER as isize);

    assert_eq!(get_param(0, 0), -EINVAL);
    assert_eq!(get_param(0, 1), -EFAULT);
    assert_eq!(get_param(0, param.0), 0);
    assert_eq!(param.load(), 0);

    param.store(50);
    assert_eq!(set_scheduler(0, SCHED_FIFO, 0), -EINVAL);
    assert_eq!(set_scheduler(0, SCHED_FIFO, 1), -EFAULT);
    assert_eq!(set_scheduler(0, HUGE, param.0), -EINVAL);
    assert_eq!(set_scheduler(NEGATIVE, SCHED_FIFO, param.0), -EINVAL);
    assert_eq!(set_scheduler(HUGE, SCHED_FIFO, param.0), -ESRCH);
    assert_eq!(set_scheduler(0, SCHED_FIFO, param.0), 0);
    usleep(m, 200 * 1000);

    assert_eq!(syscall(SCHED_GETSCHEDULER, &[0]), SCHED_FIFO as isize);
    assert_eq!(get_param(0, param.0), 0);
    assert_eq!(param.load(), 50);

    param.store(HUGE as i32);
    assert_eq!(set_param(0, 0), -EINVAL);
    assert_eq!(set_param(0, 1), -EFAULT);
    assert_eq!(set_param(NEGATIVE, param.0), -EINVAL);
    assert_eq!(set_param(HUGE, param.0), -ESRCH);
    assert_eq!(set_param(0, param.0), -EINVAL);
    param.store(51);
    assert_eq!(set_param(0, param.0), 0);
    usleep(m, 200 * 1000);

    assert_eq!(get_param(0, param.0), 0);
    assert_eq!(param.load(), 51);
}

fn test_sched_prio_limit() {
    let max = |policy: usize| syscall(SCHED_GET_PRIORITY_MAX, &[policy]);
    let min = |policy: usize| syscall(SCHED_GET_PRIORITY_MIN, &[policy]);

    assert_eq!(max(NEGATIVE), -EINVAL);
    assert_eq!(max(HUGE), -EINVAL);
    assert_eq!(min(NEGATIVE), -EINVAL);
    assert_eq!(min(HUGE), -EINVAL);

    assert_eq!(max(SCHED_OTHER), 0);
    assert_eq!(min(SCHED_OTHER), 0);

    assert_eq!(max(SCHED_FIFO), 99);
    assert_eq!(min(SCHED_FIFO), 1);

    assert_eq!(max(SCHED_RR), 99);
    assert_eq!(min(SCHED_RR), 1);

    assert_eq!(max(SCHED_IDLE), 0);
    assert_eq!(min(SCHED_IDLE), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    test_sched_param(&mut m);
    test_sched_prio_limit();
    exit_group(0)
}
