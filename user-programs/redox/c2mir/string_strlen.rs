// Auto-generated from Redox/relibc/tests/string/strlen.c by tool/kmiri-c2mir/transpile.py.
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
unsafe fn strlen(s: *const ::core::ffi::c_char) -> size_t {
    unsafe { (relibc::header::string::strlen(s)) as size_t }
}
#[inline(always)]
unsafe fn strnlen(s: *const ::core::ffi::c_char, maxlen: size_t) -> size_t {
    unsafe { (relibc::header::string::strnlen(s, maxlen as usize)) as size_t }
}
#[inline(always)]
unsafe fn strnlen_s(s: *const ::core::ffi::c_char, maxsize: size_t) -> size_t {
    unsafe { (relibc::header::string::strnlen_s(s, maxsize as usize)) as size_t }
}
#[inline(always)]
unsafe fn strerror(errnum: ::core::ffi::c_int) -> *mut ::core::ffi::c_char {
    unsafe { relibc::header::string::strerror(errnum) }
}
use relibc::header::stdio::stderr as stderr;
use relibc::header::stdio::printf as printf;
use relibc::header::stdio::fprintf as fprintf;
#[inline(always)]
unsafe fn puts(s: *const ::core::ffi::c_char) -> ::core::ffi::c_int {
    unsafe { relibc::header::stdio::puts(s) }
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
pub const NULL: *mut ::core::ffi::c_void = ::core::ptr::null_mut::<::core::ffi::c_void>();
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
    let mut dest1: [::core::ffi::c_char; 13] =
        ::core::mem::transmute::<[u8; 13], [::core::ffi::c_char; 13]>(*b"hello world!\0");
    let mut dest1_len: ::core::ffi::c_int =
        strlen(&raw mut dest1 as *mut ::core::ffi::c_char) as ::core::ffi::c_int;
    printf(
        b"%d\n\0" as *const u8 as *const ::core::ffi::c_char,
        dest1_len,
    );
    if dest1_len != 12 as ::core::ffi::c_int {
        puts(b"strlen(\"hello world!\") failed\0" as *const u8 as *const ::core::ffi::c_char);
        if 1 as ::core::ffi::c_int != EXIT_SUCCESS {
            fprintf(
                stderr,
                b"%s:%s:%d: Test failed with exit(%s)\n\0" as *const u8
                    as *const ::core::ffi::c_char,
                b"string/strlen.c\0" as *const u8 as *const ::core::ffi::c_char,
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                24 as ::core::ffi::c_int,
                b"EXIT_FAILURE\0" as *const u8 as *const ::core::ffi::c_char,
            );
        }
        _exit(1 as ::core::ffi::c_int);
    }
    let mut empty: [::core::ffi::c_char; 1] = [0 as ::core::ffi::c_int as ::core::ffi::c_char];
    let mut empty_len: ::core::ffi::c_int =
        strlen(&raw mut empty as *mut ::core::ffi::c_char) as ::core::ffi::c_int;
    printf(
        b"%d\n\0" as *const u8 as *const ::core::ffi::c_char,
        empty_len,
    );
    if empty_len != 0 as ::core::ffi::c_int {
        puts(b"strlen(\"\") failed\0" as *const u8 as *const ::core::ffi::c_char);
        if 1 as ::core::ffi::c_int != EXIT_SUCCESS {
            fprintf(
                stderr,
                b"%s:%s:%d: Test failed with exit(%s)\n\0" as *const u8
                    as *const ::core::ffi::c_char,
                b"string/strlen.c\0" as *const u8 as *const ::core::ffi::c_char,
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                32 as ::core::ffi::c_int,
                b"EXIT_FAILURE\0" as *const u8 as *const ::core::ffi::c_char,
            );
        }
        _exit(1 as ::core::ffi::c_int);
    }
    dest1_len = strnlen(
        &raw mut dest1 as *mut ::core::ffi::c_char,
        ::core::mem::size_of::<[::core::ffi::c_char; 13]>() as size_t,
    ) as ::core::ffi::c_int;
    printf(
        b"%d\n\0" as *const u8 as *const ::core::ffi::c_char,
        dest1_len,
    );
    if dest1_len != 12 as ::core::ffi::c_int {
        puts(b"strnlen(\"hello world!\", 13) failed\0" as *const u8 as *const ::core::ffi::c_char);
        if 1 as ::core::ffi::c_int != EXIT_SUCCESS {
            fprintf(
                stderr,
                b"%s:%s:%d: Test failed with exit(%s)\n\0" as *const u8
                    as *const ::core::ffi::c_char,
                b"string/strlen.c\0" as *const u8 as *const ::core::ffi::c_char,
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                39 as ::core::ffi::c_int,
                b"EXIT_FAILURE\0" as *const u8 as *const ::core::ffi::c_char,
            );
        }
        _exit(1 as ::core::ffi::c_int);
    }
    dest1_len = strnlen(
        &raw mut dest1 as *mut ::core::ffi::c_char,
        (::core::mem::size_of::<[::core::ffi::c_char; 13]>() as size_t).wrapping_sub(1 as size_t),
    ) as ::core::ffi::c_int;
    printf(
        b"%d\n\0" as *const u8 as *const ::core::ffi::c_char,
        dest1_len,
    );
    if dest1_len != 12 as ::core::ffi::c_int {
        puts(b"strnlen(\"hello world!\", 12) failed\0" as *const u8 as *const ::core::ffi::c_char);
        if 1 as ::core::ffi::c_int != EXIT_SUCCESS {
            fprintf(
                stderr,
                b"%s:%s:%d: Test failed with exit(%s)\n\0" as *const u8
                    as *const ::core::ffi::c_char,
                b"string/strlen.c\0" as *const u8 as *const ::core::ffi::c_char,
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                46 as ::core::ffi::c_int,
                b"EXIT_FAILURE\0" as *const u8 as *const ::core::ffi::c_char,
            );
        }
        _exit(1 as ::core::ffi::c_int);
    }
    dest1_len =
        strnlen(&raw mut dest1 as *mut ::core::ffi::c_char, 0 as size_t) as ::core::ffi::c_int;
    printf(
        b"%d\n\0" as *const u8 as *const ::core::ffi::c_char,
        dest1_len,
    );
    if dest1_len != 0 as ::core::ffi::c_int {
        puts(b"strnlen(\"hello world!\", 0) failed\0" as *const u8 as *const ::core::ffi::c_char);
        if 1 as ::core::ffi::c_int != EXIT_SUCCESS {
            fprintf(
                stderr,
                b"%s:%s:%d: Test failed with exit(%s)\n\0" as *const u8
                    as *const ::core::ffi::c_char,
                b"string/strlen.c\0" as *const u8 as *const ::core::ffi::c_char,
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                53 as ::core::ffi::c_int,
                b"EXIT_FAILURE\0" as *const u8 as *const ::core::ffi::c_char,
            );
        }
        _exit(1 as ::core::ffi::c_int);
    }
    dest1_len =
        strnlen(&raw mut dest1 as *mut ::core::ffi::c_char, 300 as size_t) as ::core::ffi::c_int;
    printf(
        b"%d\n\0" as *const u8 as *const ::core::ffi::c_char,
        dest1_len,
    );
    if dest1_len != 12 as ::core::ffi::c_int {
        puts(b"strnlen(\"hello world!\", 300) failed\0" as *const u8 as *const ::core::ffi::c_char);
        if 1 as ::core::ffi::c_int != EXIT_SUCCESS {
            fprintf(
                stderr,
                b"%s:%s:%d: Test failed with exit(%s)\n\0" as *const u8
                    as *const ::core::ffi::c_char,
                b"string/strlen.c\0" as *const u8 as *const ::core::ffi::c_char,
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                60 as ::core::ffi::c_int,
                b"EXIT_FAILURE\0" as *const u8 as *const ::core::ffi::c_char,
            );
        }
        _exit(1 as ::core::ffi::c_int);
    }
    dest1_len =
        strnlen_s(&raw mut dest1 as *mut ::core::ffi::c_char, 6 as size_t) as ::core::ffi::c_int;
    printf(
        b"%d\n\0" as *const u8 as *const ::core::ffi::c_char,
        dest1_len,
    );
    if dest1_len != 6 as ::core::ffi::c_int {
        puts(b"strnlen_s(\"hello world!\", 6) failed\0" as *const u8 as *const ::core::ffi::c_char);
        if 1 as ::core::ffi::c_int != EXIT_SUCCESS {
            fprintf(
                stderr,
                b"%s:%s:%d: Test failed with exit(%s)\n\0" as *const u8
                    as *const ::core::ffi::c_char,
                b"string/strlen.c\0" as *const u8 as *const ::core::ffi::c_char,
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                69 as ::core::ffi::c_int,
                b"EXIT_FAILURE\0" as *const u8 as *const ::core::ffi::c_char,
            );
        }
        _exit(1 as ::core::ffi::c_int);
    }
    dest1_len =
        strnlen_s(&raw mut dest1 as *mut ::core::ffi::c_char, 20 as size_t) as ::core::ffi::c_int;
    printf(
        b"%d\n\0" as *const u8 as *const ::core::ffi::c_char,
        dest1_len,
    );
    if dest1_len != 12 as ::core::ffi::c_int {
        puts(
            b"strnlen_s(\"hello world!\", 20) failed\0" as *const u8 as *const ::core::ffi::c_char,
        );
        if 1 as ::core::ffi::c_int != EXIT_SUCCESS {
            fprintf(
                stderr,
                b"%s:%s:%d: Test failed with exit(%s)\n\0" as *const u8
                    as *const ::core::ffi::c_char,
                b"string/strlen.c\0" as *const u8 as *const ::core::ffi::c_char,
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                76 as ::core::ffi::c_int,
                b"EXIT_FAILURE\0" as *const u8 as *const ::core::ffi::c_char,
            );
        }
        _exit(1 as ::core::ffi::c_int);
    }
    let mut null_len: ::core::ffi::c_int =
        strnlen_s(::core::ptr::null::<::core::ffi::c_char>(), 100 as size_t) as ::core::ffi::c_int;
    printf(
        b"%d\n\0" as *const u8 as *const ::core::ffi::c_char,
        null_len,
    );
    if null_len != 0 as ::core::ffi::c_int {
        puts(b"strnlen_s(NULL, 100) failed\0" as *const u8 as *const ::core::ffi::c_char);
        if 1 as ::core::ffi::c_int != EXIT_SUCCESS {
            fprintf(
                stderr,
                b"%s:%s:%d: Test failed with exit(%s)\n\0" as *const u8
                    as *const ::core::ffi::c_char,
                b"string/strlen.c\0" as *const u8 as *const ::core::ffi::c_char,
                b"main\0" as *const u8 as *const ::core::ffi::c_char,
                83 as ::core::ffi::c_int,
                b"EXIT_FAILURE\0" as *const u8 as *const ::core::ffi::c_char,
            );
        }
        _exit(1 as ::core::ffi::c_int);
    }
    return 0 as ::core::ffi::c_int;
}

pub fn run() -> ::core::ffi::c_int {
    unsafe { main_0() }
}
