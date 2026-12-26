//! DragonOS, `socket_receive_admission.cc`: a receive on a netlink or a packet
//! socket is admitted or refused before anything looks at the payload. The
//! non-blocking mode is a property of the open file description, so a `dup` of
//! the socket sees `F_SETFL` and `FIONBIO` alike, and a socket that was made
//! with `SOCK_NONBLOCK` can be cleared. A flag that the protocol does not admit
//! fails with `EINVAL`, even with `MSG_ERRQUEUE` set, while the error queue
//! itself never waits, not even on a blocking socket, and leaves the ordinary
//! queue and its timeout alone. A refused receive does not consume the frame
//! that is queued, and `recvmmsg` refuses a bad iovec before it asks the
//! protocol.
//! From `socket_receive_admission.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const POLL: usize = 7;
const IOCTL: usize = 16;
const READV: usize = 19;
const DUP: usize = 32;
const SOCKET: usize = 41;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const RECVMSG: usize = 47;
const BIND: usize = 49;
const SETSOCKOPT: usize = 54;
const FCNTL: usize = 72;
const CLOCK_GETTIME: usize = 228;
const RECVMMSG: usize = 299;

/// `CLOCK_MONOTONIC`, which `std::chrono::steady_clock` reads.
const CLOCK_MONOTONIC: usize = 1;

/// The bounds of the elapsed times, in nanoseconds.
const MS_60: i64 = 60_000_000;
const MS_500: i64 = 500_000_000;
const SECONDS_3: i64 = 3_000_000_000;

// Errors.
const EAGAIN: isize = 11;
const EFAULT: isize = 14;
const EINVAL: isize = 22;

// Address families, socket types and socket options.
const AF_UNIX: usize = 1;
const AF_NETLINK: usize = 16;
const AF_PACKET: usize = 17;
const SOCK_DGRAM: usize = 2;
const SOCK_RAW: usize = 3;
const SOCK_NONBLOCK: usize = 0x800;
const SOCK_CLOEXEC: usize = 0x80000;
const SOL_SOCKET: usize = 1;
const SO_RCVTIMEO_OLD: usize = 20;

// Netlink protocols.
const NETLINK_ROUTE: usize = 0;
const NETLINK_NETFILTER: usize = 12;
const NETLINK_KOBJECT_UEVENT: usize = 15;

// `fcntl` and `ioctl`.
const F_GETFL: usize = 3;
const F_SETFL: usize = 4;
const O_NONBLOCK: isize = 0x800;
const FIONBIO: usize = 0x5421;
const SIOCGIFINDEX: usize = 0x8933;

// Messages.
const MSG_OOB: usize = 0x1;
const MSG_PEEK: usize = 0x2;
const MSG_DONTROUTE: usize = 0x4;
const MSG_CTRUNC: usize = 0x8;
const MSG_TRUNC: usize = 0x20;
const MSG_DONTWAIT: usize = 0x40;
const MSG_EOR: usize = 0x80;
const MSG_WAITALL: usize = 0x100;
const MSG_CONFIRM: usize = 0x800;
const MSG_ERRQUEUE: usize = 0x2000;
const MSG_NOSIGNAL: usize = 0x4000;
const MSG_MORE: usize = 0x8000;
const MSG_WAITFORONE: usize = 0x10000;
const MSG_CMSG_CLOEXEC: usize = 0x4000_0000;
const POLLIN: i16 = 0x1;

/// `kProtocol`: the EtherType of the frames of the test.
const PROTOCOL: u16 = 0x88ba;
/// `Frame`: 60 bytes.
const FRAME_SIZE: usize = 60;

/// `struct sockaddr_nl`: `nl_family` at 0, `nl_pid` at 4, `nl_groups` at 8, 12
/// bytes.
const NL_FAMILY: usize = 0;
const SOCKADDR_NL_SIZE: usize = 12;

/// `struct sockaddr_ll`: `sll_family` at 0, `sll_protocol` at 2, `sll_ifindex`
/// at 4, 20 bytes.
const SLL_FAMILY: usize = 0;
const SLL_PROTOCOL: usize = 2;
const SLL_IFINDEX: usize = 4;
const SOCKADDR_LL_SIZE: usize = 20;

/// `struct ifreq`: `ifr_name` at 0, `ifr_ifindex` at 16, 40 bytes.
const IFREQ_IFINDEX: usize = 16;
const IFREQ_SIZE: usize = 40;

/// `struct iovec`: `iov_base` at 0, `iov_len` at 8, 16 bytes.
const IOV_BASE: usize = 0;
const IOV_LEN: usize = 8;
const IOVEC_SIZE: usize = 16;

/// `struct msghdr`: `msg_name` at 0, `msg_namelen` at 8, `msg_iov` at 16,
/// `msg_iovlen` at 24, `msg_control` at 32, `msg_controllen` at 40,
/// `msg_flags` at 48, 56 bytes.
const MH_IOV: usize = 16;
const MH_IOVLEN: usize = 24;
const MSGHDR_SIZE: usize = 56;

/// `struct mmsghdr`: `msg_hdr` at 0, `msg_len` at 56, 64 bytes.
const MM_LEN: usize = 56;
const MMSGHDR_SIZE: usize = 64;

/// `struct timeval` and `struct timespec`: `tv_sec` at 0, `tv_usec` or
/// `tv_nsec` at 8, 16 bytes.
const TV_SEC: usize = 0;
const TV_USEC: usize = 8;
const TV_NSEC: usize = 8;
const TIMEVAL_SIZE: usize = 16;
const TIMESPEC_SIZE: usize = 16;

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6, 8 bytes.
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;
const POLLFD_SIZE: usize = 8;

/// `Family`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Route,
    Netfilter,
    Uevent,
    PacketRaw,
    PacketDgram,
}

/// `Entry`: the four ways in which the test receives.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Read,
    Readv,
    Recv,
    Recvmsg,
}

const FAMILIES: [Family; 5] = [
    Family::Route,
    Family::Netfilter,
    Family::Uevent,
    Family::PacketRaw,
    Family::PacketDgram,
];
const ENTRIES: [Entry; 4] = [Entry::Read, Entry::Readv, Entry::Recv, Entry::Recvmsg];
const PACKET_FAMILIES: [Family; 2] = [Family::PacketRaw, Family::PacketDgram];
const PACKET_ENTRIES: [Entry; 2] = [Entry::Recv, Entry::Recvmsg];

/// `Clock::now()`, in nanoseconds.
fn now_ns(m: &mut User) -> i64 {
    let spec = m.value([0i64; 2]);
    assert_eq!(syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, spec.0]), 0);
    let [seconds, nanoseconds] = spec.load();
    seconds * 1_000_000_000 + nanoseconds
}

/// `IsPacket(family)`.
fn is_packet(family: Family) -> bool {
    family == Family::PacketRaw || family == Family::PacketDgram
}

/// `Open(fd, family, flags, receive_packets)`: the socket of `family`, with the
/// address that the C binds; a negative value when it could not be made.
fn open(m: &mut User, family: Family, flags: usize, receive_packets: bool) -> isize {
    let kind = if family == Family::PacketDgram {
        SOCK_DGRAM
    } else {
        SOCK_RAW
    };
    let protocol = match family {
        Family::Route => NETLINK_ROUTE,
        Family::Netfilter => NETLINK_NETFILTER,
        Family::Uevent => NETLINK_KOBJECT_UEVENT,
        Family::PacketRaw | Family::PacketDgram => {
            if receive_packets {
                PROTOCOL.to_be() as usize
            } else {
                0
            }
        }
    };
    let domain = if is_packet(family) {
        AF_PACKET
    } else {
        AF_NETLINK
    };
    let fd = syscall(SOCKET, &[domain, kind | flags, protocol]);
    if fd < 0 {
        return fd;
    }
    if is_packet(family) {
        if !receive_packets {
            return fd;
        }
        let address = m.room::<u8>(SOCKADDR_LL_SIZE);
        address.field::<u16>(SLL_FAMILY).store(AF_PACKET as u16);
        address.field::<u16>(SLL_PROTOCOL).store(PROTOCOL.to_be());
        let index = if_nametoindex(m, b"lo");
        address.field::<i32>(SLL_IFINDEX).store(index);
        if index <= 0 {
            return -1;
        }
        let bound = syscall(BIND, &[fd as usize, address.0, SOCKADDR_LL_SIZE]);
        if bound != 0 {
            return bound;
        }
        return fd;
    }
    let address = m.room::<u8>(SOCKADDR_NL_SIZE);
    address.field::<u16>(NL_FAMILY).store(AF_NETLINK as u16);
    let bound = syscall(BIND, &[fd as usize, address.0, SOCKADDR_NL_SIZE]);
    if bound != 0 {
        return bound;
    }
    fd
}

/// `if_nametoindex(name)`, as the C library makes it: a socket, `SIOCGIFINDEX`
/// on a `struct ifreq` that holds `name`, and `close`; 0 when it fails.
fn if_nametoindex(m: &mut User, name: &[u8]) -> i32 {
    let fd = syscall(SOCKET, &[AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0]);
    if fd < 0 {
        return 0;
    }
    let request = m.room::<u8>(IFREQ_SIZE);
    request.put(name);
    let index = if syscall(IOCTL, &[fd as usize, SIOCGIFINDEX, request.0]) == 0 {
        request.field::<i32>(IFREQ_IFINDEX).load()
    } else {
        0
    };
    syscall(CLOSE, &[fd as usize]);
    index
}

/// `Timeout(fd, microseconds)`: `SO_RCVTIMEO_OLD` of `microseconds`.
fn timeout(m: &mut User, fd: isize, microseconds: i64) -> isize {
    let value = m.room::<u8>(TIMEVAL_SIZE);
    value.field::<i64>(TV_SEC).store(microseconds / 1_000_000);
    value.field::<i64>(TV_USEC).store(microseconds % 1_000_000);
    syscall(
        SETSOCKOPT,
        &[
            fd as usize,
            SOL_SOCKET,
            SO_RCVTIMEO_OLD,
            value.0,
            TIMEVAL_SIZE,
        ],
    )
}

/// `Receive(fd, entry, flags, buffer, size)`: one of the four receives of the
/// test, into `buffer` when there is one and into 32 zeroed bytes otherwise.
fn receive(
    m: &mut User,
    fd: isize,
    entry: Entry,
    flags: usize,
    buffer: Option<UPtr<u8>>,
    size: usize,
) -> isize {
    let buffer = match buffer {
        Some(buffer) => buffer,
        None => m.room::<u8>(32),
    };
    match entry {
        Entry::Read => syscall(READ, &[fd as usize, buffer.0, size]),
        Entry::Readv => {
            let iov = m.room::<u8>(IOVEC_SIZE);
            iov.field::<usize>(IOV_BASE).store(buffer.0);
            iov.field::<usize>(IOV_LEN).store(size);
            syscall(READV, &[fd as usize, iov.0, 1])
        }
        Entry::Recv => syscall(RECVFROM, &[fd as usize, buffer.0, size, flags, 0, 0]),
        Entry::Recvmsg => {
            let iov = m.room::<u8>(IOVEC_SIZE);
            iov.field::<usize>(IOV_BASE).store(buffer.0);
            iov.field::<usize>(IOV_LEN).store(size);
            let message = m.room::<u8>(MSGHDR_SIZE);
            message.field::<usize>(MH_IOV).store(iov.0);
            message.field::<usize>(MH_IOVLEN).store(1);
            syscall(RECVMSG, &[fd as usize, message.0, flags])
        }
    }
}

/// `ExpectEmpty(fd, entry, nonblocking, flags)`: the receive fails with `EAGAIN`,
/// long before the timeout of 1 s when it must not block, and only after the
/// timeout of 120 ms otherwise.
fn expect_empty(m: &mut User, fd: isize, entry: Entry, nonblocking: bool, flags: usize) {
    assert_eq!(
        timeout(m, fd, if nonblocking { 1_000_000 } else { 120_000 }),
        0,
        "SO_RCVTIMEO failed"
    );
    let start = now_ns(m);
    let result = receive(m, fd, entry, flags, None, 32);
    let elapsed = now_ns(m) - start;
    assert_eq!(result, -EAGAIN);
    if nonblocking {
        assert!(elapsed < MS_500, "elapsed: {elapsed} ns");
    } else {
        assert!(elapsed >= MS_60, "elapsed: {elapsed} ns");
        assert!(elapsed < SECONDS_3, "elapsed: {elapsed} ns");
    }
}

/// `QueueFrame(receiver, output)`: a raw packet socket sends the frame at
/// `output` to `lo`, and `receiver` then has it to read.
fn queue_frame(m: &mut User, receiver: isize, frame: UPtr<u8>) -> bool {
    let sender = open(m, Family::PacketRaw, 0, false);
    if sender < 0 {
        return false;
    }
    // `Frame frame{}`, `memset(frame.data(), 0xff, 6)` and the header.
    for i in 0..6 {
        frame.at(i).store(0xff);
    }
    frame.at(6).store(0x02);
    frame.at(11).store(0x01);
    frame.at(12).store((PROTOCOL >> 8) as u8);
    frame.at(13).store(PROTOCOL as u8);
    for i in 14..FRAME_SIZE {
        frame.at(i).store(i as u8);
    }
    let destination = m.room::<u8>(SOCKADDR_LL_SIZE);
    destination.field::<u16>(SLL_FAMILY).store(AF_PACKET as u16);
    destination
        .field::<u16>(SLL_PROTOCOL)
        .store(PROTOCOL.to_be());
    let index = if_nametoindex(m, b"lo");
    destination.field::<i32>(SLL_IFINDEX).store(index);
    if index <= 0
        || syscall(
            SENDTO,
            &[
                sender as usize,
                frame.0,
                FRAME_SIZE,
                0,
                destination.0,
                SOCKADDR_LL_SIZE,
            ],
        ) != FRAME_SIZE as isize
    {
        return false;
    }
    // `pollfd ready{receiver, POLLIN, 0}`.
    let ready = m.room::<u8>(POLLFD_SIZE);
    ready.field::<i32>(POLLFD_FD).store(receiver as i32);
    ready.field::<i16>(POLLFD_EVENTS).store(POLLIN);
    if syscall(POLL, &[ready.0, 1, 1000]) != 1
        || ready.field::<i16>(POLLFD_REVENTS).load() & POLLIN == 0
    {
        return false;
    }
    // `~Fd sender`.
    syscall(CLOSE, &[sender as usize]);
    true
}

/// `SocketReceiveMode.RuntimeFcntlAndIoctlSynchronizeSharedDescription`.
fn runtime_fcntl_and_ioctl_synchronize_shared_description(
    m: &mut User,
    family: Family,
    entry: Entry,
) {
    for use_ioctl in [false, true] {
        let original = open(m, family, 0, false);
        assert!(
            original >= 0,
            "socket of the family failed: errno={}",
            -original
        );
        let alias = syscall(DUP, &[original as usize]);
        assert!(alias >= 0, "dup failed: errno={}", -alias);
        let initial_flags = syscall(FCNTL, &[original as usize, F_GETFL, 0]);
        assert!(
            initial_flags >= 0,
            "F_GETFL failed: errno={}",
            -initial_flags
        );
        assert_eq!(initial_flags & O_NONBLOCK, 0);
        if use_ioctl {
            let enabled = m.value(1i32);
            assert_eq!(
                syscall(IOCTL, &[alias as usize, FIONBIO, enabled.0]),
                0,
                "FIONBIO failed"
            );
        } else {
            assert_eq!(
                syscall(
                    FCNTL,
                    &[
                        alias as usize,
                        F_SETFL,
                        initial_flags as usize | O_NONBLOCK as usize
                    ]
                ),
                0,
                "F_SETFL failed"
            );
        }
        assert_ne!(
            syscall(FCNTL, &[original as usize, F_GETFL, 0]) & O_NONBLOCK,
            0
        );
        expect_empty(m, original, entry, true, 0);
        if use_ioctl {
            let disabled = m.value(0i32);
            assert_eq!(
                syscall(IOCTL, &[original as usize, FIONBIO, disabled.0]),
                0,
                "FIONBIO failed"
            );
        } else {
            assert_eq!(
                syscall(FCNTL, &[original as usize, F_SETFL, initial_flags as usize]),
                0,
                "F_SETFL failed"
            );
        }
        assert_eq!(
            syscall(FCNTL, &[alias as usize, F_GETFL, 0]) & O_NONBLOCK,
            0
        );
        expect_empty(m, alias, entry, false, 0);
        // `~Fd alias`, then `~Fd original`.
        syscall(CLOSE, &[alias as usize]);
        syscall(CLOSE, &[original as usize]);
    }
}

/// `SocketReceiveMode.CreationModeCanBeClearedAndDoesNotLeakAcrossSockets`.
fn creation_mode_can_be_cleared_and_does_not_leak_across_sockets(
    m: &mut User,
    family: Family,
    entry: Entry,
) {
    let nonblocking = open(m, family, SOCK_NONBLOCK, false);
    assert!(
        nonblocking >= 0,
        "socket(SOCK_NONBLOCK) failed: errno={}",
        -nonblocking
    );
    let blocking = open(m, family, 0, false);
    assert!(
        blocking >= 0,
        "socket(blocking) failed: errno={}",
        -blocking
    );
    assert_ne!(
        syscall(FCNTL, &[nonblocking as usize, F_GETFL, 0]) & O_NONBLOCK,
        0
    );
    assert_eq!(
        syscall(FCNTL, &[blocking as usize, F_GETFL, 0]) & O_NONBLOCK,
        0
    );
    expect_empty(m, nonblocking, entry, true, 0);
    expect_empty(m, blocking, entry, false, 0);
    let disabled = m.value(0i32);
    assert_eq!(
        syscall(IOCTL, &[nonblocking as usize, FIONBIO, disabled.0]),
        0,
        "FIONBIO failed"
    );
    assert_eq!(
        syscall(FCNTL, &[nonblocking as usize, F_GETFL, 0]) & O_NONBLOCK,
        0
    );
    expect_empty(m, nonblocking, entry, false, 0);
    // `~Fd blocking`, then `~Fd nonblocking`.
    syscall(CLOSE, &[blocking as usize]);
    syscall(CLOSE, &[nonblocking as usize]);
}

/// `PacketReceiveAdmission.UnsupportedFlagsPrecedeErrorQueueAndOrdinaryQueue`.
fn unsupported_flags_precede_error_queue_and_ordinary_queue(
    m: &mut User,
    family: Family,
    entry: Entry,
) {
    let socket = open(m, family, 0, false);
    assert!(
        socket >= 0,
        "socket of the family failed: errno={}",
        -socket
    );
    assert_eq!(timeout(m, socket, 1_000_000), 0, "SO_RCVTIMEO failed");
    let buffer = m.room::<u8>(32);
    for unsupported in [
        MSG_OOB,
        MSG_WAITALL,
        MSG_DONTROUTE,
        MSG_CTRUNC,
        MSG_EOR,
        MSG_CONFIRM,
        MSG_NOSIGNAL,
        MSG_MORE,
        MSG_CMSG_CLOEXEC,
        MSG_WAITFORONE,
        0x0100_0000,
        0x1000_0000,
    ] {
        for queue in [0, MSG_ERRQUEUE] {
            let start = now_ns(m);
            assert_eq!(
                receive(m, socket, entry, unsupported | queue, Some(buffer), 32),
                -EINVAL
            );
            assert!(now_ns(m) - start < MS_500);
        }
    }
    // `~Fd socket`.
    syscall(CLOSE, &[socket as usize]);
}

/// `PacketReceiveAdmission.EmptyErrorQueueNeverWaitsEvenOnBlockingSocket`.
fn empty_error_queue_never_waits_even_on_blocking_socket(
    m: &mut User,
    family: Family,
    entry: Entry,
) {
    let socket = open(m, family, 0, false);
    assert!(
        socket >= 0,
        "socket of the family failed: errno={}",
        -socket
    );
    for extra in [
        0,
        MSG_DONTWAIT,
        MSG_PEEK,
        MSG_TRUNC,
        MSG_PEEK | MSG_TRUNC | MSG_DONTWAIT,
    ] {
        expect_empty(m, socket, entry, true, MSG_ERRQUEUE | extra);
    }
    // Normal receive still uses the ordinary queue and the configured timeout.
    expect_empty(m, socket, entry, false, 0);
    // `~Fd socket`.
    syscall(CLOSE, &[socket as usize]);
}

/// `PacketReceiveAdmission.ErrorQueueAndRejectedFlagsDoNotConsumeNormalData`.
fn error_queue_and_rejected_flags_do_not_consume_normal_data(
    m: &mut User,
    family: Family,
    entry: Entry,
) {
    let receiver = open(m, family, 0, true);
    assert!(
        receiver >= 0,
        "socket of the family failed: errno={}",
        -receiver
    );
    assert_eq!(timeout(m, receiver, 1_000_000), 0, "SO_RCVTIMEO failed");
    let frame = m.room::<u8>(FRAME_SIZE);
    assert!(queue_frame(m, receiver, frame), "QueueFrame failed");
    let output = m.room::<u8>(64);
    for flags in [
        MSG_ERRQUEUE,
        MSG_ERRQUEUE | MSG_PEEK,
        MSG_ERRQUEUE | MSG_TRUNC | MSG_DONTWAIT,
        MSG_OOB,
        MSG_OOB | MSG_ERRQUEUE,
        MSG_WAITALL,
    ] {
        for byte in 0..64 {
            output.at(byte).store(0xa5);
        }
        let expected = if flags & (MSG_OOB | MSG_WAITALL) != 0 {
            -EINVAL
        } else {
            -EAGAIN
        };
        assert_eq!(
            receive(m, receiver, entry, flags, Some(output), 64),
            expected
        );
        for byte in 0..64 {
            assert_eq!(output.at(byte).load(), 0xa5);
        }
    }
    let offset = if family == Family::PacketDgram { 14 } else { 0 };
    let length = FRAME_SIZE - offset;
    let received = m.room::<u8>(64);
    assert_eq!(
        receive(
            m,
            receiver,
            entry,
            MSG_PEEK | MSG_DONTWAIT,
            Some(received),
            64
        ),
        length as isize
    );
    for byte in 0..length {
        assert_eq!(received.at(byte).load(), frame.at(offset + byte).load());
    }
    for byte in 0..64 {
        received.at(byte).store(0);
    }
    assert_eq!(
        receive(m, receiver, entry, MSG_DONTWAIT, Some(received), 64),
        length as isize
    );
    for byte in 0..length {
        assert_eq!(received.at(byte).load(), frame.at(offset + byte).load());
    }
    // `~Fd receiver`.
    syscall(CLOSE, &[receiver as usize]);
}

/// `PacketReceiveAdmission.AdmissionPrecedesPayloadAccess`.
fn admission_precedes_payload_access(m: &mut User, family: Family, entry: Entry) {
    let socket = open(m, family, 0, false);
    assert!(
        socket >= 0,
        "socket of the family failed: errno={}",
        -socket
    );
    assert_eq!(timeout(m, socket, 1_000_000), 0, "SO_RCVTIMEO failed");
    for flags in [
        MSG_ERRQUEUE,
        MSG_OOB,
        MSG_OOB | MSG_ERRQUEUE,
        0x0100_0000,
        0x1000_0000 | MSG_ERRQUEUE,
    ] {
        let iov = m.room::<u8>(IOVEC_SIZE);
        iov.field::<usize>(IOV_BASE).store(0);
        iov.field::<usize>(IOV_LEN).store(1);
        let message = m.room::<u8>(MSGHDR_SIZE);
        message.field::<usize>(MH_IOV).store(iov.0);
        message.field::<usize>(MH_IOVLEN).store(1);
        let expected = if flags == MSG_ERRQUEUE {
            -EAGAIN
        } else {
            -EINVAL
        };
        let result = if entry == Entry::Recv {
            syscall(RECVFROM, &[socket as usize, 0, 1, flags, 0, 0])
        } else {
            syscall(RECVMSG, &[socket as usize, message.0, flags])
        };
        assert_eq!(result, expected);
    }
    // `~Fd socket`.
    syscall(CLOSE, &[socket as usize]);
}

/// `PacketBatchAdmission.WaitForOneBelongsToBatchAndDoesNotReachProtocol`.
fn wait_for_one_belongs_to_batch_and_does_not_reach_protocol(m: &mut User, family: Family) {
    let receiver = open(m, family, 0, true);
    assert!(
        receiver >= 0,
        "socket of the family failed: errno={}",
        -receiver
    );
    assert_eq!(timeout(m, receiver, 1_000_000), 0, "SO_RCVTIMEO failed");
    let frame = m.room::<u8>(FRAME_SIZE);
    assert!(queue_frame(m, receiver, frame), "QueueFrame failed");
    // Loopback can provide outgoing and incoming copies. Three slots leave an
    // empty suffix, whose receive must use DONTWAIT after the first record.
    let output = m.room::<u8>(3 * 64);
    let iov = m.room::<u8>(3 * IOVEC_SIZE);
    let messages = m.room::<u8>(3 * MMSGHDR_SIZE);
    for i in 0..3 {
        iov.field::<usize>(i * IOVEC_SIZE + IOV_BASE)
            .store(output.0 + i * 64);
        iov.field::<usize>(i * IOVEC_SIZE + IOV_LEN).store(64);
        messages
            .field::<usize>(i * MMSGHDR_SIZE + MH_IOV)
            .store(iov.0 + i * IOVEC_SIZE);
        messages
            .field::<usize>(i * MMSGHDR_SIZE + MH_IOVLEN)
            .store(1);
    }
    let start = now_ns(m);
    let count = syscall(
        RECVMMSG,
        &[receiver as usize, messages.0, 3, MSG_WAITFORONE, 0],
    );
    assert!(count >= 1, "recvmmsg failed: errno={}", -count);
    assert!(count < 3, "recvmmsg filled every slot");
    assert!(now_ns(m) - start < MS_500);
    let offset = if family == Family::PacketDgram { 14 } else { 0 };
    for i in 0..count as usize {
        assert_eq!(
            messages.field::<u32>(i * MMSGHDR_SIZE + MM_LEN).load() as usize,
            FRAME_SIZE - offset
        );
        for byte in 0..FRAME_SIZE - offset {
            assert_eq!(
                output.at(i * 64 + byte).load(),
                frame.at(offset + byte).load()
            );
        }
    }
    // `~Fd receiver`.
    syscall(CLOSE, &[receiver as usize]);
}

/// `PacketBatchAdmission.AdmissionBypassesOrdinaryReadabilityTimeout`.
fn admission_bypasses_ordinary_readability_timeout(m: &mut User, family: Family) {
    let socket = open(m, family, 0, false);
    assert!(
        socket >= 0,
        "socket of the family failed: errno={}",
        -socket
    );
    assert_eq!(timeout(m, socket, 1_000_000), 0, "SO_RCVTIMEO failed");
    for flags in [
        MSG_ERRQUEUE,
        MSG_ERRQUEUE | MSG_WAITFORONE,
        MSG_OOB,
        MSG_OOB | MSG_ERRQUEUE,
        0x0100_0000,
    ] {
        let output = m.room::<u8>(32);
        let iov = m.room::<u8>(IOVEC_SIZE);
        iov.field::<usize>(IOV_BASE).store(output.0);
        iov.field::<usize>(IOV_LEN).store(32);
        let message = m.room::<u8>(MMSGHDR_SIZE);
        message.field::<usize>(MH_IOV).store(iov.0);
        message.field::<usize>(MH_IOVLEN).store(1);
        let wait = m.room::<u8>(TIMESPEC_SIZE);
        wait.field::<i64>(TV_SEC).store(1);
        wait.field::<i64>(TV_NSEC).store(0);
        let expected = if flags & !MSG_WAITFORONE == MSG_ERRQUEUE {
            -EAGAIN
        } else {
            -EINVAL
        };
        let start = now_ns(m);
        assert_eq!(
            syscall(RECVMMSG, &[socket as usize, message.0, 1, flags, wait.0]),
            expected
        );
        assert!(now_ns(m) - start < MS_500);
    }
    // `~Fd socket`.
    syscall(CLOSE, &[socket as usize]);
}

/// `PacketBatchAdmission.InvalidIovStillPrecedesProtocolAdmission`.
fn invalid_iov_still_precedes_protocol_admission(m: &mut User, family: Family) {
    let socket = open(m, family, 0, false);
    assert!(
        socket >= 0,
        "socket of the family failed: errno={}",
        -socket
    );
    for flags in [MSG_ERRQUEUE, MSG_OOB] {
        let message = m.room::<u8>(MMSGHDR_SIZE);
        message.field::<usize>(MH_IOV).store(1);
        message.field::<usize>(MH_IOVLEN).store(1);
        let wait = m.room::<u8>(TIMESPEC_SIZE);
        wait.field::<i64>(TV_SEC).store(1);
        wait.field::<i64>(TV_NSEC).store(0);
        assert_eq!(
            syscall(RECVMMSG, &[socket as usize, message.0, 1, flags, wait.0]),
            -EFAULT
        );
    }
    // `~Fd socket`.
    syscall(CLOSE, &[socket as usize]);
}

pub fn main() {
    let mut m = User::new(0x2_0000);
    // `INSTANTIATE_TEST_SUITE_P(AllReceiveOwners, SocketReceiveMode, ..)`: the
    // first test with every parameter, then the second.
    for family in FAMILIES {
        for entry in ENTRIES {
            runtime_fcntl_and_ioctl_synchronize_shared_description(&mut m, family, entry);
        }
    }
    for family in FAMILIES {
        for entry in ENTRIES {
            creation_mode_can_be_cleared_and_does_not_leak_across_sockets(&mut m, family, entry);
        }
    }
    // `INSTANTIATE_TEST_SUITE_P(PacketKindsAndReceiveEntries, ..)`.
    for family in PACKET_FAMILIES {
        for entry in PACKET_ENTRIES {
            unsupported_flags_precede_error_queue_and_ordinary_queue(&mut m, family, entry);
        }
    }
    for family in PACKET_FAMILIES {
        for entry in PACKET_ENTRIES {
            empty_error_queue_never_waits_even_on_blocking_socket(&mut m, family, entry);
        }
    }
    for family in PACKET_FAMILIES {
        for entry in PACKET_ENTRIES {
            error_queue_and_rejected_flags_do_not_consume_normal_data(&mut m, family, entry);
        }
    }
    for family in PACKET_FAMILIES {
        for entry in PACKET_ENTRIES {
            admission_precedes_payload_access(&mut m, family, entry);
        }
    }
    // `INSTANTIATE_TEST_SUITE_P(PacketKinds, PacketBatchAdmission, ..)`.
    for family in PACKET_FAMILIES {
        wait_for_one_belongs_to_batch_and_does_not_reach_protocol(&mut m, family);
    }
    for family in PACKET_FAMILIES {
        admission_bypasses_ordinary_readability_timeout(&mut m, family);
    }
    for family in PACKET_FAMILIES {
        invalid_iov_still_precedes_protocol_admission(&mut m, family);
    }
    exit_group(0)
}
