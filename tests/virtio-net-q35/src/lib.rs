//! Asterinas' own virtio network driver (`aster-virtio`) drives the network
//! device of `kmiri.toml` on virtio-pci, as on QEMU q35, Asterinas' default
//! test machine:
//!
//! - `aster-virtio` finds the device (1af4:1041) in slot 11, negotiates the
//!   features (of the device's it takes `VIRTIO_NET_F_MAC` and
//!   `VIRTIO_NET_F_STATUS`), reads the MAC address, fills the receive queue
//!   with 64 buffers, sets up the MSI-X vectors, and registers the device
//!   with `aster-network`.
//! - `send` puts an Ethernet frame behind the virtio-net header in the
//!   transmit queue.
//! - The device's peer is a wire back to it: each frame arrives in a receive
//!   buffer, the device sends the MSI-X message, the driver's interrupt
//!   handler raises the receive softirq, and that calls the callback.
//!   `receive` then returns the frame.
//!
//! Expected: "virtio-net-q35: sent", "virtio-net-q35: received ok", and the
//! kernel powers off.
#![no_std]
#![deny(unsafe_code)]
#![feature(format_args_nl)]

extern crate alloc;

use alloc::{vec, vec::Vec};
use core::sync::atomic::{AtomicU32, Ordering};

use aster_bigtcp::{
    device::NetError,
    packet::{FreshTxPacket, LinkLayer, TxPacket},
};
use component::InitStage;
use ostd::{
    mm::{VmReader, VmWriter},
    task::{Task, TaskOptions},
};

/// The MAC address of the device of `kmiri.toml`.
const MAC: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];

/// How often the receive softirq has called the callback.
static ARRIVALS: AtomicU32 = AtomicU32::new(0);
/// Timer interrupts so far: the periodic timer of `kmiri.toml`, every 20000
/// basic blocks.
static TICKS: AtomicU32 = AtomicU32::new(0);
/// The frames come back at once, long before this many timer interrupts.
const MAX_TICKS: u32 = 100;

/// An Ethernet frame of `len` bytes from the device to the broadcast address,
/// with an experimental EtherType and payload bytes counting up from `seed`.
fn frame(len: usize, seed: u8) -> Vec<u8> {
    let mut frame = vec![0xff; 6];
    frame.extend_from_slice(&MAC);
    frame.extend_from_slice(&[0x88, 0xb5]);
    frame.extend((frame.len()..len).map(|i| seed.wrapping_add(i as u8)));
    frame
}

fn tx_packet(frame: &[u8]) -> TxPacket<LinkLayer> {
    let mut builder = FreshTxPacket::<LinkLayer>::alloc(frame.len()).unwrap().to_builder();
    let written = builder.append_writer().write(&mut VmReader::from(frame));
    assert_eq!(written, frame.len());
    builder.commit(written);
    builder.build()
}

#[ostd::ktest::miri_main]
fn kernel_main() {
    component::init_all(InitStage::Bootstrap, component::parse_metadata!()).unwrap();

    let name = aster_virtio::device::network::DEVICE_NAME;
    let device = aster_network::get_device(name).expect("no virtio network device");
    assert_eq!(device.lock().mac_addr().0, MAC);
    aster_network::register_recv_callback(name, || {
        ARRIVALS.fetch_add(1, Ordering::Relaxed);
    });

    TaskOptions::new(move || {
        // The smallest and the largest Ethernet frame.
        let frames = [frame(60, 1), frame(1514, 2)];
        for frame in &frames {
            device.lock().send(tx_packet(frame)).unwrap();
        }
        // The driver notifies the device at the end of a poll.
        device.lock().notify_poll_end();
        ostd::miri_println!("virtio-net-q35: sent");

        // Nothing is received before the receive interrupt.
        while ARRIVALS.load(Ordering::Relaxed) == 0 {
            Task::yield_now();
        }
        for frame in &frames {
            let packet = loop {
                match device.lock().receive() {
                    Ok(packet) => break packet,
                    Err(NetError::NotReady) => {}
                    Err(error) => panic!("receive: {error:?}"),
                }
                Task::yield_now();
            };
            let mut bytes = vec![0; packet.len()];
            let read = packet.reader().read(&mut VmWriter::from(bytes.as_mut_slice()));
            assert_eq!(read, bytes.len());
            assert_eq!(&bytes, frame);
        }
        device.lock().notify_poll_end();
        ostd::miri_println!("virtio-net-q35: received ok");
        ostd::power::poweroff(ostd::power::ExitCode::Success);
    })
    .data(())
    .spawn()
    .unwrap();

    // Without the receive interrupt the frames never arrive; the timer still
    // interrupts.
    ostd::timer::register_callback_on_cpu(|| {
        if TICKS.fetch_add(1, Ordering::Relaxed) == MAX_TICKS {
            ostd::miri_println!("virtio-net-q35: the frames did not arrive");
            ostd::power::poweroff(ostd::power::ExitCode::Failure);
        }
    });
    loop {
        Task::yield_now();
    }
}
