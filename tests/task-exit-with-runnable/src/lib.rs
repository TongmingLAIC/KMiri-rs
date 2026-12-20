#![no_std]
#![feature(format_args_nl)]

extern crate alloc;

use core::sync::atomic::{AtomicUsize, Ordering};
use ostd::task::{Task, TaskOptions};

static COMPLETED: AtomicUsize = AtomicUsize::new(0);

// Regression for KMiri-rs/KMiri#277: `a` exits while `b` remains runnable.
// The exit of `a` must switch to another task, and so must that of `b`.
// Expected: two completions and a clean power off.
#[ostd::ktest::miri_main]
fn kernel_main() {
    let _a = TaskOptions::new(|| {
        let _b = TaskOptions::new(|| {
            COMPLETED.fetch_add(1, Ordering::SeqCst);
            ostd::miri_println!("b: done");
        })
        .spawn()
        .unwrap();
        COMPLETED.fetch_add(1, Ordering::SeqCst);
        ostd::miri_println!("a: done");
    })
    .spawn()
    .unwrap();

    // `a` and `b` each need a turn, and the scheduler may give this task one in between.
    for _ in 0..4 {
        Task::yield_now();
    }
    assert_eq!(COMPLETED.load(Ordering::SeqCst), 2);
    ostd::miri_println!("task-exit-with-runnable: ok");
}
