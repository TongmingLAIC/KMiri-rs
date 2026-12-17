//! Asterinas' own virtio input driver (`aster-virtio`) takes the keys of the
//! virtio keyboard of `kmiri.toml` on virtio-pci, as on QEMU q35 with
//! `-device virtio-keyboard-pci` (Asterinas' TDX test machine):
//!
//! - `aster-virtio` finds the device (1af4:1052) in slot 10, sets up its event
//!   and status queues, reads the name and the event bits from the
//!   configuration space, makes 64 event buffers available and registers the
//!   device with `aster-input`.
//! - The test registers a handler class with `aster-input`, which connects it
//!   to the keyboard.
//! - Once the kernel has printed "type a key", the device sends "a" going
//!   down: the key event and `SYN_REPORT` in two buffers, then the MSI-X
//!   message. The driver's interrupt handler passes them to the handler. Once
//!   the kernel has printed "let the key go", "a" goes up the same way.
//!
//! Expected: "virtio-keyboard-q35: received ok", and the kernel powers off.
#![no_std]
#![deny(unsafe_code)]
#![feature(format_args_nl)]

extern crate alloc;

use alloc::sync::Arc;
use core::{
    any::Any,
    sync::atomic::{AtomicU32, AtomicUsize, Ordering},
};

use aster_input::{
    input_dev::{InputDevice, InputEvent},
    input_handler::{ConnectError, InputHandler, InputHandlerClass},
};
use aster_virtio::device::input::device::InputDevice as VirtioInputDevice;
use component::InitStage;
use ostd::{
    sync::SpinLock,
    task::{Task, TaskOptions},
};

/// The name the device gives (`ID_NAME`); its size counts the terminating
/// zero, as on QEMU, so the driver's name ends with it.
const NAME: &str = "QEMU Virtio Keyboard";
/// The events (type, code, value) that "a" (Linux key code 30) going down
/// makes, then `SYN_REPORT`.
const PRESS: [(u16, u16, i32); 2] = [(1, 30, 1), (0, 0, 0)];
/// The same for "a" going up.
const RELEASE: [(u16, u16, i32); 2] = [(1, 30, 0), (0, 0, 0)];

static RECEIVED: SpinLock<[(u16, u16, i32); 8]> = SpinLock::new([(0, 0, 0); 8]);
static RECEIVED_LEN: AtomicUsize = AtomicUsize::new(0);
/// Timer interrupts so far: the periodic timer of `kmiri.toml`, every 20000
/// basic blocks.
static TICKS: AtomicU32 = AtomicU32::new(0);
/// The keys arrive as soon as the kernel has printed its lines, long before
/// this many timer interrupts.
const MAX_TICKS: u32 = 100;

#[derive(Debug)]
struct RecorderClass;

impl InputHandlerClass for RecorderClass {
    fn name(&self) -> &str {
        "virtio-keyboard-q35"
    }

    fn connect(&self, dev: Arc<dyn InputDevice>) -> Result<Arc<dyn InputHandler>, ConnectError> {
        if dev.name().trim_end_matches('\0') != NAME {
            return Err(ConnectError::IncompatibleDevice);
        }
        Ok(Arc::new(Recorder))
    }

    fn disconnect(&self, _dev: &Arc<dyn InputDevice>) {}
}

#[derive(Debug)]
struct Recorder;

impl InputHandler for Recorder {
    /// Called by the driver's interrupt handler with the events it received.
    fn handle_events(&self, events: &[InputEvent]) {
        let mut received = RECEIVED.disable_irq().lock();
        for event in events {
            let len = RECEIVED_LEN.load(Ordering::Relaxed);
            received[len] = event.to_raw();
            RECEIVED_LEN.store(len + 1, Ordering::Relaxed);
        }
    }
}

/// Waits until the driver has passed on `expected` as the events from `start`
/// on. (They may come before the task gets here: the interrupt can come as
/// soon as the kernel has printed the line.)
fn receive(start: usize, expected: &[(u16, u16, i32)]) {
    while RECEIVED_LEN.load(Ordering::Relaxed) < start + expected.len() {
        // The interrupt handler collects the events.
        Task::yield_now();
    }
    assert_eq!(&RECEIVED.disable_irq().lock()[start..start + expected.len()], expected);
}

#[ostd::ktest::miri_main]
fn kernel_main() {
    component::init_all(InitStage::Bootstrap, component::parse_metadata!()).unwrap();

    let device = aster_input::all_devices()
        .into_iter()
        .find(|device| device.name().trim_end_matches('\0') == NAME)
        .expect("no virtio keyboard");
    assert!((device.as_ref() as &dyn Any).is::<VirtioInputDevice>());
    assert!(device.capability().look_like_keyboard());
    let _class = aster_input::register_handler_class(Arc::new(RecorderClass));

    TaskOptions::new(move || {
        ostd::miri_println!("virtio-keyboard-q35: type a key");
        receive(0, &PRESS);
        ostd::miri_println!("virtio-keyboard-q35: let the key go");
        receive(PRESS.len(), &RELEASE);
        ostd::miri_println!("virtio-keyboard-q35: received ok");
        ostd::power::poweroff(ostd::power::ExitCode::Success);
    })
    .data(())
    .spawn()
    .unwrap();

    // Without the event interrupt the keys never arrive; the timer still
    // interrupts.
    ostd::timer::register_callback_on_cpu(|| {
        if TICKS.fetch_add(1, Ordering::Relaxed) == MAX_TICKS {
            ostd::miri_println!("virtio-keyboard-q35: the keys did not arrive");
            ostd::power::poweroff(ostd::power::ExitCode::Failure);
        }
    });
    loop {
        Task::yield_now();
    }
}
