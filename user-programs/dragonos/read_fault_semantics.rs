//! What `read_fault_semantics.cc` tests: what a read that faults in its
//! destination takes out of the source. A pipe keeps the logical buffer whose
//! copy faulted (merged writes, spliced and teed buffers and packets each form
//! their own units); an eventfd and a signalfd consume their counter or signal;
//! a terminal returns what it has without waiting for more; and the size of a
//! pipe counts whole buffers.
//! From `read_fault_semantics.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const POLL: usize = 7;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const RT_SIGPROCMASK: usize = 14;
const IOCTL: usize = 16;
const READV: usize = 19;
const ALARM: usize = 37;
const GETPID: usize = 39;
const KILL: usize = 62;
const FCNTL: usize = 72;
const OPENAT: usize = 257;
const SPLICE: usize = 275;
const TEE: usize = 276;
const SIGNALFD4: usize = 289;
const EVENTFD2: usize = 290;
const PIPE2: usize = 293;

// Errors.
const EAGAIN: isize = 11;
const EFAULT: isize = 14;

// The flags and commands of the calls.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;
const O_NOCTTY: usize = 0x100;
const O_NONBLOCK: usize = 0x800;
const O_DIRECT: usize = 0x4000;
const O_CLOEXEC: usize = 0x8_0000;
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 2;
const MAP_ANONYMOUS: usize = 0x20;
const SPLICE_F_NONBLOCK: usize = 2;
const F_SETPIPE_SZ: usize = 1031;
const POLLIN: i16 = 1;
const POLLOUT: i16 = 4;
/// `EFD_NONBLOCK | EFD_CLOEXEC` and `SFD_NONBLOCK | SFD_CLOEXEC`.
const NONBLOCK_CLOEXEC: usize = O_NONBLOCK | O_CLOEXEC;
const SIGUSR1: usize = 10;
const SIGALRM: usize = 14;
const SIG_BLOCK: usize = 0;
const SIG_SETMASK: usize = 2;
const SIGSET_SIZE: usize = 8;
/// `sizeof(signalfd_siginfo)`.
const SIGINFO_SIZE: usize = 128;

// The terminal: its ioctls, `struct termios` of the kernel and the flags that
// `cfmakeraw` changes.
const TCGETS: usize = 0x5401;
const TCSETS: usize = 0x5402;
const TIOCSPTLCK: usize = 0x4004_5431;
const TIOCGPTN: usize = 0x8004_5430;
const TIOCGPTPEER: usize = 0x5441;
const TERMIOS_SIZE: usize = 36;
const C_IFLAG: usize = 0;
const C_OFLAG: usize = 4;
const C_CFLAG: usize = 8;
const C_LFLAG: usize = 12;
const C_CC: usize = 17;
const VTIME: usize = 5;
const VMIN: usize = 6;
/// `IGNBRK | BRKINT | PARMRK | ISTRIP | INLCR | IGNCR | ICRNL | IXON`
const RAW_IFLAG: u32 = 0x1 | 0x2 | 0x8 | 0x20 | 0x40 | 0x80 | 0x100 | 0x400;
const OPOST: u32 = 0x1;
/// `ECHO | ECHONL | ICANON | ISIG | IEXTEN`
const RAW_LFLAG: u32 = 0x8 | 0x40 | 0x2 | 0x1 | 0x8000;
const CSIZE: u32 = 0x30;
const PARENB: u32 = 0x100;
const CS8: u32 = 0x30;

/// `sysconf(_SC_PAGESIZE)`.
const PAGE: usize = 4096;

/// `tty_alarm_fired`, which the handler writes.
const GLOBALS: usize = 0x1000_0000;
const TTY_ALARM_FIRED: UPtr<i32> = UPtr::new(GLOBALS);

/// `struct iovec`: the base and the length.
type Iovec = [usize; 2];

/// Bytes as runs of equal values: `(value, count)`.
type Runs<'a> = &'a [(u8, usize)];

/// `std::vector<unsigned char>(length, value)`, in user memory.
fn filled(m: &mut User, length: usize, value: u8) -> UPtr<u8> {
    let bytes = m.room::<u8>(length);
    for i in 0..length {
        bytes.at(i).store(value);
    }
    bytes
}

/// `memcmp(actual, expected) == 0`.
#[track_caller]
fn expect_bytes(actual: UPtr<u8>, expected: Runs) {
    let mut at = 0;
    for &(value, count) in expected {
        for _ in 0..count {
            assert_eq!(actual.at(at).load(), value, "byte {at}");
            at += 1;
        }
    }
}

/// `Pipe`: a non-blocking pipe, closed when it goes out of scope.
struct Pipe {
    fds: [usize; 2],
}

impl Pipe {
    #[track_caller]
    fn new(m: &mut User, flags: usize) -> Self {
        let fds = m.value([-1i32, -1]);
        assert_eq!(syscall(PIPE2, &[fds.0, O_NONBLOCK | O_CLOEXEC | flags]), 0);
        Pipe {
            fds: fds.load().map(|fd| fd as usize),
        }
    }

    fn write(&self, buffer: usize, length: usize) -> isize {
        syscall(WRITE, &[self.fds[1], buffer, length])
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        syscall(CLOSE, &[self.fds[0]]);
        syscall(CLOSE, &[self.fds[1]]);
    }
}

/// `FaultMapping`: a page that can be written and, after it, one that cannot
/// be touched.
struct FaultMapping {
    bytes: UPtr<u8>,
}

impl FaultMapping {
    #[track_caller]
    fn new() -> Self {
        let bytes = ok(syscall(
            MMAP,
            &[
                0,
                PAGE * 2,
                PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANONYMOUS,
                usize::MAX,
                0,
            ],
        ));
        assert_eq!(syscall(MPROTECT, &[bytes + PAGE, PAGE, PROT_NONE]), 0);
        FaultMapping {
            bytes: UPtr::new(bytes),
        }
    }

    /// The address `before` bytes before the inaccessible page.
    fn end_minus(&self, before: usize) -> usize {
        self.bytes.0 + PAGE - before
    }
}

impl Drop for FaultMapping {
    fn drop(&mut self) {
        syscall(MUNMAP, &[self.bytes.0, PAGE * 2]);
    }
}

/// `ReadVariant`: `read`, or `readv` of two halves.
fn read_variant(m: &mut User, fd: usize, output: usize, count: usize, vectored: bool) -> isize {
    if !vectored {
        return syscall(READ, &[fd, output, count]);
    }
    // The copy must span iovecs within one logical pipe buffer.
    let iovs =
        m.value::<[Iovec; 2]>([[output, count / 2], [output + count / 2, count - count / 2]]);
    syscall(READV, &[fd, iovs.0, 2])
}

/// `ExpectRemaining`: the pipe holds these bytes and no more.
#[track_caller]
fn expect_remaining(m: &mut User, fd: usize, expected: Runs) {
    let size: usize = expected.iter().map(|&(_, count)| count).sum();
    let actual = filled(m, size + 1, 0);
    assert_eq!(syscall(READ, &[fd, actual.0, size + 1]), size as isize);
    expect_bytes(actual, expected);
    assert_eq!(syscall(READ, &[fd, actual.0, 1]), -EAGAIN);
}

/// `ReadFaultSemantics.PipeFaultPreservesCurrentLogicalBuffer`.
fn pipe_fault_preserves_current_logical_buffer(m: &mut User) {
    let mapping = FaultMapping::new();
    let payload = filled(m, 128, 0x71);
    for vectored in [false, true] {
        let pipe = Pipe::new(m, 0);
        assert_eq!(pipe.write(payload.0, 128), 128);
        assert_eq!(
            read_variant(m, pipe.fds[0], mapping.end_minus(64), 128, vectored),
            -EFAULT,
            "vectored {vectored}"
        );
        expect_remaining(m, pipe.fds[0], &[(0x71, 128)]);
    }
}

/// `ReadFaultSemantics.PipeInitialFaultDoesNotConsumeData`.
fn pipe_initial_fault_does_not_consume_data(m: &mut User) {
    let mapping = FaultMapping::new();
    let payload = filled(m, 128, 0x36);
    for vectored in [false, true] {
        let pipe = Pipe::new(m, 0);
        assert_eq!(pipe.write(payload.0, 128), 128);
        assert_eq!(
            read_variant(m, pipe.fds[0], mapping.end_minus(0), 128, vectored),
            -EFAULT
        );
        expect_remaining(m, pipe.fds[0], &[(0x36, 128)]);
    }
}

/// `ReadFaultSemantics.PipePartialFaultCommitsCompletedBuffers`.
fn pipe_partial_fault_commits_completed_buffers(m: &mut User) {
    let mapping = FaultMapping::new();
    let payload = filled(m, PAGE * 2, 0x52);
    for vectored in [false, true] {
        let pipe = Pipe::new(m, 0);
        assert_eq!(pipe.write(payload.0, PAGE * 2), (PAGE * 2) as isize);
        assert_eq!(
            read_variant(m, pipe.fds[0], mapping.bytes.0, PAGE * 2, vectored),
            PAGE as isize
        );
        expect_bytes(mapping.bytes, &[(0x52, PAGE)]);
        expect_remaining(m, pipe.fds[0], &[(0x52, PAGE)]);
    }
}

/// `ReadFaultSemantics.PipeMergedWritesKeepOneCommitBoundary`.
fn pipe_merged_writes_keep_one_commit_boundary(m: &mut User) {
    let mapping = FaultMapping::new();
    let pipe = Pipe::new(m, 0);
    let payload = filled(m, 128, 0x49);
    assert_eq!(pipe.write(payload.0, 64), 64);
    assert_eq!(pipe.write(payload.0 + 64, 64), 64);
    assert_eq!(
        read_variant(m, pipe.fds[0], mapping.end_minus(64), 128, true),
        -EFAULT
    );
    expect_remaining(m, pipe.fds[0], &[(0x49, 128)]);
}

/// `ReadFaultSemantics.TeePreventsTailMergeAndPreservesSource`.
fn tee_prevents_tail_merge_and_preserves_source(m: &mut User) {
    let mapping = FaultMapping::new();
    let source = Pipe::new(m, 0);
    let destination = Pipe::new(m, 0);
    let payload = filled(m, 128, 0x6b);
    let tail = filled(m, 64, 0x91);
    assert_eq!(source.write(payload.0, 128), 128);
    assert_eq!(
        syscall(
            TEE,
            &[source.fds[0], destination.fds[1], 128, SPLICE_F_NONBLOCK]
        ),
        128
    );
    assert_eq!(destination.write(tail.0, 64), 64);
    // tee's copied buffer is nonmergeable. Its complete 128 bytes can commit
    // before copying the independently written tail faults.
    assert_eq!(
        syscall(READ, &[destination.fds[0], mapping.end_minus(128), 192]),
        128
    );
    expect_bytes(mapping.bytes.at(PAGE - 128), &[(0x6b, 128)]);
    expect_remaining(m, destination.fds[0], &[(0x91, 64)]);
    expect_remaining(m, source.fds[0], &[(0x6b, 128)]);
}

/// `ReadFaultSemantics.PipeSplicePreservesWholeAndPartialTransferBoundaries`.
fn pipe_splice_preserves_whole_and_partial_transfer_boundaries(m: &mut User) {
    let mapping = FaultMapping::new();
    for partial in [false, true] {
        let source = Pipe::new(m, 0);
        let destination = Pipe::new(m, 0);
        let payload = filled(m, 128, 0x2d);
        let tail = filled(m, 64, 0x84);
        assert_eq!(source.write(payload.0, 128), 128);
        let transferred = if partial { 64 } else { 128 };
        assert_eq!(
            syscall(
                SPLICE,
                &[
                    source.fds[0],
                    0,
                    destination.fds[1],
                    0,
                    transferred,
                    SPLICE_F_NONBLOCK,
                ]
            ),
            transferred as isize
        );
        assert_eq!(destination.write(tail.0, 64), 64);
        // Resize may change byte-ring placement, never the logical buffers.
        assert!(
            syscall(FCNTL, &[destination.fds[0], F_SETPIPE_SZ, PAGE * 2]) >= (PAGE * 2) as isize
        );
        let result = syscall(
            READ,
            &[
                destination.fds[0],
                mapping.end_minus(transferred),
                transferred + 64,
            ],
        );
        if partial {
            // Partial transfer clears CAN_MERGE, leaving two commit units.
            assert_eq!(result, transferred as isize);
            expect_remaining(m, destination.fds[0], &[(0x84, 64)]);
            expect_remaining(m, source.fds[0], &[(0x2d, 64)]);
        } else {
            // Whole transfer retains CAN_MERGE, so the appended bytes fault
            // inside the same unit and none of that unit is consumed.
            assert_eq!(result, -EFAULT);
            expect_remaining(m, destination.fds[0], &[(0x2d, 128), (0x84, 64)]);
        }
    }
}

/// `ReadFaultSemantics.PacketPipeShortReadDiscardsOnlyCurrentPacketTail`.
fn packet_pipe_short_read_discards_only_current_packet_tail(m: &mut User) {
    let first = filled(m, 128, 0x2b);
    let second = filled(m, 128, 0x7d);
    for vectored in [false, true] {
        let pipe = Pipe::new(m, O_DIRECT);
        assert_eq!(pipe.write(first.0, 128), 128);
        assert_eq!(pipe.write(second.0, 128), 128);
        let output = filled(m, 64, 0);
        assert_eq!(read_variant(m, pipe.fds[0], output.0, 64, vectored), 64);
        expect_bytes(output, &[(0x2b, 64)]);
        expect_remaining(m, pipe.fds[0], &[(0x7d, 128)]);
    }
}

/// `ReadFaultSemantics.PacketPipeCopyFaultPreservesCurrentPacket`.
fn packet_pipe_copy_fault_preserves_current_packet(m: &mut User) {
    let mapping = FaultMapping::new();
    let payload = filled(m, 128, 0x35);
    for vectored in [false, true] {
        let pipe = Pipe::new(m, O_DIRECT);
        assert_eq!(pipe.write(payload.0, 128), 128);
        assert_eq!(
            read_variant(m, pipe.fds[0], mapping.end_minus(64), 128, vectored),
            -EFAULT
        );
        expect_remaining(m, pipe.fds[0], &[(0x35, 128)]);
    }
}

/// `ReadFaultSemantics.PipePartiallyReadSlotStaysFullUntilBufferIsConsumed`.
fn pipe_partially_read_slot_stays_full(m: &mut User) {
    let _mapping = FaultMapping::new();
    let pipe = Pipe::new(m, 0);
    let [read_end, write_end] = pipe.fds;
    assert_eq!(
        syscall(FCNTL, &[read_end, F_SETPIPE_SZ, PAGE * 2]),
        (PAGE * 2) as isize
    );
    let payload = filled(m, PAGE * 2, 0x2a);
    assert_eq!(pipe.write(payload.0, PAGE * 2), (PAGE * 2) as isize);
    let output = filled(m, PAGE, 0);
    assert_eq!(syscall(READ, &[read_end, output.0, 100]), 100);
    // `pollfd`: the descriptor, then `events` and `revents`.
    let writable = m.room::<u8>(8);
    writable.field::<i32>(0).store(write_end as i32);
    writable.field::<i16>(4).store(POLLOUT);
    writable.field::<i16>(6).store(0);
    assert_eq!(syscall(POLL, &[writable.0, 1, 0]), 0);
    let byte = m.value(0x33u8);
    assert_eq!(pipe.write(byte.0, 1), -EAGAIN);
    assert_eq!(
        syscall(READ, &[read_end, output.0, PAGE - 100]),
        (PAGE - 100) as isize
    );
    assert_eq!(syscall(POLL, &[writable.0, 1, 0]), 1);
    assert_ne!(writable.field::<i16>(6).load() & POLLOUT, 0);
    assert_eq!(pipe.write(byte.0, 1), 1);
    expect_remaining(m, read_end, &[(0x2a, PAGE), (0x33, 1)]);
}

/// `ReadFaultSemantics.PipeBufferProvenanceIsIndependentOfByteRingPosition`.
fn pipe_buffer_provenance_is_independent_of_byte_ring_position(m: &mut User) {
    let mapping = FaultMapping::new();
    let pipe = Pipe::new(m, 0);
    assert_eq!(
        syscall(FCNTL, &[pipe.fds[0], F_SETPIPE_SZ, PAGE]),
        PAGE as isize
    );
    let old = filled(m, 100, 0x18);
    assert_eq!(pipe.write(old.0, 100), 100);
    assert_eq!(syscall(READ, &[pipe.fds[0], old.0, 100]), 100);
    let payload = filled(m, PAGE, 0x63);
    assert_eq!(pipe.write(payload.0, PAGE), PAGE as isize);
    // A new full logical buffer starts at offset zero despite the byte ring
    // being positioned 100 bytes into its allocation by the previous I/O.
    assert_eq!(
        syscall(READ, &[pipe.fds[0], mapping.bytes.0 + 100, PAGE]),
        -EFAULT
    );
    expect_remaining(m, pipe.fds[0], &[(0x63, PAGE)]);
}

/// An eventfd with the counter 7.
fn eventfd() -> usize {
    let fd = syscall(EVENTFD2, &[7, NONBLOCK_CLOEXEC]);
    assert!(fd >= 0);
    fd as usize
}

/// `ReadFaultSemantics.EventfdFaultConsumesWholeCounter`.
fn eventfd_fault_consumes_whole_counter(m: &mut User) {
    let mapping = FaultMapping::new();
    for vectored in [false, true] {
        let fd = eventfd();
        assert_eq!(
            read_variant(m, fd, mapping.end_minus(4), 8, vectored),
            -EFAULT
        );
        let remaining = m.value(0u64);
        assert_eq!(syscall(READ, &[fd, remaining.0, 8]), -EAGAIN);
        assert_eq!(syscall(CLOSE, &[fd]), 0);
    }
}

/// `Pty`: `openpty` as the C library makes it, and the two descriptors, which
/// are closed when it goes out of scope.
struct Pty {
    master: usize,
    slave: usize,
}

impl Pty {
    fn new(m: &mut User) -> Self {
        let path = m.str("/dev/ptmx");
        let master = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDWR]);
        assert!(master >= 0, "open of /dev/ptmx: {master}");
        let master = master as usize;
        let number = m.value(0u32);
        assert_eq!(syscall(IOCTL, &[master, TIOCGPTN, number.0]), 0);
        let unlock = m.value(0i32);
        assert_eq!(syscall(IOCTL, &[master, TIOCSPTLCK, unlock.0]), 0);
        let slave = syscall(IOCTL, &[master, TIOCGPTPEER, O_RDWR | O_NOCTTY]);
        assert!(slave >= 0, "TIOCGPTPEER: {slave}");
        Pty {
            master,
            slave: slave as usize,
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        syscall(CLOSE, &[self.master]);
        syscall(CLOSE, &[self.slave]);
    }
}

/// `tcgetattr`, `cfmakeraw`, `VMIN` 1 and `VTIME` 0, and `tcsetattr(TCSANOW)`,
/// which reads the settings before and after it sets them.
fn make_raw(m: &mut User, fd: usize) {
    let attributes = m.room::<u8>(TERMIOS_SIZE);
    assert_eq!(syscall(IOCTL, &[fd, TCGETS, attributes.0]), 0);
    let change = |offset: usize, clear: u32, set: u32| {
        let flags = attributes.field::<u32>(offset);
        flags.store(flags.load() & !clear | set);
    };
    change(C_IFLAG, RAW_IFLAG, 0);
    change(C_OFLAG, OPOST, 0);
    change(C_LFLAG, RAW_LFLAG, 0);
    change(C_CFLAG, CSIZE | PARENB, CS8);
    attributes.at(C_CC + VMIN).store(1);
    attributes.at(C_CC + VTIME).store(0);

    let current = m.room::<u8>(TERMIOS_SIZE);
    assert_eq!(syscall(IOCTL, &[fd, TCGETS, current.0]), 0);
    assert_eq!(syscall(IOCTL, &[fd, TCSETS, attributes.0]), 0);
    assert_eq!(syscall(IOCTL, &[fd, TCGETS, current.0]), 0);
}

/// `ReadFaultSemantics.TtyReadvReturnsAvailablePrefixWithoutWaitingOnNextIovec`.
fn tty_readv_returns_available_prefix(m: &mut User) {
    let mapping = FaultMapping::new();
    let pty = Pty::new(m);
    make_raw(m, pty.slave);
    let payload = m.bytes(&[0x41, 0x42, 0x43, 0x44]);
    assert_eq!(syscall(WRITE, &[pty.master, payload.0, 4]), 4);
    // `pollfd`: the descriptor, then `events` and `revents`.
    let readable = m.room::<u8>(8);
    readable.field::<i32>(0).store(pty.slave as i32);
    readable.field::<i16>(4).store(POLLIN);
    readable.field::<i16>(6).store(0);
    assert_eq!(syscall(POLL, &[readable.0, 1, 2000]), 1);
    let output = filled(m, 4, 0);
    let iovs = m.value::<[Iovec; 2]>([[output.0, 4], [mapping.bytes.0 + PAGE, 4]]);
    let act = m.room::<[usize; 4]>(1);
    let previous = m.value([0usize; 4]);
    let timeout = handler(|_| TTY_ALARM_FIRED.store(1));
    // No SA_RESTART: a regression must finish and fail, rather than hang CI.
    assert_eq!(sigaction(SIGALRM, act, timeout, 0, 0, previous.0), 0);
    TTY_ALARM_FIRED.store(0);
    syscall(ALARM, &[2]);
    let result = syscall(READV, &[pty.slave, iovs.0, 2]);
    syscall(ALARM, &[0]);
    let [old_handler, old_flags, _, old_mask] = previous.load();
    assert_eq!(
        sigaction(SIGALRM, act, old_handler, old_flags, old_mask, 0),
        0
    );
    assert_eq!(result, 4);
    assert_eq!(
        TTY_ALARM_FIRED.load(),
        0,
        "readv waited for the empty second iovec"
    );
    assert!(output.holds(&[0x41, 0x42, 0x43, 0x44]));
}

/// `ReadFaultSemantics.EventfdReadvUsesAggregateLength`.
fn eventfd_readv_uses_aggregate_length(m: &mut User) {
    let fd = eventfd();
    let output = m.value(0u64);
    let iovs = m.value::<[Iovec; 2]>([[output.0, 4], [output.0 + 4, 4]]);
    assert_eq!(syscall(READV, &[fd, iovs.0, 2]), 8);
    assert_eq!(output.load(), 7);
    assert_eq!(syscall(READ, &[fd, output.0, 8]), -EAGAIN);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// The fixture `SignalFaultSemantics`: `SIGUSR1` blocked, and a signalfd of
/// it. `TearDown` is its `Drop`.
struct SignalFixture {
    fd: usize,
    /// Where `TearDown` reads the signals that are left.
    record: UPtr<u8>,
    old_mask: UPtr<u64>,
}

impl SignalFixture {
    /// `SetUp`.
    fn new(m: &mut User) -> Self {
        let mask = m.value(1u64 << (SIGUSR1 - 1));
        let old_mask = m.value(0u64);
        assert_eq!(
            syscall(
                RT_SIGPROCMASK,
                &[SIG_BLOCK, mask.0, old_mask.0, SIGSET_SIZE]
            ),
            0
        );
        let fd = syscall(
            SIGNALFD4,
            &[usize::MAX, mask.0, SIGSET_SIZE, NONBLOCK_CLOEXEC],
        );
        assert!(fd >= 0);
        SignalFixture {
            fd: fd as usize,
            record: m.room::<u8>(SIGINFO_SIZE),
            old_mask,
        }
    }
}

impl Drop for SignalFixture {
    /// `TearDown`.
    fn drop(&mut self) {
        while syscall(READ, &[self.fd, self.record.0, SIGINFO_SIZE]) == SIGINFO_SIZE as isize {}
        syscall(CLOSE, &[self.fd]);
        syscall(
            RT_SIGPROCMASK,
            &[SIG_SETMASK, self.old_mask.0, 0, SIGSET_SIZE],
        );
    }
}

/// `SignalFaultSemantics.CopyFaultConsumesSignalWithoutReturningPartialRecord`.
fn copy_fault_consumes_signal(m: &mut User) {
    let fixture = SignalFixture::new(m);
    let mapping = FaultMapping::new();
    let me = syscall(GETPID, &[]) as usize;
    assert_eq!(syscall(KILL, &[me, SIGUSR1]), 0);
    assert_eq!(
        syscall(READ, &[fixture.fd, mapping.end_minus(64), SIGINFO_SIZE]),
        -EFAULT
    );
    let record = filled(m, SIGINFO_SIZE, 0);
    assert_eq!(
        syscall(READ, &[fixture.fd, record.0, SIGINFO_SIZE]),
        -EAGAIN
    );
}

pub fn main() {
    User::fixed(GLOBALS, 0x1000);
    let mut m = User::new(0x40000);
    pipe_fault_preserves_current_logical_buffer(&mut m);
    pipe_initial_fault_does_not_consume_data(&mut m);
    pipe_partial_fault_commits_completed_buffers(&mut m);
    pipe_merged_writes_keep_one_commit_boundary(&mut m);
    tee_prevents_tail_merge_and_preserves_source(&mut m);
    pipe_splice_preserves_whole_and_partial_transfer_boundaries(&mut m);
    packet_pipe_short_read_discards_only_current_packet_tail(&mut m);
    packet_pipe_copy_fault_preserves_current_packet(&mut m);
    pipe_partially_read_slot_stays_full(&mut m);
    pipe_buffer_provenance_is_independent_of_byte_ring_position(&mut m);
    eventfd_fault_consumes_whole_counter(&mut m);
    tty_readv_returns_available_prefix(&mut m);
    eventfd_readv_uses_aggregate_length(&mut m);
    copy_fault_consumes_signal(&mut m);
    exit_group(0)
}
