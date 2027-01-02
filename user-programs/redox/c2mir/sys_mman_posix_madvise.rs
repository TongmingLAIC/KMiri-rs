// Auto-generated from Redox/relibc/tests/sys_mman/posix_madvise.c by tool/kmiri-c2mir/transpile.py.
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
unsafe fn mmap(addr: *mut ::core::ffi::c_void, len: size_t, prot: ::core::ffi::c_int, flags: ::core::ffi::c_int, fildes: ::core::ffi::c_int, off: off_t) -> *mut ::core::ffi::c_void {
    unsafe { relibc::header::sys_mman::mmap(addr, len as usize, prot, flags, fildes, off) }
}
#[inline(always)]
unsafe fn munmap(addr: *mut ::core::ffi::c_void, len: size_t) -> ::core::ffi::c_int {
    unsafe { relibc::header::sys_mman::munmap(addr, len as usize) }
}
#[inline(always)]
unsafe fn posix_madvise(addr: *mut ::core::ffi::c_void, len: size_t, advice: ::core::ffi::c_int) -> ::core::ffi::c_int {
    unsafe { relibc::header::sys_mman::posix_madvise(addr, len as usize, advice) }
}
#[inline(always)]
unsafe fn getpagesize() -> ::core::ffi::c_int {
    unsafe { relibc::header::unistd::getpagesize() }
}
pub type size_t = usize;
pub type off_t = ::core::ffi::c_longlong;
pub const NULL: *mut ::core::ffi::c_void = ::core::ptr::null_mut::<::core::ffi::c_void>();
pub const MAP_PRIVATE: ::core::ffi::c_int = 0x2 as ::core::ffi::c_int;
pub const MAP_ANON: ::core::ffi::c_int = 0x20 as ::core::ffi::c_int;
pub const MAP_ANONYMOUS: ::core::ffi::c_int = 0x20 as ::core::ffi::c_int;
pub const POSIX_MADV_NORMAL: ::core::ffi::c_int = 0 as ::core::ffi::c_int;
pub const POSIX_MADV_RANDOM: ::core::ffi::c_int = 1 as ::core::ffi::c_int;
pub const POSIX_MADV_SEQUENTIAL: ::core::ffi::c_int = 2 as ::core::ffi::c_int;
pub const POSIX_MADV_WILLNEED: ::core::ffi::c_int = 3 as ::core::ffi::c_int;
pub const POSIX_MADV_DONTNEED: ::core::ffi::c_int = 4 as ::core::ffi::c_int;
pub const PROT_WRITE: ::core::ffi::c_int = 0x2 as ::core::ffi::c_int;
pub const PROT_READ: ::core::ffi::c_int = 0x4 as ::core::ffi::c_int;
unsafe fn main_0() -> ::core::ffi::c_int {
    let mut page_size: ::core::ffi::c_int = getpagesize();
    let mut p: *mut ::core::ffi::c_char = mmap(
        NULL,
        page_size as size_t,
        PROT_READ | PROT_WRITE,
        MAP_PRIVATE | MAP_ANONYMOUS,
        -(1 as ::core::ffi::c_int),
        0 as off_t,
    ) as *mut ::core::ffi::c_char;
    (p != -(1 as ::core::ffi::c_int) as *mut ::core::ffi::c_void as *mut ::core::ffi::c_char || {
        __assert_fail(
            b"main\0" as *const u8 as *const ::core::ffi::c_char,
            b"sys_mman/posix_madvise.c\0" as *const u8 as *const ::core::ffi::c_char,
            10 as ::core::ffi::c_int,
            b"p != MAP_FAILED\0" as *const u8 as *const ::core::ffi::c_char,
        );
        0 as ::core::ffi::c_int != 0
    }) as ::core::ffi::c_int;
    let mut valid_advices: [::core::ffi::c_int; 5] = [
        POSIX_MADV_NORMAL,
        POSIX_MADV_RANDOM,
        POSIX_MADV_SEQUENTIAL,
        POSIX_MADV_WILLNEED,
        POSIX_MADV_DONTNEED,
    ];
    let mut idx: size_t = 0 as size_t;
    while idx
        < (::core::mem::size_of::<[::core::ffi::c_int; 5]>() as usize)
            .wrapping_div(::core::mem::size_of::<::core::ffi::c_int>() as usize)
    {
        let mut advice: ::core::ffi::c_int = valid_advices[idx as usize];
        (posix_madvise(p as *mut ::core::ffi::c_void, page_size as size_t, advice)
            == 0 as ::core::ffi::c_int
            || {
                __assert_fail(
                    b"main\0" as *const u8 as *const ::core::ffi::c_char,
                    b"sys_mman/posix_madvise.c\0" as *const u8 as *const ::core::ffi::c_char,
                    15 as ::core::ffi::c_int,
                    b"posix_madvise(p, page_size, advice) == 0\0" as *const u8
                        as *const ::core::ffi::c_char,
                );
                0 as ::core::ffi::c_int != 0
            }) as ::core::ffi::c_int;
        idx = idx.wrapping_add(1);
    }
    let mut invalid_advices: [::core::ffi::c_int; 5] = [
        -(1 as ::core::ffi::c_int),
        5 as ::core::ffi::c_int,
        6 as ::core::ffi::c_int,
        42 as ::core::ffi::c_int,
        123456 as ::core::ffi::c_int,
    ];
    let mut idx_0: size_t = 0 as size_t;
    while idx_0
        < (::core::mem::size_of::<[::core::ffi::c_int; 5]>() as usize)
            .wrapping_div(::core::mem::size_of::<::core::ffi::c_int>() as usize)
    {
        let mut advice_0: ::core::ffi::c_int = invalid_advices[idx_0 as usize];
        (posix_madvise(p as *mut ::core::ffi::c_void, page_size as size_t, advice_0)
            == 22 as ::core::ffi::c_int
            || {
                __assert_fail(
                    b"main\0" as *const u8 as *const ::core::ffi::c_char,
                    b"sys_mman/posix_madvise.c\0" as *const u8 as *const ::core::ffi::c_char,
                    21 as ::core::ffi::c_int,
                    b"posix_madvise(p, page_size, advice) == EINVAL\0" as *const u8
                        as *const ::core::ffi::c_char,
                );
                0 as ::core::ffi::c_int != 0
            }) as ::core::ffi::c_int;
        idx_0 = idx_0.wrapping_add(1);
    }
    munmap(p as *mut ::core::ffi::c_void, page_size as size_t);
    return 0 as ::core::ffi::c_int;
}

pub fn run() -> ::core::ffi::c_int {
    unsafe { main_0() }
}
