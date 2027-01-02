//! What user programs are written with: system calls, user memory, processes,
//! threads and signal handlers. A program is a safe Rust function. The same
//! source runs under KMiri, which interprets it as user code of the kernel that
//! it interprets (kmiri.rs), and natively, as a static executable (native.rs).
//!
//! Rust locals of a program are not user memory: the kernel gets addresses of
//! user memory alone, which [`User`] and [`UPtr`] are for.
#![no_std]

use core::fmt;
use core::marker::PhantomData;
use core::mem::size_of;

#[cfg(miri)]
#[path = "kmiri.rs"]
mod backend;
#[cfg(not(miri))]
#[path = "native.rs"]
mod backend;
pub mod case_protocol;
pub mod init;
#[cfg(miri)]
pub mod tock;

#[doc(hidden)]
pub use backend::{executable, start};

/// Makes `$main`, a `fn()`, the program: `/init` of the system. A program that it
/// execs is a file of the system, the native build of `$other`, which starts at
/// `$entry`.
#[macro_export]
macro_rules! program {
    ($main:path $(, $other:path => $entry:expr)*) => {
        /// The entry of the kernel's binary calls this before the kernel starts;
        /// natively the program starts with it.
        #[no_mangle]
        fn kmiri_user_program() {
            $($crate::executable($other, $entry);)*
            $crate::start($main);
        }
    };
}

/// Makes a system call; returns what the kernel returned (`-errno` for an error).
#[track_caller]
pub fn syscall(nr: usize, args: &[usize]) -> isize {
    let mut all = [0; 6];
    all[..args.len()].copy_from_slice(args);
    backend::syscall(nr, all)
}

/// A `T` in user memory, at this address. Any address is one: an access that
/// the kernel does not allow faults, as natively.
pub struct UPtr<T>(pub usize, PhantomData<T>);

impl<T> Clone for UPtr<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for UPtr<T> {}

/// What may lie in user memory: every bit pattern is a value, and no byte is
/// padding.
pub trait Plain: Copy {}
macro_rules! plain {
    ($($t:ty)*) => { $(impl Plain for $t {})* };
}
plain!(u8 i8 u16 i16 u32 i32 u64 i64 usize isize);
impl<T: Plain, const N: usize> Plain for [T; N] {}

/// What a program accesses atomically: the 4 and 8 bytes for which every
/// backend has an access, so that a program that builds runs on each of them.
pub trait Atomic: Plain {}
macro_rules! atomic {
    ($($t:ty)*) => { $(impl Atomic for $t {})* };
}
atomic!(u32 i32 u64 i64 usize isize);

impl<T: Plain> UPtr<T> {
    pub const fn new(addr: usize) -> Self {
        UPtr(addr, PhantomData)
    }

    /// The `n`-th `T` from here.
    pub fn at(self, n: usize) -> Self {
        Self::new(self.0 + n * size_of::<T>())
    }

    /// The `U` that lies `offset` bytes on (not `offset` items: that is `at`): a
    /// field of a structure.
    pub fn field<U: Plain>(self, offset: usize) -> UPtr<U> {
        UPtr::new(self.0 + offset)
    }

    #[track_caller]
    pub fn load(self) -> T {
        backend::load(self.0, false)
    }

    #[track_caller]
    pub fn store(self, value: T) {
        backend::store(self.0, value, false)
    }
}

impl<T: Atomic> UPtr<T> {
    /// Atomic accesses (acquire, release), for what threads share.
    #[track_caller]
    pub fn atomic_load(self) -> T {
        backend::load(self.0, true)
    }

    #[track_caller]
    pub fn atomic_store(self, value: T) {
        backend::store(self.0, value, true)
    }

    /// Stores `new` if `old` is there; returns what was there.
    #[track_caller]
    pub fn compare_exchange(self, old: T, new: T) -> T {
        backend::cas(self.0, old, new)
    }
}

impl UPtr<u8> {
    #[track_caller]
    pub fn put(self, bytes: &[u8]) {
        backend::put(self.0, bytes)
    }

    #[track_caller]
    pub fn get(self, bytes: &mut [u8]) {
        backend::get(self.0, bytes)
    }

    /// Whether `bytes` lie here.
    #[track_caller]
    pub fn holds(self, bytes: &[u8]) -> bool {
        bytes
            .iter()
            .enumerate()
            .all(|(i, &byte)| self.at(i).load() == byte)
    }
}

/// User memory from one `mmap`, handed out from its start. It is zeroed, and
/// the program has written to every page: like the stack and the variables of a
/// C program, it is there when a system call gets it. For memory that is not,
/// make the `mmap` yourself.
#[derive(Clone, Copy)]
pub struct User {
    next: usize,
    end: usize,
}

impl User {
    /// `mmap(NULL, len, PROT_READ|PROT_WRITE, MAP_PRIVATE|MAP_ANONYMOUS, -1, 0)`.
    #[track_caller]
    pub fn new(len: usize) -> Self {
        let next = ok(syscall(9, &[0, len, 3, 0x22, usize::MAX, 0]));
        Self::touched(next, len)
    }

    /// The same at the address `at` (`MAP_FIXED`): for the global variables of a
    /// program, which signal handlers find at constant addresses.
    #[track_caller]
    pub fn fixed(at: usize, len: usize) -> Self {
        assert_eq!(syscall(9, &[at, len, 3, 0x32, usize::MAX, 0]), at as isize);
        Self::touched(at, len)
    }

    #[track_caller]
    fn touched(at: usize, len: usize) -> Self {
        for page in (at..at + len).step_by(0x1000) {
            UPtr::new(page).store(0u8);
        }
        User {
            next: at,
            end: at + len,
        }
    }

    /// Room for `n` values of type `T`, not yet used.
    #[track_caller]
    pub fn room<T: Plain>(&mut self, n: usize) -> UPtr<T> {
        let at = self.next.next_multiple_of(16);
        self.next = at + n * size_of::<T>();
        assert!(
            self.next <= self.end,
            "the user memory of the program is used up"
        );
        UPtr::new(at)
    }

    /// `value`, in user memory.
    #[track_caller]
    pub fn value<T: Plain>(&mut self, value: T) -> UPtr<T> {
        let at = self.room(1);
        at.store(value);
        at
    }

    /// The bytes, in user memory.
    #[track_caller]
    pub fn bytes(&mut self, bytes: &[u8]) -> UPtr<u8> {
        let at = self.room(bytes.len());
        at.put(bytes);
        at
    }

    /// The address of `s` as a C string.
    #[track_caller]
    pub fn str(&mut self, s: &str) -> usize {
        let at = self.room(s.len() + 1);
        at.put(s.as_bytes());
        at.at(s.len()).store(0);
        at.0
    }
}

/// The result of a system call that must not fail.
#[track_caller]
pub fn ok(result: isize) -> usize {
    assert!(
        !(-4095..0).contains(&result),
        "a system call failed: {result}"
    );
    result as usize
}

/// `fork()`. The child runs `child`, with the values that it captures as they
/// are now, and exits (`exit_group`) with its result.
#[track_caller]
pub fn fork<F: FnOnce() -> usize + Copy + 'static>(child: F) -> isize {
    clone(57, [0; 6], None, move || exit_group(child()))
}

/// The same as glibc's `fork()` makes it: a `clone` for which the kernel stores
/// the child's number at `tid`, in the memory of the child.
#[track_caller]
pub fn fork_tid<F: FnOnce() -> usize + Copy + 'static>(tid: UPtr<u32>, child: F) -> isize {
    // CLONE_CHILD_CLEARTID | CLONE_CHILD_SETTID | SIGCHLD
    clone(56, [0x120_0011, 0, 0, tid.0, 0, 0], None, move || {
        exit_group(child())
    })
}

/// The system call `nr` (`clone`, `clone3`, `fork`, `vfork`) with `args`, in
/// whose child `child` runs. `stack` is that of the child if it has one of its
/// own: where it starts and ends (the call's arguments say so too).
#[track_caller]
pub fn clone<F: FnOnce() + Copy + 'static>(
    nr: usize,
    args: [usize; 6],
    stack: Option<(usize, usize)>,
    child: F,
) -> isize {
    backend::with_child(nr, args, stack, child)
}

/// A thread of the process, as `pthread_create` makes one.
#[derive(Clone, Copy)]
pub struct Thread {
    /// The kernel stores the thread's number here, and 0 when it has exited.
    word: UPtr<u32>,
    pub tid: usize,
}

/// `CLONE_VM | CLONE_FS | CLONE_FILES | CLONE_SIGHAND | CLONE_THREAD | CLONE_SYSVSEM |
/// CLONE_SETTLS | CLONE_PARENT_SETTID | CLONE_CHILD_CLEARTID`
const CLONE_THREAD: usize = 0x3d_0f00;
const THREAD_STACK: usize = 0x8000;

/// Starts a thread that runs `f` and exits: `mmap` of its stack, then the
/// `clone3` that glibc makes for `pthread_create`.
#[track_caller]
pub fn spawn<F: FnOnce() + Copy + 'static>(f: F) -> Thread {
    let mut memory = User::new(THREAD_STACK);
    let low = memory.room::<u8>(THREAD_STACK - 0x100).0;
    let word = memory.room::<u32>(1);
    let args = memory.room::<[usize; 11]>(1);
    // The flags, the pidfd, child_tid, parent_tid, the signal at the exit, the
    // stack and its size, the TLS pointer; set_tid and cgroup are not used.
    let size = THREAD_STACK - 0x100;
    args.store([
        CLONE_THREAD,
        0,
        word.0,
        word.0,
        0,
        low,
        size,
        word.0,
        0,
        0,
        0,
    ]);
    let stack = Some((low, low + size));
    let tid = ok(clone(435, [args.0, 88, 0, 0, 0, 0], stack, move || {
        f();
        exit(0)
    }));
    Thread { word, tid }
}

impl Thread {
    pub fn exited(self) -> bool {
        self.word.atomic_load() == 0
    }

    /// Waits until the thread has exited, as `pthread_join` does.
    #[track_caller]
    pub fn join(self) {
        loop {
            let tid = self.word.atomic_load();
            if tid == 0 {
                return;
            }
            // FUTEX_WAIT_BITSET | FUTEX_CLOCK_REALTIME, any bit
            syscall(
                202,
                &[self.word.0, 265, tid as usize, 0, 0, u32::MAX as usize],
            );
        }
    }
}

/// What a signal handler gets.
#[derive(Clone, Copy)]
pub struct Signal {
    pub number: i32,
    /// The address of the `siginfo_t`.
    pub info: UPtr<u8>,
    /// The address of the `ucontext_t`.
    pub context: UPtr<u8>,
}

/// The address to give the kernel as the handler that runs `f`, which captures
/// nothing. When `f` returns, the handler returns from the signal
/// (`rt_sigreturn`, a system call of its own).
pub fn handler<F: Fn(Signal) + Copy + 'static>(f: F) -> usize {
    const {
        assert!(
            size_of::<F>() == 0,
            "a signal handler cannot capture values"
        )
    };
    backend::handler(f)
}

/// The address to give the kernel as `sa_restorer`.
pub fn restorer() -> usize {
    backend::restorer()
}

const SA_RESTORER: usize = 0x0400_0000;

/// `rt_sigaction(signal, &{handler, flags | SA_RESTORER, restorer, mask}, old, 8)`,
/// with the structure at `act` (32 bytes of user memory).
#[track_caller]
pub fn sigaction(
    signal: usize,
    act: UPtr<[usize; 4]>,
    handler: usize,
    flags: usize,
    mask: usize,
    old: usize,
) -> isize {
    act.store([handler, flags | SA_RESTORER, restorer(), mask]);
    syscall(13, &[signal, act.0, old, 8])
}

/// Computes: `n` rounds of a loop in user mode, in which interrupts arrive.
#[inline(never)]
pub fn spin(n: usize) {
    for i in 0..n {
        core::hint::black_box(i);
    }
}

/// `sprintf` without the 0 at the end: puts `text`, a string or
/// `format_args!(..)` (at most 256 bytes), at `buffer`; returns its length.
#[track_caller]
pub fn put_text(buffer: UPtr<u8>, text: impl fmt::Display) -> usize {
    struct Line([u8; 256], usize);
    impl fmt::Write for Line {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            self.0[self.1..][..s.len()].copy_from_slice(s.as_bytes());
            self.1 += s.len();
            Ok(())
        }
    }
    let mut line = Line([0; 256], 0);
    fmt::Write::write_fmt(&mut line, format_args!("{text}")).unwrap();
    buffer.put(&line.0[..line.1]);
    line.1
}

/// `printf`: `text` is put at `buffer` and written with one `write(1, ..)`.
#[track_caller]
pub fn print(buffer: UPtr<u8>, text: impl fmt::Display) {
    let len = put_text(buffer, text);
    syscall(1, &[1, buffer.0, len]);
}

/// The test, or a part of it, does not run, for this reason (`GTEST_SKIP`).
/// `run.sh` reports it.
pub fn skip(why: &str) {
    backend::skip(why);
}

/// `exit`: the calling thread ends.
pub fn exit(code: usize) -> ! {
    syscall(60, &[code]);
    unreachable!("the exit returned")
}

/// `exit_group`: the process ends.
pub fn exit_group(code: usize) -> ! {
    backend::process_ends();
    syscall(231, &[code]);
    unreachable!("the exit returned")
}

/// The program, the first of the system, is done: the machine powers off.
pub fn power_off() -> ! {
    backend::process_ends();
    syscall(169, &[0xfee1dead, 672274793, 0x4321fedc]);
    unreachable!("the machine still runs")
}
