//! Asterinas, `process/sched/sched_attr_getset.c`: `sched_getattr` and
//! `sched_setattr` accept the sizes of `struct sched_attr` that they know and
//! larger ones up to a page, and reject smaller and larger ones;
//! `sched_setattr` also rejects a tail that is not zero. From
//! `sched_attr_getset.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const SCHED_SETATTR: usize = 314;
const SCHED_GETATTR: usize = 315;

// Errors.
const E2BIG: isize = 7;
const EINVAL: isize = 22;

// The sizes of the versions of `struct sched_attr`.
const SCHED_ATTR_SIZE_VER0: u32 = 48;
const SCHED_ATTR_SIZE_VER1: u32 = 56;
const SIZEOF_SCHED_ATTR: usize = 56;

const PAGE_SIZE: u32 = 4096;
const TAIL_LEN: usize = 13;
/// `sizeof(attr.buf)`: the structure and the bytes after it.
const BUF_LEN: usize = SIZEOF_SCHED_ATTR + TAIL_LEN;

fn sched_setattr(attr: UPtr<u8>, flags: usize) -> isize {
    syscall(SCHED_SETATTR, &[0, attr.0, flags])
}

fn sched_getattr(attr: UPtr<u8>, size: usize, flags: usize) -> isize {
    syscall(SCHED_GETATTR, &[0, attr.0, size, flags])
}

/// `check_zero`: whether the bytes from `off` to `len` are 0.
fn check_zero(buf: UPtr<u8>, off: usize, len: usize) -> bool {
    (off..len).all(|i| buf.at(i).load() == 0)
}

fn test_sched_attr(m: &mut User) {
    let attr = m.room::<u8>(BUF_LEN);
    // `attr.sched.size`, its first field.
    let size = attr.field::<u32>(0);

    attr.put(&[0xff; BUF_LEN]);

    // `sched_getattr` with invalid sizes.
    assert_eq!(
        sched_getattr(attr, SCHED_ATTR_SIZE_VER0 as usize - 1, 0),
        -EINVAL
    );
    assert_eq!(sched_getattr(attr, PAGE_SIZE as usize + 1, 0), -EINVAL);

    // `sched_getattr` with valid sizes. The first check gives a comparison of
    // the size as the expected `errno`: none when the size is not that of
    // version 1.
    let r = sched_getattr(attr, SCHED_ATTR_SIZE_VER0 as usize, 0);
    assert_eq!(r, -isize::from(size.load() == SCHED_ATTR_SIZE_VER1));
    assert_eq!(sched_getattr(attr, SIZEOF_SCHED_ATTR, 0), 0);
    assert_eq!(size.load(), SCHED_ATTR_SIZE_VER1);
    assert_eq!(sched_getattr(attr, BUF_LEN, 0), 0);
    assert_eq!(size.load(), SCHED_ATTR_SIZE_VER1);
    assert!(check_zero(attr, SCHED_ATTR_SIZE_VER1 as usize, BUF_LEN));

    // `sched_setattr` with invalid sizes.
    for invalid in [SCHED_ATTR_SIZE_VER0 - 1, PAGE_SIZE + 1] {
        size.store(invalid);
        assert_eq!(sched_setattr(attr, 0), -E2BIG);
        assert_eq!(size.load(), SCHED_ATTR_SIZE_VER1);
    }

    // `sched_setattr` with valid sizes.
    for valid in [SCHED_ATTR_SIZE_VER0, SCHED_ATTR_SIZE_VER1, BUF_LEN as u32] {
        size.store(valid);
        assert_eq!(sched_setattr(attr, 0), 0);
    }

    // `sched_setattr` with valid sizes, but garbage trailing data.
    for i in 0..TAIL_LEN {
        attr.at(SIZEOF_SCHED_ATTR + i).store(i as u8 + 1);

        size.store(BUF_LEN as u32);
        // The size is updated even if `sched_setattr` fails with `E2BIG`.
        assert_eq!(sched_setattr(attr, 0), -E2BIG);
        assert_eq!(size.load(), SCHED_ATTR_SIZE_VER1);

        attr.at(SIZEOF_SCHED_ATTR + i).store(0);
    }
}

pub fn main() {
    let mut m = User::new(0x8000);
    test_sched_attr(&mut m);
    exit_group(0)
}
