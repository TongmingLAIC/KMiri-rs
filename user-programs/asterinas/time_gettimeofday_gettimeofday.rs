//! Asterinas, `time/gettimeofday/gettimeofday.c`: `gettimeofday` fails with
//! `EFAULT` when the pointer to its `struct timezone` or to its `struct
//! timeval` is not a valid address, and succeeds with both pointers null, with
//! a `timeval`, and with a `timezone`.
//! From `time/gettimeofday/gettimeofday.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const GETTIMEOFDAY: usize = 96;

// The errors of the test.
const EFAULT: isize = 14;

/// The address that the test passes where the kernel cannot read or write:
/// `(void *)0xDEAD0000`.
const BAD_ADDRESS: usize = 0xDEAD_0000;

/// `test_gettimeofday_invalid_tz_efault`: a `timezone` pointer that is not
/// mapped.
fn test_gettimeofday_invalid_tz_efault(_m: &mut User) {
    assert_eq!(syscall(GETTIMEOFDAY, &[0, BAD_ADDRESS]), -EFAULT);
}

/// `test_gettimeofday_invalid_tv_efault`: a `timeval` pointer that is not
/// mapped.
fn test_gettimeofday_invalid_tv_efault(_m: &mut User) {
    assert_eq!(syscall(GETTIMEOFDAY, &[BAD_ADDRESS, 0]), -EFAULT);
}

/// `test_gettimeofday_both_null_success`: the call needs neither pointer.
fn test_gettimeofday_both_null_success(_m: &mut User) {
    assert_eq!(syscall(GETTIMEOFDAY, &[0, 0]), 0);
}

/// `test_gettimeofday_valid_tv`: the C's `struct timeval tv = { 0 }`, two
/// zeroed 64-bit fields, `tv_sec` and `tv_usec`.
fn test_gettimeofday_valid_tv(m: &mut User) {
    let tv = m.value([0i64; 2]);
    assert_eq!(syscall(GETTIMEOFDAY, &[tv.0, 0]), 0);
}

/// `test_gettimeofday_valid_tz`: the C's `struct timezone tz = { 0 }`, two
/// zeroed 32-bit fields, `tz_minuteswest` and `tz_dsttime`.
fn test_gettimeofday_valid_tz(m: &mut User) {
    let tz = m.value([0i32; 2]);
    assert_eq!(syscall(GETTIMEOFDAY, &[0, tz.0]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    test_gettimeofday_invalid_tz_efault(&mut m);
    test_gettimeofday_invalid_tv_efault(&mut m);
    test_gettimeofday_both_null_success(&mut m);
    test_gettimeofday_valid_tv(&mut m);
    test_gettimeofday_valid_tz(&mut m);
    exit_group(0)
}
