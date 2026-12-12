// SPDX-License-Identifier: MPL-2.0

//! Asterinas measures the TSC against the PIT, with its own x86 code
//! (`arch/x86/kernel/tsc.rs` and `arch/x86/timer/pit.rs`), as it does on a
//! CPU that does not enumerate the TSC frequency in CPUID, QEMU's default CPU
//! models among them:
//!
//! - The CPUID of `kmiri.toml` has no TSC frequency (`[cpuid]`), so
//!   `init_tsc_freq` falls back to `determine_tsc_freq_via_pit`.
//! - That sets the PIT's channel 0 to a rate generator at 1000 Hz, maps ISA
//!   IRQ 0 through the I/O APIC (to global system interrupt 2, as the MADT
//!   says), and halts the CPU until 101 interrupts have come.
//! - The TSC ticks between the first and the last of them, over a tenth of a
//!   second, give the frequency.
//!
//! KMiri's TSC counts nanoseconds, and a period of the PIT is 1193 ticks of
//! 1/1193182 s, a little less than a millisecond: the kernel finds a TSC
//! frequency a little below 1 GHz, 999 847 000 Hz give or take the
//! rounding.
//!
//! Expected: "pit-tsc-calibration: ok", and the kernel powers off.
#![no_std]
#![deny(unsafe_code)]
#![feature(format_args_nl)]

extern crate alloc;

#[ostd::ktest::miri_main]
fn kernel_main() {
    let freq = ostd::arch::tsc_freq();
    ostd::miri_println!("pit-tsc-calibration: TSC frequency {freq} Hz");
    assert!((999_800_000..999_900_000).contains(&freq));
    ostd::miri_println!("pit-tsc-calibration: ok");
    ostd::power::poweroff(ostd::power::ExitCode::Success);
}
