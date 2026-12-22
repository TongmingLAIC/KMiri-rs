//! A device keeps the address of DMA memory that the kernel has taken back,
//! and writes it when the frame belongs to something else.
//!
//! The kernel drives the virtio block device that `kmiri.toml` adds at
//! 0xfeb00000 with nothing but safe OSTD APIs: `IoMem::acquire` for its
//! registers and `DmaCoherent` for its rings.
//!
//! - Control: a read request into `DmaCoherent` memory completes, and the
//!   buffer holds the disk's bytes.
//! - The stale buffer: the kernel allocates a second `DmaCoherent`, keeps its
//!   address and drops it, then allocates frames until it holds that frame
//!   again, as memory of its own. A read request with the data buffer at the
//!   kept address makes the device write the frame.
//!
//! No rule of Rust sees that write: the frame is untyped memory, whose bytes
//! change under their new owner. KMiri reports it because OSTD tells it what
//! DMA hands to devices (`kern_miri_dma_map`) and takes back
//! (`kern_miri_dma_unmap`): the frame was taken back when the `DmaCoherent`
//! was dropped. A kernel that does not tell lets the write through, and this
//! test then ends with the last line it prints.
//!
//! Expected: "control ok" is printed, then KMiri reports a device that wrote
//! memory which the kernel has not handed to devices, at the MMIO write that
//! notifies the device.
#![no_std]
#![forbid(unsafe_code)]
#![feature(format_args_nl)]

extern crate alloc;

use alloc::vec::Vec;

use ostd::{
    io::IoMem,
    mm::{FrameAllocOptions, HasDaddr, HasPaddr, USegment, VmIo, VmIoOnce, dma::DmaCoherent},
};

/// The registers of the device in `kmiri.toml`.
const VIRTIO_MMIO: core::ops::Range<usize> = 0xfeb0_0000..0xfeb0_0200;

// Offsets in the first page of `Blk::dma`; the data buffer is the second page.
const DESC: usize = 0x000;
const AVAIL: usize = 0x100;
const USED: usize = 0x200;
const HEADER: usize = 0x300;
const STATUS: usize = 0x310;
const DATA: usize = 0x1000;
const QUEUE_SIZE: u16 = 4;
const SECTOR_SIZE: usize = 512;

/// A minimal virtio-mmio block driver: version 2 registers, one queue.
struct Blk {
    regs: IoMem,
    dma: DmaCoherent,
}

impl Blk {
    /// Initializes the device as in VIRTIO 1.3, 3.1.1.
    fn new() -> Self {
        let regs = IoMem::acquire(VIRTIO_MMIO).unwrap();
        let dma = DmaCoherent::alloc(2, true).unwrap();
        let blk = Self { regs, dma };
        assert_eq!(blk.reg(0x000), 0x7472_6976, "magic");
        assert_eq!(blk.reg(0x004), 2, "version");
        assert_eq!(blk.reg(0x008), 2, "block device");
        blk.set_reg(0x070, 0);
        blk.set_reg(0x070, 1 | 2);
        blk.set_reg(0x014, 1);
        let features = blk.reg(0x010);
        assert_eq!(features & 1, 1, "VIRTIO_F_VERSION_1");
        // A machine that translates the device's addresses (`translation.toml`)
        // offers VIRTIO_F_ACCESS_PLATFORM too, and the driver has to accept it.
        blk.set_reg(0x024, 1);
        blk.set_reg(0x020, features & (1 | 2));
        blk.set_reg(0x070, 1 | 2 | 8);
        assert_eq!(blk.reg(0x070) & 8, 8, "FEATURES_OK");
        blk.set_reg(0x030, 0);
        assert!(blk.reg(0x034) >= u32::from(QUEUE_SIZE));
        blk.set_reg(0x038, u32::from(QUEUE_SIZE));
        let base = blk.dma.daddr() as u64;
        for (reg, offset) in [(0x080, DESC), (0x090, AVAIL), (0x0a0, USED)] {
            let addr = base + offset as u64;
            blk.set_reg(reg, addr as u32);
            blk.set_reg(reg + 4, (addr >> 32) as u32);
        }
        blk.set_reg(0x044, 1);
        blk.set_reg(0x070, 1 | 2 | 8 | 4);
        blk
    }

    fn reg(&self, offset: usize) -> u32 {
        self.regs.read_once::<u32>(offset).unwrap()
    }

    fn set_reg(&self, offset: usize, value: u32) {
        self.regs.write_once::<u32>(offset, &value).unwrap();
    }

    fn set_desc(&self, index: usize, addr: usize, len: u32, flags: u16, next: u16) {
        let desc = DESC + 16 * index;
        self.dma.write_val(desc, &(addr as u64)).unwrap();
        self.dma.write_val(desc + 8, &len).unwrap();
        self.dma.write_val(desc + 12, &flags).unwrap();
        self.dma.write_val(desc + 14, &next).unwrap();
    }

    /// Reads `sector` into the 512 bytes at device address `buf`, and
    /// returns the request's status byte.
    fn read_sector(&self, sector: u64, buf: usize) -> u8 {
        self.dma.write_val(HEADER, &0u32).unwrap(); // VIRTIO_BLK_T_IN
        self.dma.write_val(HEADER + 4, &0u32).unwrap();
        self.dma.write_val(HEADER + 8, &sector).unwrap();
        self.dma.write_val(STATUS, &0xffu8).unwrap();
        let base = self.dma.daddr();
        self.set_desc(0, base + HEADER, 16, 1, 1);
        self.set_desc(1, buf, SECTOR_SIZE as u32, 2 | 1, 2);
        self.set_desc(2, base + STATUS, 1, 2, 0);

        let idx: u16 = self.dma.read_val(AVAIL + 2).unwrap();
        let slot = AVAIL + 4 + 2 * usize::from(idx % QUEUE_SIZE);
        self.dma.write_val(slot, &0u16).unwrap();
        self.dma.write_val(AVAIL + 2, &idx.wrapping_add(1)).unwrap();
        self.set_reg(0x050, 0); // QueueNotify

        while self.dma.read_val::<u16>(USED + 2).unwrap() != idx.wrapping_add(1) {
            core::hint::spin_loop();
        }
        self.dma.read_val(STATUS).unwrap()
    }
}

#[ostd::ktest::miri_main]
fn kernel_main() {
    let blk = Blk::new();

    let status = blk.read_sector(1, blk.dma.daddr() + DATA);
    assert_eq!(status, 0);
    for i in 0..SECTOR_SIZE {
        let byte: u8 = blk.dma.read_val(DATA + i).unwrap();
        assert_eq!(byte, ((SECTOR_SIZE + i) % 251) as u8);
    }
    ostd::miri_println!("dma-stale-buffer: control ok");

    // A buffer that the kernel hands to devices and takes back.
    let buffer = DmaCoherent::alloc(1, true).unwrap();
    let (frame, stale) = (buffer.paddr(), buffer.daddr());
    drop(buffer);

    // The frame is free again. The kernel allocates until it holds it, as
    // memory of its own.
    let mut others = Vec::new();
    let owner: USegment = loop {
        let segment = FrameAllocOptions::new().alloc_segment(1).unwrap();
        if segment.paddr() == frame {
            break segment.into();
        }
        others.push(segment);
        assert!(others.len() < 64, "the freed frame is not allocated again");
    };
    owner.write_val(0, &0xa5u8).unwrap();

    blk.read_sector(1, stale);
    let byte: u8 = owner.read_val(0).unwrap();
    ostd::miri_println!("dma-stale-buffer: the device wrote the frame, its first byte is {byte:#x}");
}
