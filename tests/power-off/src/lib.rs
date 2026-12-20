// SPDX-License-Identifier: MPL-2.0

//! The kernel powers the machine off with `ExitCode::Success`: the run ends
//! there, and its exit status is 0.

#![no_std]
#![deny(unsafe_code)]
#![feature(format_args_nl)]

extern crate alloc;

use ostd::power::{ExitCode, poweroff};

#[ostd::ktest::miri_main]
fn kernel_main() {
    ostd::miri_println!("power-off: powering off");
    poweroff(ExitCode::Success);
}
