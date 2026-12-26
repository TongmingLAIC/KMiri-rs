//! DragonOS: the logical block size that a loop device publishes. An unbound
//! device answers `ENXIO` before it looks at a size; `LOOP_CONFIGURE` and
//! `LOOP_SET_BLOCK_SIZE` refuse what is not a power of two in `[512, 4096]`
//! and leave the device as it was, except that a `block_size` of 0 in
//! `LOOP_CONFIGURE` means the default, 512; a change moves the queue limits
//! while the soft block size and the capacity stay; a descriptor that is already
//! open with `O_DIRECT` sees the new size, with the checks that come first and
//! the ones that are clipped at the tail; and `LO_FLAGS_DIRECT_IO` follows the
//! backing file's open intent rather than a request that was turned off.
//! From `loop_logical_block_size.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// The system calls of the test, by number.
const OPENAT: usize = 257;
const CLOSE: usize = 3;
const FTRUNCATE: usize = 77;
const IOCTL: usize = 16;
const UNLINK: usize = 87;
const PREAD64: usize = 17;
const PWRITE64: usize = 18;

// The flags of `open`, and the errors of the test.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_DIRECT: usize = 0x4000;
const MODE_0600: usize = 0o600;
const ENXIO: isize = 6;
const EBADF: isize = 9;
const EINVAL: isize = 22;
const ENOSPC: isize = 28;

// The ioctls of the loop driver and of a block device.
const LOOP_CLR_FD: usize = 0x4C01;
const LOOP_GET_STATUS64: usize = 0x4C05;
const LOOP_SET_CAPACITY: usize = 0x4C07;
const LOOP_SET_DIRECT_IO: usize = 0x4C08;
const LOOP_SET_BLOCK_SIZE: usize = 0x4C09;
const LOOP_CONFIGURE: usize = 0x4C0A;
const LOOP_CTL_GET_FREE: usize = 0x4C82;
const BLKBSZGET: usize = 0x8008_1270;
const BLKSSZGET: usize = 0x1268;
const BLKPBSZGET: usize = 0x127B;
const BLKIOMIN: usize = 0x1278;
const BLKGETSIZE64: usize = 0x8008_1272;

// `struct loop_info64` and `struct loop_config`: the offsets of the fields
// that the test writes and reads. The `info` of `loop_config` lies at 8.
const INFO_OFFSET: usize = 24;
const INFO_SIZELIMIT: usize = 32;
const INFO_FLAGS: usize = 52;
const INFO_SIZE: usize = 232;
const CONFIG_FD: usize = 0;
const CONFIG_BLOCK_SIZE: usize = 4;
const CONFIG_INFO_OFFSET: usize = 8 + INFO_OFFSET;
const CONFIG_INFO_SIZELIMIT: usize = 8 + INFO_SIZELIMIT;
const CONFIG_INFO_FLAGS: usize = 8 + INFO_FLAGS;
const CONFIG_SIZE: usize = 304;

/// `LO_FLAGS_DIRECT_IO`.
const LO_FLAGS_DIRECT_IO: usize = 1 << 4;

/// `kCapacity` of the fixture.
const CAPACITY: u64 = 65536 + 512;

/// The backing file of `SetUp`, with the fixed name `AAAAAA`.
const TMP: &str = "/tmp/loop_logical_AAAAAA";

/// `/dev/loop` with the minor that `LOOP_CTL_GET_FREE` gave.
fn loop_path(m: &mut User, minor: usize) -> UPtr<u8> {
    let path = m.room::<u8>(32);
    let len = put_text(path, format_args!("/dev/loop{minor}"));
    path.at(len).store(0);
    path
}

/// `SetUp` and `TearDown` of `LoopLogicalBlockSize`: the backing file, the
/// loop device, its path, and the zeroed `loop_info64` of `TearDown`.
struct Fixture {
    backing: usize,
    backing_path: UPtr<u8>,
    path: UPtr<u8>,
    device: usize,
    info: UPtr<u8>,
}

impl Fixture {
    /// `SetUp`.
    fn new(m: &mut User) -> Self {
        let backing_path = UPtr::<u8>::new(m.str(TMP));
        let backing = ok(syscall(
            OPENAT,
            &[
                AT_FDCWD as usize,
                backing_path.0,
                O_RDWR | O_CREAT | O_EXCL,
                MODE_0600,
            ],
        ));
        let result = syscall(FTRUNCATE, &[backing, CAPACITY as usize]);
        assert_eq!(result, 0, "errno={}", -result);
        let control = ok(syscall(
            OPENAT,
            &[AT_FDCWD as usize, m.str("/dev/loop-control"), O_RDWR, 0],
        ));
        let minor = syscall(IOCTL, &[control, LOOP_CTL_GET_FREE, 0]);
        syscall(CLOSE, &[control]);
        assert!(minor >= 0, "LOOP_CTL_GET_FREE failed: {}", -minor);
        let path = loop_path(m, minor as usize);
        let device = ok(syscall(OPENAT, &[AT_FDCWD as usize, path.0, O_RDWR, 0]));
        let info = m.room::<u8>(INFO_SIZE);
        Fixture {
            backing,
            backing_path,
            path,
            device,
            info,
        }
    }

    /// `Configure`.
    fn configure(&self, m: &mut User, logical: u32, offset: u64, limit: u64) {
        let config = m.room::<u8>(CONFIG_SIZE);
        config.field::<u32>(CONFIG_FD).store(self.backing as u32);
        config.field::<u32>(CONFIG_BLOCK_SIZE).store(logical);
        config.field::<u64>(CONFIG_INFO_OFFSET).store(offset);
        config.field::<u64>(CONFIG_INFO_SIZELIMIT).store(limit);
        let result = syscall(IOCTL, &[self.device, LOOP_CONFIGURE, config.0]);
        assert_eq!(result, 0, "errno={}", -result);
    }
}

impl Drop for Fixture {
    /// `TearDown`.
    fn drop(&mut self) {
        if syscall(IOCTL, &[self.device, LOOP_GET_STATUS64, self.info.0]) == 0 {
            let result = syscall(IOCTL, &[self.device, LOOP_CLR_FD, 0]);
            assert_eq!(result, 0, "errno={}", -result);
        }
        syscall(CLOSE, &[self.device]);
        syscall(CLOSE, &[self.backing]);
        syscall(UNLINK, &[self.backing_path.0]);
    }
}

/// `ExpectGeometry`: the three queue limits, then the capacity.
fn expect_geometry(m: &mut User, device: usize, logical: usize, capacity: u64) {
    for command in [BLKSSZGET, BLKPBSZGET, BLKIOMIN] {
        let value = m.value(0u64);
        let result = syscall(IOCTL, &[device, command, value.0]);
        assert_eq!(result, 0, "errno={}", -result);
        assert_eq!(value.load(), logical as u64, "command={command:#x}");
    }
    let bytes = m.value(0u64);
    let result = syscall(IOCTL, &[device, BLKGETSIZE64, bytes.0]);
    assert_eq!(result, 0, "errno={}", -result);
    assert_eq!(bytes.load(), capacity);
}

/// `OpenFreeLoop`: a free loop device, opened `O_RDWR`.
fn open_free_loop(m: &mut User) -> isize {
    let control = syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/dev/loop-control"), O_RDWR, 0],
    );
    if control < 0 {
        return -1;
    }
    let minor = syscall(IOCTL, &[control as usize, LOOP_CTL_GET_FREE, 0]);
    let device = if minor >= 0 {
        let path = loop_path(m, minor as usize);
        syscall(OPENAT, &[AT_FDCWD as usize, path.0, O_RDWR, 0])
    } else {
        -1
    };
    syscall(CLOSE, &[control as usize]);
    device
}

/// A buffer of `len` bytes, aligned to `align`, in user memory.
fn aligned(m: &mut User, len: usize, align: usize) -> UPtr<u8> {
    let raw = m.room::<u8>(len + align);
    UPtr::new(raw.0.next_multiple_of(align))
}

/// `LoopLogicalBlockSize.UnboundStatePrecedesInvalidSize`.
fn unbound_state_precedes_invalid_size(m: &mut User) {
    let f = Fixture::new(m);
    for size in [0usize, 1, 512, 768, 4096, 8192] {
        assert_eq!(
            syscall(IOCTL, &[f.device, LOOP_SET_BLOCK_SIZE, size]),
            -ENXIO
        );
    }
}

/// `LoopLogicalBlockSize.InvalidConfigureLeavesDeviceUnbound`.
fn invalid_configure_leaves_device_unbound(m: &mut User) {
    let f = Fixture::new(m);
    for size in [1u32, 768, 8192] {
        let config = m.room::<u8>(CONFIG_SIZE);
        config.field::<u32>(CONFIG_FD).store(f.backing as u32);
        config.field::<u32>(CONFIG_BLOCK_SIZE).store(size);
        assert_eq!(
            syscall(IOCTL, &[f.device, LOOP_CONFIGURE, config.0]),
            -EINVAL
        );
        let info = m.room::<u8>(INFO_SIZE);
        assert_eq!(
            syscall(IOCTL, &[f.device, LOOP_GET_STATUS64, info.0]),
            -ENXIO
        );
    }
}

/// `LoopLogicalBlockSize.BadBackingDescriptorPrecedesInvalidSize`.
fn bad_backing_descriptor_precedes_invalid_size(m: &mut User) {
    let f = Fixture::new(m);
    let config = m.room::<u8>(CONFIG_SIZE);
    config.field::<u32>(CONFIG_FD).store(u32::MAX);
    config.field::<u32>(CONFIG_BLOCK_SIZE).store(768);
    assert_eq!(
        syscall(IOCTL, &[f.device, LOOP_CONFIGURE, config.0]),
        -EBADF
    );
}

/// `LoopLogicalBlockSize.SetValidatesFullWidthAndPreservesGeometryOnFailure`.
fn set_validates_full_width_and_preserves_geometry_on_failure(m: &mut User) {
    let f = Fixture::new(m);
    f.configure(m, 1024, 0, 0);
    for size in [0usize, 1, 768, 8192, (1usize << 32) + 512] {
        assert_eq!(
            syscall(IOCTL, &[f.device, LOOP_SET_BLOCK_SIZE, size]),
            -EINVAL
        );
        expect_geometry(m, f.device, 1024, CAPACITY);
    }
}

/// `LoopLogicalBlockSize.RuntimeUpdatesAllQueueLimitsButPreservesSoftBlockSize`.
fn runtime_updates_all_queue_limits_but_preserves_soft_block_size(m: &mut User) {
    let f = Fixture::new(m);
    f.configure(m, 512, 0, 0);
    let initial = m.value(0u64);
    let result = syscall(IOCTL, &[f.device, BLKBSZGET, initial.0]);
    assert_eq!(result, 0, "errno={}", -result);
    for size in [4096usize, 1024, 2048, 512, 512] {
        let result = syscall(IOCTL, &[f.device, LOOP_SET_BLOCK_SIZE, size]);
        assert_eq!(result, 0, "errno={}", -result);
        expect_geometry(m, f.device, size, CAPACITY);
        let soft = m.value(0u64);
        let result = syscall(IOCTL, &[f.device, BLKBSZGET, soft.0]);
        assert_eq!(result, 0, "errno={}", -result);
        assert_eq!(soft.load(), initial.load());
    }
}

/// `LoopLogicalBlockSize.ByteOffsetAndLimitRemainByteParametersWithLargeLogicalSize`.
fn byte_offset_and_limit_remain_byte_parameters_with_large_logical_size(m: &mut User) {
    let f = Fixture::new(m);
    f.configure(m, 4096, 513, 1701);
    expect_geometry(m, f.device, 4096, 1536);
    let info = m.room::<u8>(INFO_SIZE);
    let result = syscall(IOCTL, &[f.device, LOOP_GET_STATUS64, info.0]);
    assert_eq!(result, 0, "errno={}", -result);
    assert_eq!(info.field::<u64>(INFO_OFFSET).load(), 513);
    assert_eq!(info.field::<u64>(INFO_SIZELIMIT).load(), 1701);
    let result = syscall(IOCTL, &[f.device, LOOP_SET_CAPACITY, 0]);
    assert_eq!(result, 0, "errno={}", -result);
    expect_geometry(m, f.device, 4096, 1536);
}

/// `LoopLogicalBlockSize.AlreadyOpenDirectDescriptionUsesUpdatedLogicalSize`.
fn already_open_direct_description_uses_updated_logical_size(m: &mut User, data: UPtr<u8>) {
    let f = Fixture::new(m);
    f.configure(m, 512, 0, 0);
    let direct = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, f.path.0, O_RDWR | O_DIRECT, 0],
    ));
    for i in 0..8192 {
        data.at(i).store(b'L');
    }
    let result = syscall(IOCTL, &[f.device, LOOP_SET_BLOCK_SIZE, 4096]);
    assert_eq!(result, 0, "errno={}", -result);
    assert_eq!(syscall(PWRITE64, &[direct, data.0, 512, 0]), -EINVAL);
    assert_eq!(syscall(PREAD64, &[direct, data.0, 4096, 512]), -EINVAL);
    assert_eq!(syscall(PWRITE64, &[direct, data.0 + 1, 4096, 0]), -EINVAL);
    assert_eq!(syscall(PWRITE64, &[direct, data.0 + 512, 4096, 0]), 4096);
    assert_eq!(syscall(PREAD64, &[direct, data.0 + 512, 4096, 0]), 4096);
    assert_eq!(syscall(PWRITE64, &[direct, data.0, 4096, 0]), 4096);
    assert_eq!(syscall(PREAD64, &[direct, data.0, 4096, 0]), 4096);
    let result = syscall(IOCTL, &[f.device, LOOP_SET_BLOCK_SIZE, 1024]);
    assert_eq!(result, 0, "errno={}", -result);
    assert_eq!(syscall(PWRITE64, &[direct, data.0, 1024, 1024]), 1024);
    assert_eq!(syscall(PREAD64, &[direct, data.0, 1024, 1024]), 1024);
    syscall(CLOSE, &[direct]);
}

/// `LoopLogicalBlockSize.DirectChecksClippedTailButEofPrecedesAlignment`.
fn direct_checks_clipped_tail_but_eof_precedes_alignment(m: &mut User, data: UPtr<u8>) {
    let f = Fixture::new(m);
    f.configure(m, 4096, 0, 0);
    let direct = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, f.path.0, O_RDWR | O_DIRECT, 0],
    ));
    for i in 0..8192 {
        data.at(i).store(0);
    }
    for offset in [65536usize, 61440] {
        assert_eq!(syscall(PWRITE64, &[direct, data.0, 8192, offset]), -EINVAL);
        assert_eq!(syscall(PREAD64, &[direct, data.0, 8192, offset]), -EINVAL);
    }
    assert_eq!(
        syscall(PREAD64, &[direct, data.0, 4096, CAPACITY as usize]),
        0
    );
    assert_eq!(
        syscall(PWRITE64, &[direct, data.0, 4096, CAPACITY as usize]),
        -ENOSPC
    );
    syscall(CLOSE, &[direct]);
}

/// `LoopLogicalBlockSize.GeometryReevaluatesDirectBackingOpenIntent`.
fn geometry_reevaluates_direct_backing_open_intent(m: &mut User) {
    let f = Fixture::new(m);
    f.configure(m, 4096, 0, 0);
    let backing = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, f.path.0, O_RDWR | O_DIRECT, 0],
    ));
    let outer = open_free_loop(m);
    assert!(outer >= 0, "OpenFreeLoop failed: {}", -outer);
    let config = m.room::<u8>(CONFIG_SIZE);
    config.field::<u32>(CONFIG_FD).store(backing as u32);
    let result = syscall(IOCTL, &[outer as usize, LOOP_CONFIGURE, config.0]);
    assert_eq!(result, 0, "errno={}", -result);
    let logical = m.value(0u64);
    let result = syscall(IOCTL, &[outer as usize, BLKSSZGET, logical.0]);
    assert_eq!(result, 0, "errno={}", -result);
    assert_eq!(logical.load(), 512);
    for size in [512usize, 4096, 512, 4096] {
        let result = syscall(IOCTL, &[outer as usize, LOOP_SET_BLOCK_SIZE, size]);
        assert_eq!(result, 0, "errno={}", -result);
        let status = m.room::<u8>(INFO_SIZE);
        let result = syscall(IOCTL, &[outer as usize, LOOP_GET_STATUS64, status.0]);
        assert_eq!(result, 0, "errno={}", -result);
        let direct = status.field::<u32>(INFO_FLAGS).load() & LO_FLAGS_DIRECT_IO as u32;
        assert_eq!(size == 4096, direct != 0);
    }
    syscall(IOCTL, &[outer as usize, LOOP_CLR_FD, 0]);
    syscall(CLOSE, &[outer as usize]);
    syscall(CLOSE, &[backing]);
}

/// `LoopLogicalBlockSize.DisabledExplicitDirectIntentDoesNotPersistAsHiddenRequest`.
fn disabled_explicit_direct_intent_does_not_persist_as_hidden_request(m: &mut User) {
    let f = Fixture::new(m);
    f.configure(m, 4096, 0, 0);
    let outer = open_free_loop(m);
    assert!(outer >= 0, "OpenFreeLoop failed: {}", -outer);
    let config = m.room::<u8>(CONFIG_SIZE);
    config.field::<u32>(CONFIG_FD).store(f.device as u32);
    config.field::<u32>(CONFIG_BLOCK_SIZE).store(512);
    config
        .field::<u32>(CONFIG_INFO_FLAGS)
        .store(LO_FLAGS_DIRECT_IO as u32);
    let result = syscall(IOCTL, &[outer as usize, LOOP_CONFIGURE, config.0]);
    assert_eq!(result, 0, "errno={}", -result);
    let result = syscall(IOCTL, &[outer as usize, LOOP_SET_BLOCK_SIZE, 4096]);
    assert_eq!(result, 0, "errno={}", -result);
    let status = m.room::<u8>(INFO_SIZE);
    let result = syscall(IOCTL, &[outer as usize, LOOP_GET_STATUS64, status.0]);
    assert_eq!(result, 0, "errno={}", -result);
    assert_eq!(
        status.field::<u32>(INFO_FLAGS).load() & LO_FLAGS_DIRECT_IO as u32,
        0
    );
    let result = syscall(IOCTL, &[outer as usize, LOOP_SET_DIRECT_IO, 1]);
    assert_eq!(result, 0, "errno={}", -result);
    let result = syscall(IOCTL, &[outer as usize, LOOP_GET_STATUS64, status.0]);
    assert_eq!(result, 0, "errno={}", -result);
    assert_ne!(
        status.field::<u32>(INFO_FLAGS).load() & LO_FLAGS_DIRECT_IO as u32,
        0
    );
    let result = syscall(IOCTL, &[outer as usize, LOOP_SET_BLOCK_SIZE, 512]);
    assert_eq!(result, 0, "errno={}", -result);
    let result = syscall(IOCTL, &[outer as usize, LOOP_SET_BLOCK_SIZE, 4096]);
    assert_eq!(result, 0, "errno={}", -result);
    let result = syscall(IOCTL, &[outer as usize, LOOP_GET_STATUS64, status.0]);
    assert_eq!(result, 0, "errno={}", -result);
    assert_eq!(
        status.field::<u32>(INFO_FLAGS).load() & LO_FLAGS_DIRECT_IO as u32,
        0
    );
    syscall(IOCTL, &[outer as usize, LOOP_CLR_FD, 0]);
    syscall(CLOSE, &[outer as usize]);
}

/// `LoopLogicalBlockSize.LogicalChangeDrainsOldDirtyDataBeforePublishing`.
fn logical_change_drains_old_dirty_data_before_publishing(m: &mut User) {
    let f = Fixture::new(m);
    f.configure(m, 512, 0, 0);
    let bytes = m.room::<u8>(512);
    for i in 0..512 {
        bytes.at(i).store(b'Q');
    }
    let result = syscall(PWRITE64, &[f.device, bytes.0, 512, 4096]);
    assert_eq!(result, 512, "errno={}", -result);
    let result = syscall(IOCTL, &[f.device, LOOP_SET_BLOCK_SIZE, 4096]);
    assert_eq!(result, 0, "errno={}", -result);
    for i in 0..512 {
        bytes.at(i).store(0);
    }
    let result = syscall(PREAD64, &[f.backing, bytes.0, 512, 4096]);
    assert_eq!(result, 512, "errno={}", -result);
    for i in 0..512 {
        assert_eq!(bytes.at(i).load(), b'Q', "byte {i}");
    }
}

pub fn main() {
    let mut m = User::new(0x2_0000);
    let data = aligned(&mut m, 8192, 4096);

    // The eleven `LoopLogicalBlockSize` tests, in the order of the trace.
    unbound_state_precedes_invalid_size(&mut m);
    invalid_configure_leaves_device_unbound(&mut m);
    bad_backing_descriptor_precedes_invalid_size(&mut m);
    set_validates_full_width_and_preserves_geometry_on_failure(&mut m);
    runtime_updates_all_queue_limits_but_preserves_soft_block_size(&mut m);
    byte_offset_and_limit_remain_byte_parameters_with_large_logical_size(&mut m);
    already_open_direct_description_uses_updated_logical_size(&mut m, data);
    direct_checks_clipped_tail_but_eof_precedes_alignment(&mut m, data);
    geometry_reevaluates_direct_backing_open_intent(&mut m);
    disabled_explicit_direct_intent_does_not_persist_as_hidden_request(&mut m);
    logical_change_drains_old_dirty_data_before_publishing(&mut m);

    // The five parameterized `LoopConfiguredGeometry` tests.
    for logical in [0u32, 512, 1024, 2048, 4096] {
        let f = Fixture::new(&mut m);
        f.configure(&mut m, logical, 0, 0);
        expect_geometry(
            &mut m,
            f.device,
            if logical == 0 { 512 } else { logical as usize },
            CAPACITY,
        );
    }
    exit_group(0)
}
