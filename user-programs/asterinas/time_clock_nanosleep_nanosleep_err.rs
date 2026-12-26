//! Asterinas, `time/clock_nanosleep/nanosleep_err.c`: `clock_nanosleep` with
//! the flag `0xdeadbeef`, which is neither 0 nor `TIMER_ABSTIME`: Linux
//! ignores the unknown bits, and the call succeeds.
//! From `time/clock_nanosleep/nanosleep_err.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

const CLOCK_NANOSLEEP: usize = 230;
const CLOCK_MONOTONIC: usize = 1;

/// The flag (`0xdeadbeef`): neither 0 nor `TIMER_ABSTIME`; Linux ignores the
/// unknown bits.
const UNKNOWN_FLAGS: usize = 0xdead_beef;

/// `test_clock_nanosleep_unknown_flag_bit`: a `clock_nanosleep` whose flag has
/// unknown bits succeeds.
fn test_clock_nanosleep_unknown_flag_bit(m: &mut User) {
    let req = m.value([0i64, 0i64]);
    assert_eq!(
        syscall(CLOCK_NANOSLEEP, &[CLOCK_MONOTONIC, UNKNOWN_FLAGS, req.0, 0]),
        0
    );
}

pub fn main() {
    let mut m = User::new(0x8000);
    test_clock_nanosleep_unknown_flag_bit(&mut m);
    exit_group(0)
}
