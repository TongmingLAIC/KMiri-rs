//! What applications for Tock are written with: its system calls, in the 64-bit
//! RISC-V encoding of kernel/src/utilities/arch_helpers.rs, and what libtock-c
//! does around them. There is no native half: natively the application is the C
//! program, and the kernel's trace of its system calls is compared.
#![forbid(unsafe_code)]

use core::fmt;

use crate::{backend, put_text, UPtr};

/// The variants of what a system call returns (its first word).
pub const FAILURE: usize = 0;
pub const FAILURE_U32: usize = 1;
pub const FAILURE_2_U32: usize = 2;
pub const FAILURE_U64: usize = 3;
pub const FAILURE_FNPTR: usize = 4;
pub const FAILURE_PTR_LEN: usize = 5;
pub const SUCCESS: usize = 128;
pub const SUCCESS_U32: usize = 129;
pub const SUCCESS_2_U32: usize = 130;
pub const SUCCESS_U64: usize = 131;
pub const SUCCESS_3_U32: usize = 132;
pub const SUCCESS_U32_U64: usize = 133;
pub const SUCCESS_FNPTR: usize = 134;
pub const SUCCESS_PTR_LEN: usize = 135;
pub const SUCCESS_PTR: usize = 136;

/// The codes of errors (the second word of a failure).
pub const FAIL: usize = 1;
pub const BUSY: usize = 2;
pub const INVAL: usize = 6;
pub const NOMEM: usize = 9;
pub const NOSUPPORT: usize = 10;
pub const NODEVICE: usize = 11;

pub type Ret = [usize; 4];

const ALARM: usize = 0;
const CONSOLE: usize = 1;
const LED: usize = 2;

/// Makes `$main`, a `fn(App)`, the application whose entry point is at `$entry`.
#[macro_export]
macro_rules! apps {
    ($($main:path => $entry:expr),*) => {
        #[no_mangle]
        fn kmiri_user_program() {
            $($crate::tock::app(|words| $main($crate::tock::App::new(words)), $entry);)*
        }
    };
}

#[doc(hidden)]
pub fn app<F: Fn([usize; 4]) + Copy + 'static>(main: F, entry: usize) {
    backend::place(main, entry)
}

/// Makes `f` the function at `at` in the application's flash, where the C
/// application has it, for the kernel to call (an upcall). When `f` returns, the
/// application goes on after its `yield`.
pub fn upcall<F: Fn([usize; 4]) + Copy + 'static>(at: usize, f: F) -> usize {
    backend::place(f, at);
    at
}

#[track_caller]
pub fn command(driver: usize, number: usize, arg1: usize, arg2: usize) -> Ret {
    backend::call(2, [driver, number, arg1, arg2, 0, 0])
}

#[track_caller]
pub fn subscribe(driver: usize, number: usize, upcall: usize, data: usize) -> Ret {
    backend::call(1, [driver, number, upcall, data, 0, 0])
}

#[track_caller]
pub fn allow_readwrite(driver: usize, number: usize, at: usize, len: usize) -> Ret {
    backend::call(3, [driver, number, at, len, 0, 0])
}

#[track_caller]
pub fn allow_readonly(driver: usize, number: usize, at: usize, len: usize) -> Ret {
    backend::call(4, [driver, number, at, len, 0, 0])
}

#[track_caller]
pub fn allow_userspace_read(driver: usize, number: usize, at: usize, len: usize) -> Ret {
    backend::call(7, [driver, number, at, len, 0, 0])
}

#[track_caller]
pub fn memop(operation: usize, arg: usize) -> Ret {
    backend::call(5, [operation, arg, 0, 0, 0, 0])
}

/// Waits for an upcall, which runs before this returns.
#[track_caller]
pub fn yield_wait() {
    backend::call(0, [1, 0, 0, 0, 0, 0]);
}

/// Runs an upcall if one is pending. The kernel stores at `flag` whether.
#[track_caller]
pub fn yield_no_wait(flag: UPtr<u8>) -> u8 {
    flag.store(0);
    backend::call(0, [0, flag.0, 0, 0, 0, 0]);
    flag.load()
}

/// Waits for the upcall of this subscription, and returns its arguments.
#[track_caller]
pub fn yield_wait_for(driver: usize, number: usize) -> [usize; 3] {
    let [a, b, c, _] = backend::call(0, [2, driver, number, 0, 0, 0]);
    [a, b, c]
}

/// `return code` in `main`.
pub fn exit(code: usize) -> ! {
    backend::call(6, [0, code, 0, 0, 0, 0]);
    unreachable!("the exit returned")
}

/// `libtock_led_count`.
#[track_caller]
pub fn led_count() -> Result<usize, usize> {
    match command(LED, 0, 0, 0) {
        [SUCCESS_U32, count, ..] => Ok(count),
        [FAILURE, code, ..] => Err(code),
        other => panic!("{other:x?}"),
    }
}

/// `libtock_led_on` and `libtock_led_off`.
#[track_caller]
pub fn led_set(led: usize, on: bool) {
    assert_eq!(command(LED, if on { 1 } else { 2 }, led, 0)[0], SUCCESS);
}

/// An application, as it starts.
pub struct App {
    /// Where the kernel put it: its binary (after the header) and its memory.
    pub flash: usize,
    pub memory: usize,
    /// The buffer of `stdout`, once there is one.
    stdout: Option<UPtr<u8>>,
}

impl App {
    #[doc(hidden)]
    pub fn new([flash, memory, _length, _break]: [usize; 4]) -> Self {
        App {
            flash,
            memory,
            stdout: None,
        }
    }

    /// The same application in an upcall, where `stdout` has its buffer
    /// `buffer` bytes into the memory.
    pub fn started(flash: usize, memory: usize, buffer: usize) -> Self {
        App {
            flash,
            memory,
            stdout: Some(UPtr::new(memory + buffer)),
        }
    }

    /// What libtock-c does before `main`: the stack ends `0x800` bytes into the
    /// memory, the variables of the application end `data_end` bytes into it.
    #[track_caller]
    pub fn start(&self, data_end: usize) {
        for (operation, at) in [(0, data_end), (10, 0x800), (11, data_end)] {
            assert_eq!(memop(operation, self.memory + at)[0], SUCCESS);
        }
    }

    /// `printf`. The first makes newlib allocate the buffer of `stdout`.
    #[track_caller]
    pub fn print(&mut self, text: impl fmt::Display) {
        let buffer = *self.stdout.get_or_insert_with(|| {
            let [variant, heap, ..] = memop(1, 0);
            assert_eq!(variant, SUCCESS_PTR);
            assert_eq!(memop(1, 0x408)[..2], [SUCCESS_PTR, heap]);
            UPtr::new(heap + 8)
        });
        let len = put_text(buffer, text);
        assert_eq!(
            allow_readonly(CONSOLE, 1, buffer.0, len)[..3],
            [SUCCESS_PTR_LEN, 0, 0]
        );
        assert_eq!(command(CONSOLE, 1, len, 0)[0], SUCCESS);
        assert_eq!(yield_wait_for(CONSOLE, 1), [len, 0, 0]);
        assert_eq!(
            allow_readonly(CONSOLE, 1, 0, 0)[..3],
            [SUCCESS_PTR_LEN, buffer.0, len]
        );
    }

    /// `libtocksync_alarm_delay_ms`. The function that the alarm calls is
    /// `alarm_upcall` bytes into the binary.
    #[track_caller]
    pub fn delay_ms(&self, ms: usize, alarm_upcall: usize) {
        let ask = |number| {
            let [variant, value, ..] = command(ALARM, number, 0, 0);
            assert_eq!(variant, SUCCESS_U32);
            value
        };
        let now = ask(2);
        // Three conversions between ticks and milliseconds ask for it.
        let frequency = [ask(1), ask(1), ask(1)][2];
        let fired = upcall(self.flash + alarm_upcall, |_| {
            // The time, to see which alarms are over.
            assert_eq!(command(ALARM, 2, 0, 0)[0], SUCCESS_U32);
        });
        assert_eq!(subscribe(ALARM, 0, fired, 0)[0], SUCCESS_FNPTR);
        let ticks = ms / 1000 * frequency + ms % 1000 * frequency / 1000;
        assert_eq!(command(ALARM, 6, now, ticks)[0], SUCCESS_U32);
        yield_wait();
    }
}
