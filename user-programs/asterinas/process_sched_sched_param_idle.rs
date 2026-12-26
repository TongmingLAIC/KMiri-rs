//! Asterinas, `process/sched/sched_param_idle.c`: a thread and the main thread
//! of the same process each set their own scheduler to `SCHED_IDLE` and sleep
//! for a second; then the main thread joins the thread.
#![forbid(unsafe_code)]

use kmiri_user::*;

const SCHED_SETSCHEDULER: usize = 144;
const CLOCK_NANOSLEEP: usize = 230;

// `sched_setscheduler(0, SCHED_IDLE, { .sched_priority = 0 })`.
const SCHED_IDLE: usize = 5;
const CLOCK_REALTIME: usize = 0;

/// `test`: the calling thread's scheduler becomes `SCHED_IDLE` with priority
/// zero, then it sleeps for a second.
fn test(param: UPtr<u32>, delay: UPtr<[i64; 2]>) {
    assert_eq!(syscall(SCHED_SETSCHEDULER, &[0, SCHED_IDLE, param.0]), 0);
    // `sleep(1)`: the C library makes it a `clock_nanosleep` whose request and
    // remainder are the same `struct timespec`.
    syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, delay.0, delay.0]);
}

pub fn main() {
    let mut m = User::new(0x8000);

    let thread_param = m.value(0u32);
    let thread_delay = m.value([1i64, 0i64]);
    let thread = spawn(move || test(thread_param, thread_delay));

    let param = m.value(0u32);
    let delay = m.value([1i64, 0i64]);
    test(param, delay);

    thread.join();
    print(m.room(16), "Test completed\n");
    exit_group(0)
}
