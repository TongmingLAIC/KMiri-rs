//! Asterinas, `io/eventfd2/eventfd2_err.c`: an `eventfd2` whose initial value
//! has bits above the low 32 keeps only those low bits, so the counter starts
//! at 1; and on a non-blocking descriptor a write of `UINT64_MAX` fails with
//! `EINVAL`, a write of the largest value that the counter can hold succeeds
//! once and then gives `EAGAIN`, and writes of zero succeed.
//! From `io/eventfd2/eventfd2_err.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// The system calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const EVENTFD2: usize = 290;

// Errors.
const EINVAL: isize = 22;
const EAGAIN: isize = 11;

// The flags of `eventfd2`.
const EFD_NONBLOCK: usize = 0x800;

// `0x100000001`: the initial value of the first descriptor, of which the
// kernel keeps the low 32 bits.
const LARGE_INITVAL: usize = 0x1_0000_0001;

/// `setup_create_eventfd_with_large_initval`: the call must not fail, and the
/// descriptor is what it returns.
fn create_eventfd_with_large_initval() -> usize {
    let fd = syscall(EVENTFD2, &[LARGE_INITVAL, 0]);
    assert!(fd >= 0);
    fd as usize
}

/// `test_initval_truncated_to_u32`: `read` returns the 8 bytes of the counter,
/// and the counter is 1, the low 32 bits of the initial value.
fn initval_truncated_to_u32(m: &mut User, efd: usize) {
    let val = m.value(0u64);
    let ret = syscall(READ, &[efd, val.0, 8]);
    assert_eq!(ret, 8);
    assert_eq!(val.load(), 1);
}

/// `setup_close_first_efd`.
fn close_first_efd(efd: usize) {
    assert_eq!(syscall(CLOSE, &[efd]), 0);
}

/// `setup_create_nonblocking_eventfd`: the C library makes `eventfd` one
/// `eventfd2`.
fn create_nonblocking_eventfd() -> usize {
    let fd = syscall(EVENTFD2, &[0, EFD_NONBLOCK]);
    assert!(fd >= 0);
    fd as usize
}

/// `test_write_ullong_max_returns_einval`: `UINT64_MAX` cannot be added to the
/// counter, `UINT64_MAX - 1` can be written once, and 0 can be written twice.
fn write_ullong_max_returns_einval(m: &mut User, efd: usize) {
    // `uint64_t val = UINT64_MAX;`
    let val = m.value(u64::MAX);
    assert_eq!(syscall(WRITE, &[efd, val.0, 8]), -EINVAL);

    // `val -= 1;`: the largest value that the counter can hold.
    val.store(u64::MAX - 1);
    ok(syscall(WRITE, &[efd, val.0, 8]));
    // The counter is full now, and the descriptor does not block.
    assert_eq!(syscall(WRITE, &[efd, val.0, 8]), -EAGAIN);

    // `val = 0;`
    val.store(0);
    ok(syscall(WRITE, &[efd, val.0, 8]));
    ok(syscall(WRITE, &[efd, val.0, 8]));
}

/// `setup_cleanup`.
fn cleanup(efd: usize) {
    assert_eq!(syscall(CLOSE, &[efd]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let efd = create_eventfd_with_large_initval();
    initval_truncated_to_u32(&mut m, efd);
    close_first_efd(efd);
    let efd = create_nonblocking_eventfd();
    write_ullong_max_returns_einval(&mut m, efd);
    cleanup(efd);
    exit_group(0)
}
