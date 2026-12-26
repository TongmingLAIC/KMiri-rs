//! What `loop_admission.cc` tests: the order in which a loop device admits a
//! request. A device bound read-only refuses a write with `EPERM` before it
//! looks at the capacity, the alignment or the payload, but after the
//! descriptor, the offset, the user range and the vector; that holds for a
//! zero-length `write` too, while an empty vector returns 0; on a writable device
//! a zero-length write returns 0 without a look at the capacity or the payload;
//! and `LOOP_SET_FD` and
//! `LOOP_CHANGE_FD` check the candidate descriptor, then the state of the
//! device, then the candidate's type and cycles, and keep the binding when they
//! fail.
//! From `loop_admission.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const WRITE: usize = 1;
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const IOCTL: usize = 16;
const PREAD64: usize = 17;
const PWRITE64: usize = 18;
const WRITEV: usize = 20;
const ALARM: usize = 37;
const WAIT4: usize = 61;
const FCNTL: usize = 72;
const FTRUNCATE: usize = 77;
const UNLINK: usize = 87;
const SETUID: usize = 105;
const SETGID: usize = 106;
const OPENAT: usize = 257;
const PWRITEV: usize = 296;

// Errors.
const EPERM: isize = 1;
const ENXIO: isize = 6;
const EBADF: isize = 9;
const EFAULT: isize = 14;
const EBUSY: isize = 16;
const EINVAL: isize = 22;
const ENOSPC: isize = 28;

// The flags and commands of the calls.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_DIRECT: usize = 0x4000;
const O_DIRECTORY: usize = 0x1_0000;
const O_PATH: usize = 0x20_0000;
const SEEK_CUR: usize = 1;
const F_GETFL: usize = 3;
const F_SETFL: usize = 4;

// The ioctls of the loop driver and of a block device.
const LOOP_SET_FD: usize = 0x4c00;
const LOOP_CLR_FD: usize = 0x4c01;
const LOOP_GET_STATUS64: usize = 0x4c05;
const LOOP_CHANGE_FD: usize = 0x4c06;
const LOOP_CTL_GET_FREE: usize = 0x4c82;
const BLKGETSIZE64: usize = 0x8008_1272;

// `struct loop_info64`.
const INFO_SIZE: usize = 232;
const INFO_FLAGS: usize = 52;
const LO_FLAGS_READ_ONLY: u32 = 1;

/// `kCapacity`.
const CAPACITY: usize = 4096;

/// The user id and group id of nobody.
const NOBODY: usize = 65534;

/// The backing file, with a fixed name for that of `mkstemp`.
const BACKING: &str = "/tmp/loop_admission_AAAAAA";

/// `struct iovec`: the base and the length.
type Iovec = [usize; 2];

/// `-1` as a descriptor or an address.
const MINUS_ONE: usize = usize::MAX;

fn open(path: usize, flags: usize) -> isize {
    syscall(OPENAT, &[AT_FDCWD as usize, path, flags, 0])
}

fn ioctl(fd: usize, command: usize, arg: usize) -> isize {
    syscall(IOCTL, &[fd, command, arg])
}

/// `ScopedFd`: closes its descriptor when it goes out of scope.
struct ScopedFd(isize);

impl ScopedFd {
    fn get(&self) -> usize {
        self.0 as usize
    }
}

impl Drop for ScopedFd {
    fn drop(&mut self) {
        if self.0 >= 0 {
            syscall(CLOSE, &[self.get()]);
        }
    }
}

/// A zeroed `loop_info64`.
fn zeroed_info(m: &mut User) -> UPtr<u8> {
    let status = m.room::<u8>(INFO_SIZE);
    status.put(&[0; INFO_SIZE]);
    status
}

/// Asserts that the `length` bytes at `data` are all 'A'.
fn assert_all_a(data: UPtr<u8>, length: usize) {
    for i in 0..length {
        assert_eq!(data.at(i).load(), b'A', "byte {i}");
    }
}

/// The fixture `LoopAdmission`: `SetUp` makes it, `TearDown` is its `Drop`.
struct LoopAdmission {
    device: usize,
    backing: usize,
    bound: bool,
    path: usize,
    loop_path: usize,
    /// Where `TearDown` asks for the status.
    status: UPtr<u8>,
}

impl LoopAdmission {
    /// `SetUp`.
    fn new(m: &mut User) -> Self {
        let path = m.str(BACKING);
        let backing = syscall(
            OPENAT,
            &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_EXCL, 0o600],
        );
        assert!(backing >= 0, "mkstemp: {backing}");
        let backing = backing as usize;
        assert_eq!(syscall(FTRUNCATE, &[backing, CAPACITY]), 0);
        let data = m.room::<u8>(CAPACITY);
        data.put(&[b'A'; CAPACITY]);
        assert_eq!(
            syscall(PWRITE64, &[backing, data.0, CAPACITY, 0]),
            CAPACITY as isize
        );
        let control = ScopedFd(open(m.str("/dev/loop-control"), O_RDWR));
        assert!(control.0 >= 0, "open: {}", control.0);
        let minor = ioctl(control.get(), LOOP_CTL_GET_FREE, 0);
        assert!(minor >= 0, "LOOP_CTL_GET_FREE: {minor}");
        let loop_path = m.room::<u8>(32);
        let len = put_text(loop_path, format_args!("/dev/loop{minor}"));
        loop_path.at(len).store(0);
        // Retain the same writable OFD from before the readonly binding.
        let device = open(loop_path.0, O_RDWR);
        assert!(device >= 0, "open: {device}");
        LoopAdmission {
            device: device as usize,
            backing,
            bound: false,
            path,
            loop_path: loop_path.0,
            status: m.room::<u8>(INFO_SIZE),
        }
    }

    /// `Bind`.
    fn bind(&mut self, readonly: bool) {
        if readonly {
            let candidate = ScopedFd(open(self.path, O_RDONLY));
            assert!(candidate.0 >= 0);
            assert_eq!(ioctl(self.device, LOOP_SET_FD, candidate.get()), 0);
        } else {
            assert_eq!(ioctl(self.device, LOOP_SET_FD, self.backing), 0);
        }
        self.bound = true;
    }

    /// `ExpectIoctlError`.
    #[track_caller]
    fn expect_ioctl_error(&self, command: usize, candidate: usize, expected: isize) {
        assert_eq!(
            ioctl(self.device, command, candidate),
            -expected,
            "command {command:#x}, candidate {candidate}"
        );
    }

    /// `ExpectOriginalDataAndPosition`.
    fn expect_original_data_and_position(&self, m: &mut User) {
        assert_eq!(syscall(LSEEK, &[self.device, 0, SEEK_CUR]), 0);
        let data = m.room::<u8>(CAPACITY);
        assert_eq!(
            syscall(PREAD64, &[self.backing, data.0, CAPACITY, 0]),
            CAPACITY as isize
        );
        assert_all_a(data, CAPACITY);
    }

    /// `ExpectBinding`.
    fn expect_binding(&self, m: &mut User, readonly: bool) {
        let status = zeroed_info(m);
        assert_eq!(ioctl(self.device, LOOP_GET_STATUS64, status.0), 0);
        let flags = status.field::<u32>(INFO_FLAGS).load();
        assert_eq!(flags & LO_FLAGS_READ_ONLY != 0, readonly);
        let capacity = m.value(0u64);
        assert_eq!(ioctl(self.device, BLKGETSIZE64, capacity.0), 0);
        assert_eq!(capacity.load(), CAPACITY as u64);
    }
}

impl Drop for LoopAdmission {
    /// `TearDown`.
    fn drop(&mut self) {
        // Failed pre-fix admission may unexpectedly bind an invalid candidate;
        // clean that real state too, without masking assertions.
        self.status.put(&[0; INFO_SIZE]);
        let actually_bound = ioctl(self.device, LOOP_GET_STATUS64, self.status.0) == 0;
        if self.bound || actually_bound {
            assert_eq!(ioctl(self.device, LOOP_CLR_FD, 0), 0);
        }
        syscall(CLOSE, &[self.device]);
        syscall(CLOSE, &[self.backing]);
        syscall(UNLINK, &[self.path]);
    }
}

/// `directory` and `path_only`: the two candidates of no regular kind.
fn open_candidates(m: &mut User, t: &LoopAdmission) -> (ScopedFd, ScopedFd) {
    let directory = ScopedFd(open(m.str("/tmp"), O_RDONLY | O_DIRECTORY));
    let path_only = ScopedFd(open(t.path, O_PATH));
    assert!(directory.0 >= 0);
    assert!(path_only.0 >= 0);
    (directory, path_only)
}

/// `pwritev(fd, vectors, count, offset)`, the offset in two halves as the C
/// library passes it.
fn pwritev(fd: usize, vectors: usize, count: usize, offset: usize) -> isize {
    syscall(PWRITEV, &[fd, vectors, count, offset, offset >> 32])
}

/// Sets `O_DIRECT` on `fd`.
fn set_direct(fd: usize) {
    let flags = syscall(FCNTL, &[fd, F_GETFL]);
    assert_eq!(syscall(FCNTL, &[fd, F_SETFL, flags as usize | O_DIRECT]), 0);
}

/// `LoopAdmission.ReadonlyScalarZeroAndBeyondRejectBeforePayload`.
fn readonly_scalar_zero_and_beyond_reject_before_payload(m: &mut User) {
    let mut t = LoopAdmission::new(m);
    t.bind(true);
    assert_eq!(syscall(WRITE, &[t.device, 0, 0]), -EPERM);
    for offset in [0, CAPACITY, CAPACITY + 1] {
        assert_eq!(
            syscall(PWRITE64, &[t.device, 0, 0, offset]),
            -EPERM,
            "zero at {offset}"
        );
        assert_eq!(
            syscall(PWRITE64, &[t.device, 1, 1, offset]),
            -EPERM,
            "nonempty at {offset}"
        );
    }
    t.expect_binding(m, true);
    t.expect_original_data_and_position(m);
}

/// `LoopAdmission.ReadonlyDirectRejectsBeforeAlignmentAndFault`.
fn readonly_direct_rejects_before_alignment_and_fault(m: &mut User) {
    let mut t = LoopAdmission::new(m);
    t.bind(true);
    set_direct(t.device);
    let data = m.room::<u8>(513);
    assert_eq!(syscall(PWRITE64, &[t.device, data.0 + 1, 1, 1]), -EPERM);
    assert_eq!(syscall(PWRITE64, &[t.device, 1, 512, 0]), -EPERM);
    assert_eq!(syscall(PWRITE64, &[t.device, 0, 0, CAPACITY + 1]), -EPERM);
    t.expect_original_data_and_position(m);
}

/// `LoopAdmission.ReadonlyEmptyVectorsUseGenericZeroContract`.
fn readonly_empty_vectors_use_generic_zero_contract(m: &mut User) {
    let mut t = LoopAdmission::new(m);
    t.bind(true);
    let empty = m.value::<Iovec>([1, 0]).0;
    assert_eq!(syscall(WRITEV, &[t.device, 1, 0]), 0);
    assert_eq!(syscall(WRITEV, &[t.device, empty, 1]), 0);
    assert_eq!(pwritev(t.device, empty, 1, CAPACITY + 1), 0);
    set_direct(t.device);
    assert_eq!(syscall(WRITEV, &[t.device, empty, 1]), 0);
    assert_eq!(pwritev(t.device, empty, 1, 1), 0);
    t.expect_original_data_and_position(m);
}

/// `LoopAdmission.ReadonlyVectorImportsBeforeDeviceAndPayloadFaultsAfterIt`.
fn readonly_vector_imports_before_device_and_payload_faults_after_it(m: &mut User) {
    let mut t = LoopAdmission::new(m);
    t.bind(true);
    assert_eq!(syscall(WRITEV, &[t.device, 1, 1]), -EFAULT);
    let bad_payload = m.value::<Iovec>([1, 1]).0;
    assert_eq!(syscall(WRITEV, &[t.device, bad_payload, 1]), -EPERM);
    assert_eq!(pwritev(t.device, bad_payload, 1, CAPACITY + 1), -EPERM);
    t.expect_original_data_and_position(m);
}

/// `LoopAdmission.NumericalAndDescriptorAdmissionPrecedeReadonlyState`.
fn numerical_and_descriptor_admission_precede_readonly_state(m: &mut User) {
    let mut t = LoopAdmission::new(m);
    t.bind(true);
    assert_eq!(syscall(WRITE, &[t.device, MINUS_ONE, 1]), -EFAULT);
    assert_eq!(syscall(WRITE, &[t.device, MINUS_ONE, 0]), -EFAULT);
    assert_eq!(syscall(PWRITE64, &[t.device, 0, 1, MINUS_ONE]), -EINVAL);
    let read_only = ScopedFd(open(t.loop_path, O_RDONLY));
    assert!(read_only.0 >= 0);
    assert_eq!(syscall(WRITE, &[read_only.get(), 0, 0]), -EBADF);
    assert_eq!(syscall(WRITEV, &[read_only.get(), 0, 0]), -EBADF);
}

/// `LoopAdmission.ScalarZeroChecksNumericalRangeForRegularAndBlockFiles`.
fn scalar_zero_checks_numerical_range_for_regular_and_block_files(m: &mut User) {
    let mut t = LoopAdmission::new(m);
    t.bind(false);
    for fd in [t.backing, t.device] {
        assert_eq!(syscall(WRITE, &[fd, 0, 0]), 0);
        assert_eq!(syscall(WRITE, &[fd, MINUS_ONE, 0]), -EFAULT, "fd {fd}");
    }
    t.expect_original_data_and_position(m);
}

/// `LoopAdmission.WritableZeroDoesNotCheckCapacityOrPayload`.
fn writable_zero_does_not_check_capacity_or_payload(m: &mut User) {
    let mut t = LoopAdmission::new(m);
    t.bind(false);
    assert_eq!(syscall(WRITE, &[t.device, 0, 0]), 0);
    assert_eq!(syscall(PWRITE64, &[t.device, 0, 0, CAPACITY + 1]), 0);
    let empty = m.value::<Iovec>([1, 0]).0;
    assert_eq!(syscall(WRITEV, &[t.device, empty, 1]), 0);
    assert_eq!(syscall(PWRITE64, &[t.device, 1, 1, CAPACITY]), -ENOSPC);
    t.expect_original_data_and_position(m);
}

/// `LoopAdmission.UnboundChangeChecksFdThenStateBeforeCandidateTypeAndCycle`.
fn unbound_change_checks_fd_then_state_before_candidate_type_and_cycle(m: &mut User) {
    let t = LoopAdmission::new(m);
    let (directory, path_only) = open_candidates(m, &t);
    t.expect_ioctl_error(LOOP_CHANGE_FD, MINUS_ONE, EBADF);
    t.expect_ioctl_error(LOOP_CHANGE_FD, path_only.get(), EBADF);
    t.expect_ioctl_error(LOOP_CHANGE_FD, directory.get(), ENXIO);
    t.expect_ioctl_error(LOOP_CHANGE_FD, t.backing, ENXIO);
    t.expect_ioctl_error(LOOP_CHANGE_FD, t.device, ENXIO);
    let status = zeroed_info(m);
    assert_eq!(ioctl(t.device, LOOP_GET_STATUS64, status.0), -ENXIO);
}

/// `LoopAdmission.BoundSetChecksFdThenBusyBeforeCandidateTypeAndCycle`.
fn bound_set_checks_fd_then_busy_before_candidate_type_and_cycle(m: &mut User) {
    let mut t = LoopAdmission::new(m);
    t.bind(false);
    let (directory, path_only) = open_candidates(m, &t);
    t.expect_ioctl_error(LOOP_SET_FD, MINUS_ONE, EBADF);
    t.expect_ioctl_error(LOOP_SET_FD, path_only.get(), EBADF);
    t.expect_ioctl_error(LOOP_SET_FD, directory.get(), EBUSY);
    t.expect_ioctl_error(LOOP_SET_FD, t.device, EBUSY);
    t.expect_binding(m, false);
    t.expect_original_data_and_position(m);
}

/// `LoopAdmission.WritableChangeChecksReadonlyBeforeCandidateCycle`.
fn writable_change_checks_readonly_before_candidate_cycle(m: &mut User) {
    let mut t = LoopAdmission::new(m);
    t.bind(false);
    let (directory, path_only) = open_candidates(m, &t);
    t.expect_ioctl_error(LOOP_CHANGE_FD, MINUS_ONE, EBADF);
    t.expect_ioctl_error(LOOP_CHANGE_FD, path_only.get(), EBADF);
    t.expect_ioctl_error(LOOP_CHANGE_FD, directory.get(), EINVAL);
    t.expect_ioctl_error(LOOP_CHANGE_FD, t.device, EINVAL);
    t.expect_binding(m, false);
}

/// `LoopAdmission.ReadonlyChangeValidatesCandidateAfterStateAndPreservesBindingOnError`.
fn readonly_change_validates_candidate_after_state(m: &mut User) {
    let mut t = LoopAdmission::new(m);
    t.bind(true);
    let (directory, path_only) = open_candidates(m, &t);
    t.expect_ioctl_error(LOOP_CHANGE_FD, MINUS_ONE, EBADF);
    t.expect_ioctl_error(LOOP_CHANGE_FD, path_only.get(), EBADF);
    t.expect_ioctl_error(LOOP_CHANGE_FD, directory.get(), EINVAL);
    t.expect_ioctl_error(LOOP_CHANGE_FD, t.device, EBADF);
    // A writable regular candidate remains valid for a readonly loop.
    assert_eq!(ioctl(t.device, LOOP_CHANGE_FD, t.backing), 0);
    t.expect_binding(m, true);
    let data = m.room::<u8>(512);
    assert_eq!(syscall(PREAD64, &[t.device, data.0, 512, 0]), 512);
    assert_all_a(data, 512);
    t.expect_original_data_and_position(m);
}

/// The child of `UnprivilegedReadonlyControlMayChangeReadonlyBacking`.
fn configure_without_privilege(mut m: User, control: usize, backing: usize) -> usize {
    // Fail a stuck configuration syscall without stalling the runner.
    syscall(ALARM, &[10]);
    assert_eq!(syscall(SETGID, &[NOBODY]), 0);
    assert_eq!(syscall(SETUID, &[NOBODY]), 0);
    assert_eq!(ioctl(control, LOOP_CHANGE_FD, MINUS_ONE), -EBADF);
    assert_eq!(ioctl(control, LOOP_CHANGE_FD, backing), 0);
    let status = zeroed_info(&mut m);
    assert_eq!(ioctl(control, LOOP_GET_STATUS64, status.0), 0);
    assert_ne!(
        status.field::<u32>(INFO_FLAGS).load() & LO_FLAGS_READ_ONLY,
        0
    );
    0
}

/// `LoopAdmission.UnprivilegedReadonlyControlMayChangeReadonlyBacking`.
fn unprivileged_readonly_control_may_change_readonly_backing(m: &mut User) {
    let mut t = LoopAdmission::new(m);
    t.bind(true);
    let control = ScopedFd(open(t.loop_path, O_RDONLY));
    assert!(control.0 >= 0, "open: {}", control.0);
    let tid = m.room(1);
    let (child_memory, control_fd, backing) = (*m, control.get(), t.backing);
    let child = fork_tid(tid, move || {
        configure_without_privilege(child_memory, control_fd, backing)
    });
    assert!(child >= 0, "fork: {child}");
    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
    let status = status.load();
    // `WIFEXITED` and `WEXITSTATUS`.
    assert!(status & 0x7f == 0, "configuration child status {status}");
    assert_eq!(status >> 8 & 0xff, 0);
    t.expect_binding(m, true);
    t.expect_original_data_and_position(m);
}

/// `LoopAdmission.UnboundSetRejectsInvalidTypeAndSelfAfterFdAdmission`.
fn unbound_set_rejects_invalid_type_and_self_after_fd_admission(m: &mut User) {
    let mut t = LoopAdmission::new(m);
    let (directory, path_only) = open_candidates(m, &t);
    t.expect_ioctl_error(LOOP_SET_FD, path_only.get(), EBADF);
    t.expect_ioctl_error(LOOP_SET_FD, directory.get(), EINVAL);
    t.expect_ioctl_error(LOOP_SET_FD, t.device, EBADF);
    t.bind(false);
    t.expect_binding(m, false);
}

pub fn main() {
    let mut m = User::new(0x80000);
    readonly_scalar_zero_and_beyond_reject_before_payload(&mut m);
    readonly_direct_rejects_before_alignment_and_fault(&mut m);
    readonly_empty_vectors_use_generic_zero_contract(&mut m);
    readonly_vector_imports_before_device_and_payload_faults_after_it(&mut m);
    numerical_and_descriptor_admission_precede_readonly_state(&mut m);
    scalar_zero_checks_numerical_range_for_regular_and_block_files(&mut m);
    writable_zero_does_not_check_capacity_or_payload(&mut m);
    unbound_change_checks_fd_then_state_before_candidate_type_and_cycle(&mut m);
    bound_set_checks_fd_then_busy_before_candidate_type_and_cycle(&mut m);
    writable_change_checks_readonly_before_candidate_cycle(&mut m);
    readonly_change_validates_candidate_after_state(&mut m);
    unprivileged_readonly_control_may_change_readonly_backing(&mut m);
    unbound_set_rejects_invalid_type_and_self_after_fd_admission(&mut m);
    exit_group(0)
}
