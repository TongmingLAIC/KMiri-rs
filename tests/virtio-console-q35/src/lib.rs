//! Asterinas' own virtio console driver (`aster-virtio`) drives the console
//! of `kmiri.toml` on virtio-pci, as on QEMU q35, Asterinas' default test
//! machine:
//!
//! - `aster-virtio` finds the device (1af4:1043) in slot 10, negotiates the
//!   features (it leaves `VIRTIO_CONSOLE_F_MULTIPORT` out), sets up the
//!   receive and transmit queues of port 0 and their MSI-X vectors, and
//!   registers the device with `aster-console`.
//! - `send` puts bytes in the transmit queue: the device writes them to the
//!   output.
//! - The device has the input "ping\n". The driver offers a receive buffer of
//!   one byte at a time; the device fills it and sends the MSI-X message, and
//!   the driver's interrupt handler passes the byte to the callback.
//!
//! Expected: "sent through the virtio console" on the output,
//! "virtio-console-q35: received ok", and the kernel powers off.
#![no_std]
#![deny(unsafe_code)]
#![feature(format_args_nl)]

extern crate alloc;

use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use component::InitStage;
use ostd::{
    mm::{Infallible, VmReader},
    sync::SpinLock,
    task::{Task, TaskOptions},
};

/// What the console of `kmiri.toml` receives.
const INPUT: &[u8] = b"ping\n";

static RECEIVED: SpinLock<[u8; 16]> = SpinLock::new([0; 16]);
static RECEIVED_LEN: AtomicUsize = AtomicUsize::new(0);
/// Timer interrupts so far: the periodic timer of `kmiri.toml`, every 20000
/// basic blocks.
static TICKS: AtomicU32 = AtomicU32::new(0);
/// The input arrives as soon as the driver offers buffers, long before this
/// many timer interrupts.
const MAX_TICKS: u32 = 100;

/// Called by the driver's interrupt handler with the bytes it received.
fn on_input(mut reader: VmReader<Infallible>) {
    let mut received = RECEIVED.disable_irq().lock();
    while reader.remain() > 0 {
        let len = RECEIVED_LEN.load(Ordering::Relaxed);
        received[len] = reader.read_val().unwrap();
        RECEIVED_LEN.store(len + 1, Ordering::Relaxed);
    }
}

#[ostd::ktest::miri_main]
fn kernel_main() {
    component::init_all(InitStage::Bootstrap, component::parse_metadata!()).unwrap();

    let (_, device) = aster_console::all_devices()
        .into_iter()
        .find(|(name, _)| name == aster_virtio::device::console::DEVICE_NAME)
        .expect("no virtio console");
    device.register_callback(&on_input);

    TaskOptions::new(move || {
        device.send(b"sent through the virtio console\n");
        while RECEIVED_LEN.load(Ordering::Relaxed) < INPUT.len() {
            // The interrupt handler collects the input.
            Task::yield_now();
        }
        assert_eq!(&RECEIVED.disable_irq().lock()[..INPUT.len()], INPUT);
        ostd::miri_println!("virtio-console-q35: received ok");
        ostd::power::poweroff(ostd::power::ExitCode::Success);
    })
    .data(())
    .spawn()
    .unwrap();

    // Without the receive interrupt the input never arrives; the timer still
    // interrupts.
    ostd::timer::register_callback_on_cpu(|| {
        if TICKS.fetch_add(1, Ordering::Relaxed) == MAX_TICKS {
            ostd::miri_println!("virtio-console-q35: the input did not arrive");
            ostd::power::poweroff(ostd::power::ExitCode::Failure);
        }
    });
    loop {
        Task::yield_now();
    }
}
