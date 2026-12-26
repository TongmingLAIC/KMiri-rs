//! The library natively: the system call instruction, and memory. Each system
//! call is noted, with the thread that made it, in memory that all processes of
//! the program share, so that a process that is killed leaves its calls. The
//! first process writes them to the console when it ends.
use core::arch::{asm, global_asm, naked_asm};
use core::ffi::c_void;
use core::fmt::Write;
use core::mem::{size_of, transmute_copy, MaybeUninit};
use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::*};

use crate::{Signal, UPtr};

/// A call: the thread, the number, the arguments, the result, and 1 when it
/// has returned.
type Call = [AtomicUsize; 10];
const CALLS: usize = 0x4000;
/// Where the calls are: a count, then the calls.
static LOG: AtomicUsize = AtomicUsize::new(0);
static FIRST: AtomicUsize = AtomicUsize::new(0);

fn raw(nr: usize, args: [usize; 6]) -> isize {
    let ret;
    unsafe {
        asm!("syscall", inlateout("rax") nr => ret, in("rdi") args[0], in("rsi") args[1],
             in("rdx") args[2], in("r10") args[3], in("r8") args[4], in("r9") args[5],
             lateout("rcx") _, lateout("r11") _);
    }
    ret
}

fn count() -> &'static AtomicUsize {
    unsafe { &*(LOG.load(Relaxed) as *const AtomicUsize) }
}

fn call(i: usize) -> &'static Call {
    unsafe { &*((LOG.load(Relaxed) + 64) as *const Call).add(i) }
}

fn note(nr: usize, args: [usize; 6]) -> Option<&'static Call> {
    // For a run under `strace`, which has them all (`build.sh --strace`).
    if cfg!(kmiri_user_strace) {
        return None;
    }
    let i = count().fetch_add(1, Relaxed);
    if i >= CALLS {
        return None;
    }
    let call = call(i);
    call[0].store(raw(186, [0; 6]) as usize, Relaxed);
    call[1].store(nr, Relaxed);
    for (word, arg) in call[2..8].iter().zip(args) {
        word.store(arg, Relaxed);
    }
    Some(call)
}

fn result(call: Option<&Call>, ret: isize) {
    if let Some(call) = call {
        call[8].store(ret as usize, Relaxed);
        call[9].store(1, Relaxed);
    }
}

pub fn syscall(nr: usize, args: [usize; 6]) -> isize {
    let call = note(nr, args);
    let ret = raw(nr, args);
    result(call, ret);
    ret
}

pub fn with_child<F: FnOnce() + Copy + 'static>(
    nr: usize,
    args: [usize; 6],
    stack: Option<(usize, usize)>,
    child: F,
) -> isize {
    let call = note(nr, args);
    let ret: isize;
    let Some((low, top)) = stack else {
        ret = raw(nr, args);
        if ret == 0 {
            child();
            panic!("the child still runs")
        }
        result(call, ret);
        return ret;
    };
    extern "C" fn start<F: FnOnce() + Copy + 'static>(data: *const F) -> ! {
        let child = unsafe { data.read() };
        child();
        panic!("the thread still runs")
    }
    // The values of the child at the low end of its stack; at the top the
    // function that it starts with.
    let low = low.next_multiple_of(64);
    let top = (top - 16) & !15;
    assert!(low + size_of::<F>() + 0x1000 <= top);
    unsafe {
        (low as *mut F).write(child);
        (top as *mut usize).write(start::<F> as *const () as usize);
        (top as *mut usize).add(1).write(low);
    }
    // `clone` has the stack pointer among its arguments, `clone3` where the
    // stack starts and its size: the child gets here with the stack at its end.
    unsafe {
        asm!("push rbx", "push r12", "mov r12, {top}", "syscall", "test rax, rax", "jnz 2f",
             "xor ebp, ebp", "mov rsp, r12", "mov rax, [rsp]", "mov rdi, [rsp + 8]",
             "call rax", "ud2", "2:", "pop r12", "pop rbx",
             top = in(reg) top,
             inlateout("rax") nr => ret, in("rdi") args[0], in("rsi") args[1],
             in("rdx") args[2], in("r10") args[3], in("r8") args[4], in("r9") args[5],
             lateout("rcx") _, lateout("r11") _);
    }
    result(call, ret);
    ret
}

pub fn handler<F: Fn(Signal) + Copy + 'static>(_: F) -> usize {
    extern "C" fn entry<F: Fn(Signal) + Copy + 'static>(number: i32, info: usize, context: usize) {
        // SAFETY: `F` has no size, and there was a value of it.
        let f: F = unsafe { MaybeUninit::<F>::uninit().assume_init() };
        f(Signal {
            number,
            info: UPtr::new(info),
            context: UPtr::new(context),
        });
        note(15, [0; 6]);
    }
    entry::<F> as *const () as usize
}

#[unsafe(naked)]
extern "C" fn sigreturn() {
    naked_asm!("mov eax, 15", "syscall", "ud2")
}

pub fn restorer() -> usize {
    sigreturn as *const () as usize
}

pub fn load<T: Copy>(addr: usize, atomic: bool) -> T {
    match (atomic, size_of::<T>()) {
        (false, _) => unsafe { (addr as *const T).read_volatile() },
        (_, 4) => unsafe { transmute_copy(&AtomicU32::from_ptr(addr as _).load(Acquire)) },
        (_, 8) => unsafe { transmute_copy(&AtomicU64::from_ptr(addr as _).load(Acquire)) },
        _ => panic!("no atomic access of this size"),
    }
}

pub fn store<T: Copy>(addr: usize, value: T, atomic: bool) {
    match (atomic, size_of::<T>()) {
        (false, _) => unsafe { (addr as *mut T).write_volatile(value) },
        (_, 4) => unsafe { AtomicU32::from_ptr(addr as _).store(transmute_copy(&value), Release) },
        (_, 8) => unsafe { AtomicU64::from_ptr(addr as _).store(transmute_copy(&value), Release) },
        _ => panic!("no atomic access of this size"),
    }
}

pub fn cas<T: Copy>(addr: usize, old: T, new: T) -> T {
    match size_of::<T>() {
        4 => unsafe {
            let (old, new) = (transmute_copy(&old), transmute_copy(&new));
            let found = AtomicU32::from_ptr(addr as _).compare_exchange(old, new, AcqRel, Acquire);
            transmute_copy(&found.unwrap_or_else(|found| found))
        },
        8 => unsafe {
            let (old, new) = (transmute_copy(&old), transmute_copy(&new));
            let found = AtomicU64::from_ptr(addr as _).compare_exchange(old, new, AcqRel, Acquire);
            transmute_copy(&found.unwrap_or_else(|found| found))
        },
        _ => panic!("no atomic access of this size"),
    }
}

pub fn put(addr: usize, bytes: &[u8]) {
    for (i, &byte) in bytes.iter().enumerate() {
        store(addr + i, byte, false);
    }
}

pub fn get(addr: usize, bytes: &mut [u8]) {
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = load(addr + i, false);
    }
}

struct Line([u8; 400], usize);

impl Write for Line {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let n = s.len().min(self.0.len() - self.1);
        self.0[self.1..][..n].copy_from_slice(&s.as_bytes()[..n]);
        self.1 += n;
        Ok(())
    }
}

/// Where the lines of the library go: the console, whatever the program did to
/// its standard output.
static CONSOLE: AtomicUsize = AtomicUsize::new(1);

fn console(line: core::fmt::Arguments) {
    let mut out = Line([0; 400], 0);
    let _ = out.write_fmt(line);
    raw(
        1,
        [
            CONSOLE.load(Relaxed),
            out.0.as_ptr() as usize,
            out.1,
            0,
            0,
            0,
        ],
    );
}

/// The first process writes the calls of all.
pub fn process_ends() {
    if cfg!(kmiri_user_strace) {
        return;
    }
    if raw(39, [0; 6]) as usize != FIRST.load(Relaxed) {
        return;
    }
    let n = count().load(Relaxed);
    for i in 0..n.min(CALLS) {
        let w = |j: usize| call(i)[j].load(Relaxed);
        console(format_args!(
            "[native user] {}: {}({:#x}, {:#x}, {:#x}, {:#x}, {:#x}, {:#x}) = {}\n",
            w(0),
            w(1),
            w(2),
            w(3),
            w(4),
            w(5),
            w(6),
            w(7),
            if w(9) == 1 { w(8) as isize } else { isize::MIN },
        ));
    }
    console(format_args!("[native user] {n} calls\n"));
}

global_asm!(
    ".globl _start", "_start:", "xor ebp, ebp", "and rsp, -16", "call {entry}", "ud2",
    entry = sym entry
);

extern "Rust" {
    fn kmiri_user_program();
}

extern "C" fn entry() -> ! {
    if cfg!(kmiri_user_strace) {
        unsafe { kmiri_user_program() };
    }
    // Zeroed memory that a fork shares, and a descriptor out of the way.
    let len = 64 + CALLS * size_of::<Call>();
    let log = raw(9, [0, len, 3, 0x21, usize::MAX, 0]);
    LOG.store(log as usize, Relaxed);
    FIRST.store(raw(39, [0; 6]) as usize, Relaxed);
    let console = raw(72, [1, 0, 200, 0, 0, 0]);
    if console > 0 {
        CONSOLE.store(console as usize, Relaxed);
    }
    unsafe { kmiri_user_program() };
    panic!("the program returned, without a system call that ends it")
}

pub fn start<F: Fn() + Copy + 'static>(main: F) {
    main()
}

/// The file has the program itself.
pub fn executable<F: Fn() + Copy + 'static>(_: F, _: usize) {}

// What the compiler calls for copies.
#[no_mangle]
unsafe extern "C" fn memcpy(dst: *mut c_void, src: *const c_void, n: usize) -> *mut c_void {
    asm!("rep movsb", inout("rcx") n => _, inout("rdi") dst => _, inout("rsi") src => _);
    dst
}

#[no_mangle]
unsafe extern "C" fn memmove(dst: *mut c_void, src: *const c_void, n: usize) -> *mut c_void {
    if (dst as usize).wrapping_sub(src as usize) >= n {
        return memcpy(dst, src, n);
    }
    // They overlap, and the source is first: from the end.
    asm!("std", "rep movsb", "cld", inout("rcx") n => _,
         inout("rdi") dst.byte_add(n - 1) => _, inout("rsi") src.byte_add(n - 1) => _);
    dst
}

#[no_mangle]
unsafe extern "C" fn memset(dst: *mut c_void, byte: i32, n: usize) -> *mut c_void {
    asm!("rep stosb", inout("rcx") n => _, inout("rdi") dst => _, in("al") byte as u8);
    dst
}

#[no_mangle]
unsafe extern "C" fn bcmp(a: *const c_void, b: *const c_void, n: usize) -> i32 {
    memcmp(a, b, n)
}

#[no_mangle]
unsafe extern "C" fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> i32 {
    let (a, b) = (a.cast::<u8>(), b.cast::<u8>());
    let mut i = 0;
    while i < n {
        let (x, y) = (a.add(i).read_volatile(), b.add(i).read_volatile());
        if x != y {
            return x as i32 - y as i32;
        }
        i += 1;
    }
    0
}

#[no_mangle]
extern "C" fn rust_eh_personality() {}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    console(format_args!(
        "[native user] PANIC in {}: {info}\n",
        raw(186, [0; 6])
    ));
    process_ends();
    raw(231, [101, 0, 0, 0, 0, 0]);
    loop {}
}

pub fn skip(_: &str) {}
