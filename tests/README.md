# Run with QEMU

`OVMF.fd` can be inaccessible due to permission on Ubuntu desktop. Or the file path differs on machines.

So set `$OVMF_FD=/path/to/OVMF.fd` before any qemu command. E.g.

```
cd os
export OVMF_FD=$PWD/../OVMF.fd
OSDK_LOCAL_DEV=1 cargo osdk run
```

# Asterinas tests without a counterpart

The port layer of Asterinas no longer runs the kernel's drivers for the parts of a PC (the interrupt controllers, timers, PCI and segment registers). KMiri provides the primitives of a machine in their place. These tests were about those parts, and are gone:

| Test | What it was about |
| --- | --- |
| `virtio-blk-q35/one-vector.toml` | a virtio-pci device with a single MSI-X vector |
| `virtio-blk-q35/kmiri.toml` | a block device on PCI; on virtio-mmio it is `virtio-blk-microvm` |
| `virtio-blk-microvm/misrouted.toml` | a device wired to another input of the I/O APIC than the driver expects |
| `pit-tsc-calibration` | measuring the frequency of the TSC against the PIT |
| `arch-fs-gs-base` | reading and writing the FS and GS base registers |
| `cpu-local-before-base` | accessing CPU-local storage while the GS base is 0 |
