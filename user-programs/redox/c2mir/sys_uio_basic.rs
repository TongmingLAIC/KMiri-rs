// Auto-generated from Redox/relibc/tests/sys_uio/basic.c by tool/kmiri-c2mir/transpile.py.
// Do not edit by hand; re-run `python3 tool/kmiri-c2mir/transpile.py`.
#![allow(
    dead_code,
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    unused_assignments,
    unused_mut,
    unused_parens,
    unused_unsafe,
    clippy::all
)]

#[inline(always)]
unsafe fn __assert_fail(func: *const ::core::ffi::c_char, file: *const ::core::ffi::c_char, line: ::core::ffi::c_int, cond: *const ::core::ffi::c_char) -> ! {
    unsafe { relibc::header::assert::__assert_fail(func, file, line, cond) }
}
#[inline(always)]
unsafe fn __errno_location() -> *mut ::core::ffi::c_int {
    unsafe { relibc::header::errno::__errno_location() }
}
#[inline(always)]
unsafe fn memcmp(s1: *const ::core::ffi::c_void, s2: *const ::core::ffi::c_void, n: size_t) -> ::core::ffi::c_int {
    unsafe { relibc::header::string::memcmp(s1, s2, n as usize) }
}
#[inline(always)]
unsafe fn readv(fd: ::core::ffi::c_int, iov: *const iovec, iovcnt: ::core::ffi::c_int) -> ssize_t {
    const { assert!(core::mem::size_of::<iovec>() == core::mem::size_of::<relibc::header::bits_iovec::iovec>() && core::mem::align_of::<iovec>() == core::mem::align_of::<relibc::header::bits_iovec::iovec>()); }
    unsafe { (relibc::header::sys_uio::readv(fd, iov.cast::<relibc::header::bits_iovec::iovec>(), iovcnt)) as ssize_t }
}
#[inline(always)]
unsafe fn writev(fd: ::core::ffi::c_int, iov: *const iovec, iovcnt: ::core::ffi::c_int) -> ssize_t {
    const { assert!(core::mem::size_of::<iovec>() == core::mem::size_of::<relibc::header::bits_iovec::iovec>() && core::mem::align_of::<iovec>() == core::mem::align_of::<relibc::header::bits_iovec::iovec>()); }
    unsafe { (relibc::header::sys_uio::writev(fd, iov.cast::<relibc::header::bits_iovec::iovec>(), iovcnt)) as ssize_t }
}
#[inline(always)]
unsafe fn close(fildes: ::core::ffi::c_int) -> ::core::ffi::c_int {
    unsafe { relibc::header::unistd::close(fildes) }
}
#[inline(always)]
unsafe fn pipe(fildes: *mut ::core::ffi::c_int) -> ::core::ffi::c_int {
    unsafe { relibc::header::unistd::pipe(fildes) }
}
pub type size_t = usize;
pub type ssize_t = isize;
#[derive(Copy, Clone)]
#[repr(C)]
pub struct iovec {
    pub iov_base: *mut ::core::ffi::c_void,
    pub iov_len: size_t,
}
unsafe fn main_0() -> ::core::ffi::c_int {
    let mut pip: [::core::ffi::c_int; 2] = [0; 2];
    (pipe(&raw mut pip as *mut ::core::ffi::c_int) == 0 as ::core::ffi::c_int || {
        __assert_fail(
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
            10 as ::core::ffi::c_int,
            b"pipe(pip) == 0\0" as *const u8 as *const ::core::ffi::c_char,
        );
        0 as ::core::ffi::c_int != 0
    }) as ::core::ffi::c_int;
    let mut p1: *mut ::core::ffi::c_char =
        b"Hello \0" as *const u8 as *const ::core::ffi::c_char as *mut ::core::ffi::c_char;
    let mut p2: *mut ::core::ffi::c_char =
        b"World\0" as *const u8 as *const ::core::ffi::c_char as *mut ::core::ffi::c_char;
    let mut p3: *mut ::core::ffi::c_char =
        b"!\0" as *const u8 as *const ::core::ffi::c_char as *mut ::core::ffi::c_char;
    let mut wv: [iovec; 3] = [
        iovec {
            iov_base: p1 as *mut ::core::ffi::c_void,
            iov_len: 6 as size_t,
        },
        iovec {
            iov_base: p2 as *mut ::core::ffi::c_void,
            iov_len: 5 as size_t,
        },
        iovec {
            iov_base: p3 as *mut ::core::ffi::c_void,
            iov_len: 1 as size_t,
        },
    ];
    (writev(
        pip[1 as ::core::ffi::c_int as usize],
        &raw mut wv as *mut iovec,
        3 as ::core::ffi::c_int,
    ) == 12 as ssize_t
        || {
            __assert_fail(
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
                20 as ::core::ffi::c_int,
                b"writev(pip[1], wv, 3) == 12\0" as *const u8 as *const ::core::ffi::c_char,
            );
            0 as ::core::ffi::c_int != 0
        }) as ::core::ffi::c_int;
    let mut b1: [::core::ffi::c_char; 6] = [
        0 as ::core::ffi::c_int as ::core::ffi::c_char,
        0,
        0,
        0,
        0,
        0,
    ];
    let mut b2: [::core::ffi::c_char; 5] =
        [0 as ::core::ffi::c_int as ::core::ffi::c_char, 0, 0, 0, 0];
    let mut b3: [::core::ffi::c_char; 1] = [0 as ::core::ffi::c_int as ::core::ffi::c_char];
    let mut rv: [iovec; 3] = [
        iovec {
            iov_base: &raw mut b1 as *mut ::core::ffi::c_char as *mut ::core::ffi::c_void,
            iov_len: 6 as size_t,
        },
        iovec {
            iov_base: &raw mut b2 as *mut ::core::ffi::c_char as *mut ::core::ffi::c_void,
            iov_len: 5 as size_t,
        },
        iovec {
            iov_base: &raw mut b3 as *mut ::core::ffi::c_char as *mut ::core::ffi::c_void,
            iov_len: 1 as size_t,
        },
    ];
    (readv(
        pip[0 as ::core::ffi::c_int as usize],
        &raw mut rv as *mut iovec,
        3 as ::core::ffi::c_int,
    ) == 12 as ssize_t
        || {
            __assert_fail(
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
                30 as ::core::ffi::c_int,
                b"readv(pip[0], rv, 3) == 12\0" as *const u8 as *const ::core::ffi::c_char,
            );
            0 as ::core::ffi::c_int != 0
        }) as ::core::ffi::c_int;
    (memcmp(
        &raw mut b1 as *mut ::core::ffi::c_char as *const ::core::ffi::c_void,
        b"Hello \0" as *const u8 as *const ::core::ffi::c_char as *const ::core::ffi::c_void,
        6 as size_t,
    ) == 0 as ::core::ffi::c_int
        || {
            __assert_fail(
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
                31 as ::core::ffi::c_int,
                b"memcmp(b1, \"Hello \", 6) == 0\0" as *const u8 as *const ::core::ffi::c_char,
            );
            0 as ::core::ffi::c_int != 0
        }) as ::core::ffi::c_int;
    (memcmp(
        &raw mut b2 as *mut ::core::ffi::c_char as *const ::core::ffi::c_void,
        b"World\0" as *const u8 as *const ::core::ffi::c_char as *const ::core::ffi::c_void,
        5 as size_t,
    ) == 0 as ::core::ffi::c_int
        || {
            __assert_fail(
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
                32 as ::core::ffi::c_int,
                b"memcmp(b2, \"World\", 5) == 0\0" as *const u8 as *const ::core::ffi::c_char,
            );
            0 as ::core::ffi::c_int != 0
        }) as ::core::ffi::c_int;
    (memcmp(
        &raw mut b3 as *mut ::core::ffi::c_char as *const ::core::ffi::c_void,
        b"!\0" as *const u8 as *const ::core::ffi::c_char as *const ::core::ffi::c_void,
        1 as size_t,
    ) == 0 as ::core::ffi::c_int
        || {
            __assert_fail(
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
                33 as ::core::ffi::c_int,
                b"memcmp(b3, \"!\", 1) == 0\0" as *const u8 as *const ::core::ffi::c_char,
            );
            0 as ::core::ffi::c_int != 0
        }) as ::core::ffi::c_int;
    let mut one: [iovec; 1] = [iovec {
        iov_base: &raw mut b1 as *mut ::core::ffi::c_char as *mut ::core::ffi::c_void,
        iov_len: 6 as size_t,
    }];
    *__errno_location() = 0 as ::core::ffi::c_int;
    (readv(
        pip[0 as ::core::ffi::c_int as usize],
        &raw mut one as *mut iovec,
        -(1 as ::core::ffi::c_int),
    ) == -(1 as ::core::ffi::c_int) as ssize_t
        || {
            __assert_fail(
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
                37 as ::core::ffi::c_int,
                b"readv(pip[0], one, -1) == -1\0" as *const u8 as *const ::core::ffi::c_char,
            );
            0 as ::core::ffi::c_int != 0
        }) as ::core::ffi::c_int;
    (*__errno_location() == 22 as ::core::ffi::c_int || {
        __assert_fail(
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
            38 as ::core::ffi::c_int,
            b"errno == EINVAL\0" as *const u8 as *const ::core::ffi::c_char,
        );
        0 as ::core::ffi::c_int != 0
    }) as ::core::ffi::c_int;
    *__errno_location() = 0 as ::core::ffi::c_int;
    (writev(
        pip[1 as ::core::ffi::c_int as usize],
        &raw mut one as *mut iovec,
        -(1 as ::core::ffi::c_int),
    ) == -(1 as ::core::ffi::c_int) as ssize_t
        || {
            __assert_fail(
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
                40 as ::core::ffi::c_int,
                b"writev(pip[1], one, -1) == -1\0" as *const u8 as *const ::core::ffi::c_char,
            );
            0 as ::core::ffi::c_int != 0
        }) as ::core::ffi::c_int;
    (*__errno_location() == 22 as ::core::ffi::c_int || {
        __assert_fail(
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
            41 as ::core::ffi::c_int,
            b"errno == EINVAL\0" as *const u8 as *const ::core::ffi::c_char,
        );
        0 as ::core::ffi::c_int != 0
    }) as ::core::ffi::c_int;
    *__errno_location() = 0 as ::core::ffi::c_int;
    (readv(
        pip[0 as ::core::ffi::c_int as usize],
        &raw mut one as *mut iovec,
        1024 as ::core::ffi::c_int + 1 as ::core::ffi::c_int,
    ) == -(1 as ::core::ffi::c_int) as ssize_t
        || {
            __assert_fail(
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
                44 as ::core::ffi::c_int,
                b"readv(pip[0], one, IOV_MAX + 1) == -1\0" as *const u8
                    as *const ::core::ffi::c_char,
            );
            0 as ::core::ffi::c_int != 0
        }) as ::core::ffi::c_int;
    (*__errno_location() == 22 as ::core::ffi::c_int || {
        __assert_fail(
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
            45 as ::core::ffi::c_int,
            b"errno == EINVAL\0" as *const u8 as *const ::core::ffi::c_char,
        );
        0 as ::core::ffi::c_int != 0
    }) as ::core::ffi::c_int;
    *__errno_location() = 0 as ::core::ffi::c_int;
    (writev(
        pip[1 as ::core::ffi::c_int as usize],
        &raw mut one as *mut iovec,
        1024 as ::core::ffi::c_int + 1 as ::core::ffi::c_int,
    ) == -(1 as ::core::ffi::c_int) as ssize_t
        || {
            __assert_fail(
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
                47 as ::core::ffi::c_int,
                b"writev(pip[1], one, IOV_MAX + 1) == -1\0" as *const u8
                    as *const ::core::ffi::c_char,
            );
            0 as ::core::ffi::c_int != 0
        }) as ::core::ffi::c_int;
    (*__errno_location() == 22 as ::core::ffi::c_int || {
        __assert_fail(
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
            48 as ::core::ffi::c_int,
            b"errno == EINVAL\0" as *const u8 as *const ::core::ffi::c_char,
        );
        0 as ::core::ffi::c_int != 0
    }) as ::core::ffi::c_int;
    (close(pip[0 as ::core::ffi::c_int as usize]) == 0 as ::core::ffi::c_int || {
        __assert_fail(
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
            50 as ::core::ffi::c_int,
            b"close(pip[0]) == 0\0" as *const u8 as *const ::core::ffi::c_char,
        );
        0 as ::core::ffi::c_int != 0
    }) as ::core::ffi::c_int;
    (close(pip[1 as ::core::ffi::c_int as usize]) == 0 as ::core::ffi::c_int || {
        __assert_fail(
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            b"sys_uio/basic.c\0" as *const u8 as *const ::core::ffi::c_char,
            51 as ::core::ffi::c_int,
            b"close(pip[1]) == 0\0" as *const u8 as *const ::core::ffi::c_char,
        );
        0 as ::core::ffi::c_int != 0
    }) as ::core::ffi::c_int;
    return 0 as ::core::ffi::c_int;
}

pub fn run() -> ::core::ffi::c_int {
    unsafe { main_0() }
}
