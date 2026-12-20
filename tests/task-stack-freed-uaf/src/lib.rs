// SPDX-License-Identifier: MPL-2.0

//! A task parks and is then freed: nothing will switch to it again, and its
//! kernel stack is freed with the frames of the task still on it. A pointer to
//! a local variable of the task dangles from then on. Reading through it is a
//! use-after-free, which KMiri reports.
//!
//! Two references keep a parked task: the one that it holds to itself while
//! parked, and the one of its waker. The bug of this kernel is that it drops
//! both of them.
//!
//! `task-stack-parked` is the same kernel without the bug: the task stays
//! parked on its stack, and the read is fine.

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

    // The task runs until it parks.
    while WAKER.lock().is_none() {
        Task::yield_now();
    }
    Task::yield_now();

    // SAFETY: None. These are the references that the parked task and the
    // waker in `WAKER` hold.
    unsafe {
        Arc::decrement_strong_count(Arc::as_ptr(&task));
        Arc::decrement_strong_count(Arc::as_ptr(&task));
    }
    // The last reference to the task.
    drop(task);

    let local = LOCAL.load(SeqCst);
    // SAFETY: None. The stack that `local` was on has been freed.
    let value = unsafe { local.read() };
    ostd::miri_println!("task-stack-freed-uaf: read {value:#x} from a freed stack");
}
