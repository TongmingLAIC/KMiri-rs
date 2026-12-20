//! An MMIO range with no device behind it reads as 0 under KMiri, as on QEMU.
//!
//! The full Asterinas kernel probes QEMU microvm's virtio-mmio slots, starting
//! at 0xfeb00000, and checks each slot's magic value. Where QEMU has neither
//! memory nor a device, a load returns 0 and a store is dropped (the reference
//! guest `dev/qemu-reference/unassigned` of KMiri, on q35 and on microvm), and
//! the driver skips the slot. KMiri models no device outside RAM and answers
//! the same.
//!
//! Expected: reads return 0, a write is dropped, and the kernel exits normally.
#![no_std]
#![deny(unsafe_code)]
#![feature(format_args_nl)]

extern crate alloc;

use ostd::{io::IoMem, mm::VmIoOnce};

#[ostd::ktest::miri_main]
fn kernel_main() {
    let io_mem = IoMem::acquire(0xfeb0_0000..0xfeb0_0200).unwrap();
    assert_eq!(io_mem.read_once::<u32>(0).unwrap(), 0);
    assert_eq!(io_mem.read_once::<u8>(4).unwrap(), 0);
    io_mem.write_once::<u32>(0, &0x1234_5678).unwrap();
    assert_eq!(io_mem.read_once::<u32>(0).unwrap(), 0);
    ostd::miri_println!("mmio-floating-bus: ok");
}
