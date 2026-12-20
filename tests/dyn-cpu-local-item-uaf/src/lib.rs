//! Reading a dynamically allocated CPU-local item after it was deallocated
//! must be reported as a use after free.
//!
//! `DynCpuLocalChunk::try_dealloc` only clears a bit of the chunk's bitmap:
//! the frames of the chunk stay allocated, so to Rust a stale pointer to the
//! item still points into live memory. OSTD tells KMiri when an item goes
//! back to the chunk, and KMiri ends the object there.
//!
//! Expected: the control completes; the read after `try_dealloc` is Undefined
//! Behavior, a use after free.
#![no_std]
#![feature(format_args_nl)]

use core::sync::atomic::AtomicU64;

use ostd::cpu::{CpuId, local::DynCpuLocalChunk};

#[ostd::ktest::miri_main]
fn kernel_main() {
    let mut chunk = DynCpuLocalChunk::<8>::new().unwrap();
    let item = chunk.alloc(&mut |_| AtomicU64::new(1)).unwrap();

    let stale = item.get_on_cpu(CpuId::bsp()).as_ptr();
    // SAFETY: `stale` points to the item, which is alive.
    assert_eq!(unsafe { stale.read() }, 1);
    ostd::miri_println!("dyn-cpu-local-item-uaf: control ok");

    assert!(chunk.try_dealloc(item).is_ok());
    // SAFETY: none; this read is the use after free under test.
    let value = unsafe { stale.read() };
    ostd::miri_println!("dyn-cpu-local-item-uaf: the stale read was not reported ({value})");
}
