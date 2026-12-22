// SPDX-License-Identifier: MPL-2.0

//! Two CPUs share a `VmSpace`. In each round CPU 0 maps a page, both CPUs read
//! it, CPU 0 unmaps it and flushes the TLBs, and both CPUs read the address
//! again.
//!
//! The first reads leave the translation in the TLB of each CPU, and KMiri's
//! CPUs drop none by themselves. So the second reads fail as they should only
//! if the kernel flushed its own TLB and that of the other CPU; without that
//! flush they reach the old frame. (`smp-tlb-shootdown` never reads the page:
//! nothing is cached there, and it passes without any flush.)

#![no_std]
#![forbid(unsafe_code)]
#![feature(format_args_nl)]

extern crate alloc;

#[path = "../../smp-ap-tasks/src/pin_sched.rs"]
mod pin_sched;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use ostd::{
    cpu::num_cpus,
    mm::{
        CachePolicy, FrameAllocOptions, PAGE_SIZE, PageFlags, PageProperty, UFrame, VmIo, VmSpace,
    },
    power::{ExitCode, poweroff},
    sync::SpinLock,
    task::{Task, TaskOptions, disable_preempt},
};
use pin_sched::Pinned;

const ADDR: usize = 0x1000;
const ROUNDS: usize = 4;

static SHARED_VM: SpinLock<Option<Arc<VmSpace>>> = SpinLock::new(None);
/// How far CPU 0 is: round `r` is mapped at `2 * r + 1` and unmapped at `2 * r + 2`.
static STEP: AtomicUsize = AtomicUsize::new(0);
/// The last step after which CPU 1 read the page.
static READ: AtomicUsize = AtomicUsize::new(0);

/// Reads the page after step `step` on this CPU, where `vm` is active.
fn check_read(vm: &VmSpace, step: usize) {
    let value = vm.reader(ADDR, 4).unwrap().read_val::<u32>();
    if step % 2 == 1 {
        assert_eq!(value.ok(), Some(step as u32), "a mapped page");
    } else {
        assert!(value.is_err(), "read {value:?} from an unmapped page");
    }
}

fn wait_until(what: &str, cond: impl Fn() -> bool) {
    for _ in 0..10_000 {
        if cond() {
            return;
        }
        Task::yield_now();
    }
    panic!("timed out waiting until {what}");
}

fn ap_entry() {
    let cpu = pin_sched::cpu();
    TaskOptions::new(move || {
        if cpu == 1 {
            wait_until("CPU 0 made the VmSpace", || STEP.load(SeqCst) > 0);
            let vm = SHARED_VM.lock().clone().unwrap();
            vm.activate();
            for step in 1..=2 * ROUNDS {
                wait_until("CPU 0 did the next step", || STEP.load(SeqCst) == step);
                check_read(&vm, step);
                READ.store(step, SeqCst);
            }
        }
        loop {
            Task::yield_now();
        }
    })
    .data(Pinned(cpu))
    .spawn()
    .unwrap();
}

#[ostd::main]
fn kernel_main() {
    assert!(num_cpus() >= 2);
    pin_sched::install(ap_entry);
    // No user page is mapped on demand: an access to an unmapped page fails.
    ostd::mm::fault::inject_user_page_fault_handler(|_| Err(()));

    TaskOptions::new(|| {
        let vm = Arc::new(VmSpace::new());
        vm.activate();
        *SHARED_VM.lock() = Some(Arc::clone(&vm));
        let finish = |step| {
            STEP.store(step, SeqCst);
            check_read(&vm, step);
            wait_until("CPU 1 read the page", || READ.load(SeqCst) == step);
        };

        for round in 0..ROUNDS {
            let mapped = 2 * round + 1;
            {
                let frame: UFrame = FrameAllocOptions::new().alloc_frame().unwrap().into();
                frame.write_val(0, &(mapped as u32)).unwrap();
                let preempt = disable_preempt();
                let mut cursor = vm.cursor_mut(&preempt, &(ADDR..ADDR + PAGE_SIZE)).unwrap();
                cursor.map(frame, PageProperty::new_user(PageFlags::RW, CachePolicy::Writeback));
            }
            finish(mapped);
            {
                let preempt = disable_preempt();
                let mut cursor = vm.cursor_mut(&preempt, &(ADDR..ADDR + PAGE_SIZE)).unwrap();
                cursor.unmap(PAGE_SIZE);
                cursor.flusher().dispatch_tlb_flush();
                cursor.flusher().sync_tlb_flush();
            }
            finish(mapped + 1);
        }

        ostd::miri_println!("smp-tlb-stale-read: rounds={ROUNDS}");
        ostd::miri_println!("smp-tlb-stale-read: ok");
        poweroff(ExitCode::Success);
    })
    .spawn()
    .unwrap();
}
