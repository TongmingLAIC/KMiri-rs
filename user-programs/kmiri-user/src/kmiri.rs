//! The library under KMiri (its src/shims/kmiri_user_flow.rs).
use core::mem::{size_of, MaybeUninit};

use crate::{Signal, UPtr};

extern "Rust" {
    fn miri_write_to_stderr(bytes: &[u8]);
    fn kern_miri_u_call(nr: usize, args: *const usize, ret: *mut usize);
    fn kern_miri_u_child(func: fn(*const u8), data: *const u8, size: usize);
    fn kern_miri_u_addr(func: fn(*const u8), at: usize) -> usize;
    fn kern_miri_u_load(addr: usize, dst: *mut u8, len: usize, atomic: bool);
    fn kern_miri_u_store(addr: usize, src: *const u8, len: usize, atomic: bool);
    fn kern_miri_u_cas(addr: usize, old: *mut u8, new: *const u8, len: usize);
}

fn entry<F: Fn() + Copy + 'static>(_: F, at: usize) {
    fn first<F: Fn() + Copy + 'static>(_: *const u8) {
        const { assert!(size_of::<F>() == 0) };
        // SAFETY: `F` has no size, and there was a value of it.
        let main: F = unsafe { MaybeUninit::<F>::uninit().assume_init() };
        main()
    }
    unsafe { kern_miri_u_addr(first::<F>, at) };
}

/// Makes `main` the program that the kernel starts first.
pub fn start<F: Fn() + Copy + 'static>(main: F) {
    entry(main, usize::MAX)
}

/// Makes `main` what the kernel starts when it execs the file whose entry point
/// is at `at`: the native build of the same program.
pub fn executable<F: Fn() + Copy + 'static>(main: F, at: usize) {
    entry(main, at)
}

/// `f` as a function that starts with four words in its registers.
fn with_words<F: Fn([usize; 4]) + Copy + 'static>(_: F) -> fn(*const u8) {
    |data| {
        const { assert!(size_of::<F>() == 0) };
        // SAFETY: `F` has no size, and there was a value of it.
        let f: F = unsafe { MaybeUninit::<F>::uninit().assume_init() };
        f(unsafe { data.cast::<[usize; 4]>().read() })
    }
}

/// Places `f` at the address `at` of user mode, with its arguments in the first
/// four registers. Before the kernel starts, `at` is the entry of a program;
/// named by a program, it is a function that the kernel calls in it.
pub fn place<F: Fn([usize; 4]) + Copy + 'static>(f: F, at: usize) {
    unsafe { kern_miri_u_addr(with_words(f), at) };
}

/// A system call that returns four words.
#[track_caller]
pub fn call(nr: usize, args: [usize; 6]) -> [usize; 4] {
    let mut ret = [0usize; 4];
    unsafe { kern_miri_u_call(nr, args.as_ptr(), ret.as_mut_ptr()) };
    ret
}

#[track_caller]
pub fn syscall(nr: usize, args: [usize; 6]) -> isize {
    call(nr, args)[0] as isize
}

#[track_caller]
pub fn with_child<F: FnOnce() + Copy + 'static>(
    nr: usize,
    args: [usize; 6],
    _stack: Option<(usize, usize)>,
    child: F,
) -> isize {
    fn start<F: FnOnce() + Copy + 'static>(data: *const u8) {
        let child: F = unsafe { data.cast::<F>().read_unaligned() };
        child()
    }
    unsafe { kern_miri_u_child(start::<F>, (&raw const child).cast(), size_of::<F>()) };
    syscall(nr, args)
}

pub fn handler<F: Fn(Signal) + Copy + 'static>(_: F) -> usize {
    fn start<F: Fn(Signal) + Copy + 'static>(data: *const u8) {
        // SAFETY: `F` has no size, and there was a value of it.
        let f: F = unsafe { MaybeUninit::<F>::uninit().assume_init() };
        let [number, info, context, _] = unsafe { data.cast::<[usize; 4]>().read() };
        f(Signal {
            number: number as i32,
            info: UPtr::new(info),
            context: UPtr::new(context),
        });
        syscall(15, [0; 6]);
    }
    unsafe { kern_miri_u_addr(start::<F>, 0) }
}

/// The kernel pushes this address, and the program never goes there: a handler
/// makes the system call of the restorer itself.
pub fn restorer() -> usize {
    0x59ff_f000
}

#[track_caller]
pub fn load<T: Copy>(addr: usize, atomic: bool) -> T {
    let mut value = MaybeUninit::<T>::uninit();
    unsafe {
        kern_miri_u_load(addr, value.as_mut_ptr().cast(), size_of::<T>(), atomic);
        value.assume_init()
    }
}

#[track_caller]
pub fn store<T: Copy>(addr: usize, value: T, atomic: bool) {
    unsafe { kern_miri_u_store(addr, (&raw const value).cast(), size_of::<T>(), atomic) }
}

#[track_caller]
pub fn cas<T: Copy>(addr: usize, mut old: T, new: T) -> T {
    unsafe {
        kern_miri_u_cas(
            addr,
            (&raw mut old).cast(),
            (&raw const new).cast(),
            size_of::<T>(),
        )
    };
    old
}

#[track_caller]
pub fn put(addr: usize, bytes: &[u8]) {
    unsafe { kern_miri_u_store(addr, bytes.as_ptr(), bytes.len(), false) }
}

#[track_caller]
pub fn get(addr: usize, bytes: &mut [u8]) {
    unsafe { kern_miri_u_load(addr, bytes.as_mut_ptr(), bytes.len(), false) }
}

/// KMiri has logged the system calls as they were made.
pub fn process_ends() {}

pub fn skip(why: &str) {
    // In one piece, since another CPU may write too.
    let mut line = [0; 256];
    let mut len = 0;
    for part in ["[kmiri user] skipped: ", why, "\n"] {
        line[len..len + part.len()].copy_from_slice(part.as_bytes());
        len += part.len();
    }
    unsafe { miri_write_to_stderr(&line[..len]) };
}
