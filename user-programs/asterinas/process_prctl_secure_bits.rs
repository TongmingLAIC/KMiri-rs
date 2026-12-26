//! Asterinas, `process/prctl/secure_bits.c`: the securebits of a process are
//! read and set with `prctl`; unknown bits are refused, and a locked bit can
//! neither be cleared nor unlocked. From `secure_bits.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const PRCTL: usize = 157;

// Errors.
const EPERM: isize = 1;

// `prctl`, and the securebits.
const PR_GET_SECUREBITS: usize = 27;
const PR_SET_SECUREBITS: usize = 28;
const SECBIT_NO_SETUID_FIXUP: usize = 1 << 2;
const SECBIT_KEEP_CAPS: usize = 1 << 4;
const SECBIT_KEEP_CAPS_LOCKED: usize = 1 << 5;

fn get_securebits() -> isize {
    syscall(PRCTL, &[PR_GET_SECUREBITS])
}

fn set_securebits(bits: usize) -> isize {
    syscall(PRCTL, &[PR_SET_SECUREBITS, bits])
}

fn test_get_initial_securebits() {
    // Initially, all securebits should be 0.
    assert_eq!(get_securebits(), 0);
}

fn test_set_and_get_keep_caps() {
    let initial_bits = ok(get_securebits());

    // Set the KEEP_CAPS bit.
    assert_eq!(set_securebits(initial_bits | SECBIT_KEEP_CAPS), 0);
    assert_eq!(ok(get_securebits()) & SECBIT_KEEP_CAPS, SECBIT_KEEP_CAPS);

    // Clear the KEEP_CAPS bit.
    assert_eq!(set_securebits(initial_bits & !SECBIT_KEEP_CAPS), 0);
    assert_eq!(ok(get_securebits()) & SECBIT_KEEP_CAPS, 0);

    // Restore the initial state.
    assert_eq!(set_securebits(initial_bits), 0);
}

fn test_set_multiple_bits() {
    let initial_bits = ok(get_securebits());
    let combined_bits = SECBIT_KEEP_CAPS | SECBIT_NO_SETUID_FIXUP;

    // Set both KEEP_CAPS and NO_SETUID_FIXUP.
    assert_eq!(set_securebits(initial_bits | combined_bits), 0);
    assert_eq!(ok(get_securebits()) & combined_bits, combined_bits);

    // Restore the initial state.
    assert_eq!(set_securebits(initial_bits), 0);
}

fn test_set_invalid_bits() {
    assert_eq!(set_securebits(1 << 30), -EPERM);
}

fn test_lock_keep_caps_bit() {
    let initial_bits = ok(get_securebits());
    let locked = SECBIT_KEEP_CAPS | SECBIT_KEEP_CAPS_LOCKED;

    // Set and lock the KEEP_CAPS bit.
    assert_eq!(set_securebits(initial_bits | locked), 0);
    assert_eq!(ok(get_securebits()) & locked, locked);

    // Clearing the locked KEEP_CAPS bit should fail.
    assert_eq!(set_securebits(initial_bits & !SECBIT_KEEP_CAPS), -EPERM);

    // Unlocking the KEEP_CAPS_LOCKED bit should fail.
    assert_eq!(
        set_securebits(initial_bits & !SECBIT_KEEP_CAPS_LOCKED),
        -EPERM
    );

    // The bit is still set and locked.
    assert_eq!(ok(get_securebits()) & locked, locked);
}

pub fn main() {
    test_get_initial_securebits();
    test_set_and_get_keep_caps();
    test_set_multiple_bits();
    test_set_invalid_bits();
    test_lock_keep_caps_bit();
    exit_group(0)
}
