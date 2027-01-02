// Auto-generated from Redox/relibc/tests/stdio/sprintf.c by tool/kmiri-c2mir/transpile.py.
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
use relibc::header::stdio::stderr as stderr;
use relibc::header::stdio::printf as printf;
use relibc::header::stdio::fprintf as fprintf;
use relibc::header::stdio::sprintf as sprintf;
use relibc::header::stdio::snprintf as snprintf;
#[inline(always)]
unsafe fn puts(s: *const ::core::ffi::c_char) -> ::core::ffi::c_int {
    unsafe { relibc::header::stdio::puts(s) }
}
#[inline(always)]
unsafe fn memset(s: *mut ::core::ffi::c_void, c: ::core::ffi::c_int, n: size_t) -> *mut ::core::ffi::c_void {
    unsafe { relibc::header::string::memset(s, c, n as usize) }
}
#[inline(always)]
unsafe fn strerror(errnum: ::core::ffi::c_int) -> *mut ::core::ffi::c_char {
    unsafe { relibc::header::string::strerror(errnum) }
}
#[inline(always)]
unsafe fn __errno_location() -> *mut ::core::ffi::c_int {
    unsafe { relibc::header::errno::__errno_location() }
}
#[inline(always)]
unsafe fn _exit(status: ::core::ffi::c_int) -> ! {
    unsafe { relibc::header::unistd::_exit(status) }
}
pub type size_t = usize;
pub type uint64_t = u64;
pub const EXIT_SUCCESS: ::core::ffi::c_int = 0 as ::core::ffi::c_int;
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
    let mut buffer: [::core::ffi::c_char; 72] = [0; 72];
    let mut ret: ::core::ffi::c_int = sprintf(
        &raw mut buffer as *mut ::core::ffi::c_char,
        b"This string fits in the buffer because it is only %d bytes in length\0" as *const u8
            as *const ::core::ffi::c_char,
        68 as ::core::ffi::c_int,
    );
    if ret != 68 as ::core::ffi::c_int {
        printf(
            b"Failed! Return value was %d\n\0" as *const u8 as *const ::core::ffi::c_char,
            ret,
        );
        if 1 as ::core::ffi::c_int != EXIT_SUCCESS {
            fprintf(
                stderr,
                b"%s:%s:%d: Test failed with exit(%s)\n\0" as *const u8
                    as *const ::core::ffi::c_char,
                b"stdio/sprintf.c\0" as *const u8 as *const ::core::ffi::c_char,
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                29 as ::core::ffi::c_int,
                b"EXIT_FAILURE\0" as *const u8 as *const ::core::ffi::c_char,
            );
        }
        _exit(1 as ::core::ffi::c_int);
    }
    memset(
        &raw mut buffer as *mut ::core::ffi::c_char as *mut ::core::ffi::c_void,
        0 as ::core::ffi::c_int,
        ::core::mem::size_of::<[::core::ffi::c_char; 72]>() as size_t,
    );
    ret = snprintf(
        &raw mut buffer as *mut ::core::ffi::c_char,
        10 as size_t,
        b"This string is way longer and does not fit in the buffer because it %d bytes in length\0"
            as *const u8 as *const ::core::ffi::c_char,
        86 as ::core::ffi::c_int,
    );
    if ret != 86 as ::core::ffi::c_int {
        printf(
            b"Failed! Return value was %d\n\0" as *const u8 as *const ::core::ffi::c_char,
            ret,
        );
        if 1 as ::core::ffi::c_int != EXIT_SUCCESS {
            fprintf(
                stderr,
                b"%s:%s:%d: Test failed with exit(%s)\n\0" as *const u8
                    as *const ::core::ffi::c_char,
                b"stdio/sprintf.c\0" as *const u8 as *const ::core::ffi::c_char,
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                42 as ::core::ffi::c_int,
                b"EXIT_FAILURE\0" as *const u8 as *const ::core::ffi::c_char,
            );
        }
        _exit(1 as ::core::ffi::c_int);
    }
    puts(&raw mut buffer as *mut ::core::ffi::c_char);
    return 0;
}

pub fn run() -> ::core::ffi::c_int {
    unsafe { main_0() }
}
