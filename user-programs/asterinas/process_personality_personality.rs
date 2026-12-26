//! Asterinas, `process/personality/personality.c`: `personality` starts at
//! `PER_LINUX`; setting `ADDR_NO_RANDOMIZE` succeeds and the query value then
//! reports it, and any other value is accepted as well, except the query value
//! itself, which the query reports back.
//! From `process/personality/personality.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const PERSONALITY: usize = 135;

/// `GET_PERSONALITY`, the query value of the C test.
const GET_PERSONALITY: usize = 0xffff_ffff;

/// `ADDR_NO_RANDOMIZE`, as `sys/personality.h` defines it.
const ADDR_NO_RANDOMIZE: isize = 0x0004_0000;

/// `test_personality`: the query reports `PER_LINUX` (0); setting
/// `ADDR_NO_RANDOMIZE` returns the value that was set before and the query
/// reports the new one; and `0xabcde`, which is not a personality of the kernel,
/// is accepted and reported too.
fn test_personality(_m: &mut User) {
    assert_eq!(syscall(PERSONALITY, &[GET_PERSONALITY]), 0);
    assert_eq!(syscall(PERSONALITY, &[ADDR_NO_RANDOMIZE as usize]), 0);
    assert_eq!(syscall(PERSONALITY, &[GET_PERSONALITY]), ADDR_NO_RANDOMIZE);
    // Linux accepts any value for `personality` except the query value.
    assert_eq!(syscall(PERSONALITY, &[0xabcde]), ADDR_NO_RANDOMIZE);
    assert_eq!(syscall(PERSONALITY, &[GET_PERSONALITY]), 0xabcde);
}

pub fn main() {
    let mut m = User::new(0x8000);
    test_personality(&mut m);
    exit_group(0)
}
