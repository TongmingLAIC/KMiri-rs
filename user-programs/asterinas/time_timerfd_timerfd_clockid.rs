//! Asterinas, `time/timerfd/timerfd_clockid.c`: `timerfd_create` accepts
//! `CLOCK_REALTIME`, `CLOCK_MONOTONIC` and `CLOCK_BOOTTIME`, and rejects with
//! `EINVAL` the two CPU-time clocks, the fd clock for fd 0, and the process
//! CPU clock that `getpid` encodes.
//! From `time/timerfd/timerfd_clockid.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const GETPID: usize = 39;
const TIMERFD_CREATE: usize = 283;

// Errors.
const EINVAL: isize = 22;

// Clocks.
const CLOCK_REALTIME: usize = 0;
const CLOCK_MONOTONIC: usize = 1;
const CLOCK_PROCESS_CPUTIME_ID: usize = 2;
const CLOCK_THREAD_CPUTIME_ID: usize = 3;
const CLOCK_BOOTTIME: usize = 7;

/// The clocks that the test asks for, in the order of its array.
const SUPPORTED_CLOCKS: [usize; 3] = [CLOCK_REALTIME, CLOCK_MONOTONIC, CLOCK_BOOTTIME];

/// `(clockid_t)-5`: an `int`, which arrives as its 32 bits.
const FD_CLOCK_0: usize = 0xffff_fffb;

/// `timerfd_accepts_supported_clocks`: each clock that the kernel supports
/// gives a timerfd, which closes without error.
fn timerfd_accepts_supported_clocks(_m: &mut User) {
    for clock in SUPPORTED_CLOCKS {
        let fd = syscall(TIMERFD_CREATE, &[clock, 0]);
        assert!(fd >= 0);
        let fd = fd as usize;
        assert_eq!(syscall(CLOSE, &[fd]), 0);
    }
}

/// `timerfd_rejects_fixed_cpu_clocks`: Linux does not expose CPU-time clocks
/// through timerfd.
fn timerfd_rejects_fixed_cpu_clocks(_m: &mut User) {
    assert_eq!(
        syscall(TIMERFD_CREATE, &[CLOCK_PROCESS_CPUTIME_ID, 0]),
        -EINVAL
    );
    assert_eq!(
        syscall(TIMERFD_CREATE, &[CLOCK_THREAD_CPUTIME_ID, 0]),
        -EINVAL
    );
}

/// `timerfd_rejects_dynamic_clocks_without_panicking`: the fd clock for fd 0
/// and the process CPU clock that `getpid` encodes are both rejected.
fn timerfd_rejects_dynamic_clocks_without_panicking(_m: &mut User) {
    // The fd clock for fd 0 used to reach an unimplemented kernel path.
    assert_eq!(syscall(TIMERFD_CREATE, &[FD_CLOCK_0, 0]), -EINVAL);

    // `uint32_t encoded_process_clock = (~(uint32_t)getpid() << 3);`
    let pid = syscall(GETPID, &[]) as u32;
    let encoded_process_clock = (!pid << 3) as usize;
    assert_eq!(
        syscall(TIMERFD_CREATE, &[encoded_process_clock, 0]),
        -EINVAL
    );
}

pub fn main() {
    let mut m = User::new(0x8000);
    timerfd_accepts_supported_clocks(&mut m);
    timerfd_rejects_fixed_cpu_clocks(&mut m);
    timerfd_rejects_dynamic_clocks_without_panicking(&mut m);
    exit_group(0)
}
