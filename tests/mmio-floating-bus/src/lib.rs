//! An access to an address with neither memory nor a device behind it must be
//! reported.
//!
//! What real machines do there differs: some answer with a fixed value, some
//! raise an exception. No kernel should rely on it, and KMiri's list of devices
//! tells the kernel where the devices are, so it has no reason to probe. The
//! machine of this test has no devices.
//!
//! Expected: "reading" is printed, then KMiri reports the read as a violation of
//! the machine's rules.
#![no_std]
#![deny(unsafe_code)]
#![feature(format_args_nl)]

extern crate alloc;

use ostd::{io::IoMem, mm::VmIoOnce};

#[ostd::ktest::miri_main]
fn kernel_main() {
    let io_mem = IoMem::acquire(0xfeb0_0000..0xfeb0_0200).unwrap();
    ostd::miri_println!("mmio-floating-bus: reading");
    let value = io_mem.read_once::<u32>(0).unwrap();
    ostd::miri_println!("mmio-floating-bus: the read of {value:#x} was not reported");
}
