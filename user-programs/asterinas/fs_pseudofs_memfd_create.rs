//! Asterinas, `fs/pseudofs/memfd_create.c`: a `memfd_create` whose name is one
//! character too long fails with `EINVAL`, and one whose name has 249
//! characters gives a descriptor that can be closed.
//! From `fs/pseudofs/memfd_create.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// The system calls, by number.
const CLOSE: usize = 3;
const MEMFD_CREATE: usize = 319;

// The flag of `memfd_create`.
const MFD_CLOEXEC: usize = 1;

// Errors.
const EINVAL: isize = 22;

/// `char name[251]` of the test.
const NAME_LEN: usize = 251;

/// `test_name_too_long`.
fn test_name_too_long(m: &mut User) {
    let name = m.room::<u8>(NAME_LEN);
    name.put(&[b'X'; NAME_LEN]);

    name.at(250).store(0);
    assert_eq!(syscall(MEMFD_CREATE, &[name.0, MFD_CLOEXEC]), -EINVAL);

    name.at(249).store(0);
    let fd = syscall(MEMFD_CREATE, &[name.0, MFD_CLOEXEC]);
    assert!(fd >= 0);
    assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    test_name_too_long(&mut m);
    exit_group(0)
}
