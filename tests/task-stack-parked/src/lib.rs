// SPDX-License-Identifier: MPL-2.0

//! The control of `task-stack-freed-uaf`: a task parks and stays parked. Its
//! kernel stack is still there, with the frames of the task on it, so reading
//! a local variable of the task through a pointer is fine.

#![no_std]
#![feature(format_args_nl)]

extern crate alloc;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicPtr, Ordering::SeqCst};

use ostd::{
    sync::{SpinLock, Waiter, Waker},
    task::{Task, TaskOptions},
};

static LOCAL: AtomicPtr<u64> = AtomicPtr::new(core::ptr::null_mut());
static WAKER: SpinLock<Option<Arc<Waker>>> = SpinLock::new(None);

#[ostd::ktest::miri_main]
fn kernel_main() {
    let task = TaskOptions::new(|| {
        let mut local = 0x5a5a_u64;
        LOCAL.store(&raw mut local, SeqCst);
        let (waiter, waker) = Waiter::new_pair();
        *WAKER.lock() = Some(waker);
        // Nothing wakes the task up.
        waiter.wait();
        unreachable!("the task was woken up");
    })
    .spawn()
    .unwrap();
    drop(task);

    // The task runs until it parks.
    while WAKER.lock().is_none() {
        Task::yield_now();
    }
    Task::yield_now();

    // The waker in `WAKER` keeps the task, and so its stack.
    let local = LOCAL.load(SeqCst);
    // SAFETY: The task is parked for good, and `local` is still on its stack.
    let value = unsafe { local.read() };
    assert_eq!(value, 0x5a5a);
    ostd::miri_println!("task-stack-parked: read {value:#x} from the stack of a parked task");
}
