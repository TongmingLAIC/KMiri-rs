// Auto-generated from Redox/relibc/tests/fcntl/fcntl.c by tool/kmiri-c2mir/transpile.py.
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

pub type FILE = relibc::header::stdio::FILE;
#[inline(always)]
unsafe fn creat(path: *const ::core::ffi::c_char, mode: mode_t) -> ::core::ffi::c_int {
    unsafe { relibc::header::fcntl::creat(path, mode) }
}
use relibc::header::fcntl::open as open;
use relibc::header::fcntl::fcntl as fcntl;
use relibc::header::stdio::stderr as stderr;
use relibc::header::stdio::printf as printf;
use relibc::header::stdio::fprintf as fprintf;
#[inline(always)]
unsafe fn close(fildes: ::core::ffi::c_int) -> ::core::ffi::c_int {
    unsafe { relibc::header::unistd::close(fildes) }
}
#[inline(always)]
unsafe fn _exit(status: ::core::ffi::c_int) -> ! {
    unsafe { relibc::header::unistd::_exit(status) }
}
#[inline(always)]
unsafe fn __errno_location() -> *mut ::core::ffi::c_int {
    unsafe { relibc::header::errno::__errno_location() }
}
#[inline(always)]
unsafe fn strerror(errnum: ::core::ffi::c_int) -> *mut ::core::ffi::c_char {
    unsafe { relibc::header::string::strerror(errnum) }
}
pub type uint64_t = u64;
pub type mode_t = ::core::ffi::c_int;
pub const F_DUPFD: ::core::ffi::c_int = 0 as ::core::ffi::c_int;
pub const EXIT_FAILURE: ::core::ffi::c_int = 1 as ::core::ffi::c_int;
pub unsafe extern "C" fn random_bool() -> ::core::ffi::c_int {
    #[thread_local]
    static mut xsubi: uint64_t = 0 as uint64_t;
    xsubi = (0x5deece66d as uint64_t)
        .wrapping_mul(xsubi)
        .wrapping_add(0xb as uint64_t)
        & 0xffffffffffff as uint64_t;
    return ((xsubi >> 17 as ::core::ffi::c_int).wrapping_rem(2 as uint64_t) == 0 as uint64_t)
        as ::core::ffi::c_int;
}
pub unsafe extern "C" fn printf_errno(
    mut errnoval: ::core::ffi::c_int,
    mut errnoname: *mut ::core::ffi::c_char,
) {
    printf(
        b"%d (%s)\0" as *const u8 as *const ::core::ffi::c_char,
        *__errno_location(),
        strerror(*__errno_location()),
    );
    if *__errno_location() != errnoval {
        printf(
            b"\n^^^^^ FAILURE ^^^^^ (SHOULD BE %d - %s (%s))\n\0" as *const u8
                as *const ::core::ffi::c_char,
            errnoval,
            errnoname,
            strerror(errnoval),
        );
    } else {
        printf(
            b" - %s\n\0" as *const u8 as *const ::core::ffi::c_char,
            errnoname,
        );
    };
}
unsafe fn main_0() -> ::core::ffi::c_int {
    let mut fd: ::core::ffi::c_int = creat(
        b"fcntl.out\0" as *const u8 as *const ::core::ffi::c_char,
        0o777 as mode_t,
    );
    if fd == -(1 as ::core::ffi::c_int) {
        fprintf(
            stderr,
            b"%s:%s:%d: '%s' failed: %s (%d)\n\0" as *const u8 as *const ::core::ffi::c_char,
            b"fcntl/fcntl.c\0" as *const u8 as *const ::core::ffi::c_char,
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            23 as ::core::ffi::c_int,
            b"creat\0" as *const u8 as *const ::core::ffi::c_char,
            strerror(*__errno_location()),
            *__errno_location(),
        );
        _exit(EXIT_FAILURE);
    }
    if fd < 0 as ::core::ffi::c_int {
        fprintf(
            stderr,
            b"%s:%s:%d: '%s' returned a non-standard value\n\0" as *const u8
                as *const ::core::ffi::c_char,
            b"fcntl/fcntl.c\0" as *const u8 as *const ::core::ffi::c_char,
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            24 as ::core::ffi::c_int,
            b"creat\0" as *const u8 as *const ::core::ffi::c_char,
        );
        _exit(EXIT_FAILURE);
    }
    let mut newfd: ::core::ffi::c_int = open(
        b"fcntl.out\0" as *const u8 as *const ::core::ffi::c_char,
        0 as ::core::ffi::c_int,
    );
    if newfd == -(1 as ::core::ffi::c_int) {
        fprintf(
            stderr,
            b"%s:%s:%d: '%s' failed: %s (%d)\n\0" as *const u8 as *const ::core::ffi::c_char,
            b"fcntl/fcntl.c\0" as *const u8 as *const ::core::ffi::c_char,
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            28 as ::core::ffi::c_int,
            b"open\0" as *const u8 as *const ::core::ffi::c_char,
            strerror(*__errno_location()),
            *__errno_location(),
        );
        _exit(EXIT_FAILURE);
    }
    if newfd < 0 as ::core::ffi::c_int {
        fprintf(
            stderr,
            b"%s:%s:%d: '%s' returned a non-standard value\n\0" as *const u8
                as *const ::core::ffi::c_char,
            b"fcntl/fcntl.c\0" as *const u8 as *const ::core::ffi::c_char,
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            29 as ::core::ffi::c_int,
            b"open\0" as *const u8 as *const ::core::ffi::c_char,
        );
        _exit(EXIT_FAILURE);
    }
    let mut newfd2: ::core::ffi::c_int = fcntl(newfd, F_DUPFD, 0 as ::core::ffi::c_int);
    printf(
        b"duped fd is %d greater than the original fd\n\0" as *const u8
            as *const ::core::ffi::c_char,
        newfd2 - newfd,
    );
    let mut c1: ::core::ffi::c_int = close(newfd);
    if c1 == -(1 as ::core::ffi::c_int) {
        fprintf(
            stderr,
            b"%s:%s:%d: '%s' failed: %s (%d)\n\0" as *const u8 as *const ::core::ffi::c_char,
            b"fcntl/fcntl.c\0" as *const u8 as *const ::core::ffi::c_char,
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            37 as ::core::ffi::c_int,
            b"close\0" as *const u8 as *const ::core::ffi::c_char,
            strerror(*__errno_location()),
            *__errno_location(),
        );
        _exit(EXIT_FAILURE);
    }
    if c1 != 0 as ::core::ffi::c_int {
        fprintf(
            stderr,
            b"%s:%s:%d: '%s' returned a non-standard value\n\0" as *const u8
                as *const ::core::ffi::c_char,
            b"fcntl/fcntl.c\0" as *const u8 as *const ::core::ffi::c_char,
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            38 as ::core::ffi::c_int,
            b"close\0" as *const u8 as *const ::core::ffi::c_char,
        );
        _exit(EXIT_FAILURE);
    }
    let mut c2: ::core::ffi::c_int = close(newfd2);
    if c2 == -(1 as ::core::ffi::c_int) {
        fprintf(
            stderr,
            b"%s:%s:%d: '%s' failed: %s (%d)\n\0" as *const u8 as *const ::core::ffi::c_char,
            b"fcntl/fcntl.c\0" as *const u8 as *const ::core::ffi::c_char,
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            41 as ::core::ffi::c_int,
            b"close\0" as *const u8 as *const ::core::ffi::c_char,
            strerror(*__errno_location()),
            *__errno_location(),
        );
        _exit(EXIT_FAILURE);
    }
    if c2 != 0 as ::core::ffi::c_int {
        fprintf(
            stderr,
            b"%s:%s:%d: '%s' returned a non-standard value\n\0" as *const u8
                as *const ::core::ffi::c_char,
            b"fcntl/fcntl.c\0" as *const u8 as *const ::core::ffi::c_char,
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            42 as ::core::ffi::c_int,
            b"close\0" as *const u8 as *const ::core::ffi::c_char,
        );
        _exit(EXIT_FAILURE);
    }
    return 0;
}

pub fn run() -> ::core::ffi::c_int {
    unsafe { main_0() }
}
