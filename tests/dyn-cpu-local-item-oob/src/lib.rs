//! An access through one dynamically allocated CPU-local item must not reach
//! the next item of the chunk.
//!
//! `DynCpuLocalChunk` cuts page frames into items of `ITEM_SIZE` bytes. OSTD
//! tells KMiri about every item it hands out, so KMiri checks an access to an
//! item as an access to one allocation of that size. Without that, the frames
//! of the chunk are one piece of memory, and a pointer to one item reads its
//! neighbour unnoticed.
//!
//! Expected: the control completes; the read one item further is Undefined
//! Behavior, an access past the end of the 8 bytes of the item.
#![no_std]
#![feature(format_args_nl)]

use core::sync::atomic::AtomicU64;

use ostd::cpu::{CpuId, local::DynCpuLocalChunk};

#[ostd::ktest::miri_main]
fn kernel_main() {
    let mut chunk = DynCpuLocalChunk::<8>::new().unwrap();
    let first = chunk.alloc(&mut |_| AtomicU64::new(1)).unwrap();
    let second = chunk.alloc(&mut |_| AtomicU64::new(2)).unwrap();

    let bsp = CpuId::bsp();
    let item = first.get_on_cpu(bsp).as_ptr();
    // The second item lies right behind the first one.
    assert_eq!(second.get_on_cpu(bsp).as_ptr() as usize, item as usize + 8);
    // SAFETY: `item` points to the first item, which is alive.
    assert_eq!(unsafe { item.read() }, 1);
    ostd::miri_println!("dyn-cpu-local-item-oob: control ok");

    // SAFETY: none; this read through the pointer to the first item is the
    // access under test.
    let value = unsafe { item.add(1).read() };
    ostd::miri_println!("dyn-cpu-local-item-oob: the read past the item was not reported ({value})");

    assert!(chunk.try_dealloc(first).is_ok());
    assert!(chunk.try_dealloc(second).is_ok());
}
