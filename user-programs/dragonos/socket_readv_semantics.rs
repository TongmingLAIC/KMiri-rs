//! DragonOS, `socket_readv_semantics.cc`: what a receive into several buffers
//! takes from a socket when one of them faults. A stream keeps the data that was
//! not copied, a record or a datagram is consumed unless it was only peeked at;
//! a short read does not touch a later buffer; an empty socket is reported
//! before a bad buffer; two threads that read one TCP stream see every byte
//! once; and `MSG_WAITALL` fills every buffer.
//! From `socket_readv_semantics.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MUNMAP: usize = 11;
const READV: usize = 19;
const SCHED_YIELD: usize = 24;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const ACCEPT: usize = 43;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const RECVMSG: usize = 47;
const SHUTDOWN: usize = 48;
const BIND: usize = 49;
const LISTEN: usize = 50;
const GETSOCKNAME: usize = 51;
const SOCKETPAIR: usize = 53;
const SETSOCKOPT: usize = 54;
const GETSOCKOPT: usize = 55;
const UNAME: usize = 63;
const FCNTL: usize = 72;
const CLOCK_NANOSLEEP: usize = 230;
const PREADV2: usize = 327;

// The flags and constants of the calls.
const AF_UNIX: usize = 1;
const AF_INET: u8 = 2;
const SOCK_STREAM: usize = 1;
const SOCK_DGRAM: usize = 2;
const SOCK_SEQPACKET: usize = 5;
const SOCK_NONBLOCK: usize = 0x800;
const SOL_SOCKET: usize = 1;
const SO_RCVBUF: usize = 8;
const MSG_PEEK: usize = 2;
const MSG_DONTWAIT: usize = 0x40;
const MSG_WAITALL: usize = 0x100;
const SHUT_WR: usize = 1;
const F_SETFL: usize = 4;
const O_NONBLOCK: usize = 0x800;
const PROT_NONE: usize = 0;
const MAP_PRIVATE: usize = 2;
const MAP_ANONYMOUS: usize = 0x20;
const CLOCK_REALTIME: usize = 0;

// The errors that the test expects.
const EAGAIN: isize = 11;
const EFAULT: isize = 14;

const PAGE_SIZE: usize = 4096;
/// `struct sockaddr_in`.
const ADDRESS_SIZE: usize = 16;
/// `struct utsname`: six fields of 65 bytes, of which `release` is the third.
const UTSNAME_SIZE: usize = 390;
const RELEASE: usize = 130;
const FIELD_SIZE: usize = 65;

/// The bytes that the two threads read.
const STREAM_LEN: usize = 251;
/// Room for what one of them reads, more than there is to read.
const RECEIVED_CAP: usize = 512;

/// The block of the test that moves the cursor of a receive ring.
const BLOCK: usize = 1024;

const PAYLOAD: &[u8; 8] = b"abcdefgh";

/// `IsDragonOS`.
fn is_dragonos(mut m: User) -> bool {
    let name = m.room::<u8>(UTSNAME_SIZE);
    if syscall(UNAME, &[name.0]) != 0 {
        return false;
    }
    let mut release = [0u8; FIELD_SIZE];
    name.at(RELEASE).get(&mut release);
    let len = release.iter().position(|&c| c == 0).unwrap_or(FIELD_SIZE);
    release[..len].windows(8).any(|w| w == b"dragonos")
}

fn socket(kind: usize) -> usize {
    let fd = syscall(SOCKET, &[AF_INET as usize, kind, 0]);
    assert!(fd >= 0, "socket: {}", -fd);
    fd as usize
}

/// `127.0.0.1`, port 0.
fn loopback(m: &mut User) -> UPtr<[u8; ADDRESS_SIZE]> {
    let mut address = [0u8; ADDRESS_SIZE];
    address[0] = AF_INET;
    address[4..8].copy_from_slice(&[127, 0, 0, 1]);
    m.value(address)
}

/// Binds `fd` to a port of the loopback address and returns the address that
/// it got.
fn bind_loopback(m: &mut User, fd: usize, listening: bool) -> UPtr<[u8; ADDRESS_SIZE]> {
    let address = loopback(m);
    assert_eq!(syscall(BIND, &[fd, address.0, ADDRESS_SIZE]), 0);
    if listening {
        assert_eq!(syscall(LISTEN, &[fd, 1]), 0);
    }
    let address_len = m.value(ADDRESS_SIZE as u32);
    assert_eq!(syscall(GETSOCKNAME, &[fd, address.0, address_len.0]), 0);
    address
}

/// `CreateTcpPair`.
fn create_tcp_pair(m: &mut User) -> [usize; 2] {
    let listener = socket(SOCK_STREAM);
    let address = bind_loopback(m, listener, true);
    let client = socket(SOCK_STREAM);
    assert_eq!(syscall(CONNECT, &[client, address.0, ADDRESS_SIZE]), 0);
    let server = syscall(ACCEPT, &[listener, 0, 0]);
    assert!(server >= 0, "accept: {}", -server);
    syscall(CLOSE, &[listener]);
    [client, server as usize]
}

/// `CreateUdpPair`.
fn create_udp_pair(m: &mut User) -> [usize; 2] {
    let server = socket(SOCK_DGRAM);
    let address = bind_loopback(m, server, false);
    let client = socket(SOCK_DGRAM);
    assert_eq!(syscall(CONNECT, &[client, address.0, ADDRESS_SIZE]), 0);
    [client, server]
}

fn socket_pair(m: &mut User, kind: usize) -> [usize; 2] {
    let sockets = m.value([-1i32; 2]);
    assert_eq!(syscall(SOCKETPAIR, &[AF_UNIX, kind, 0, sockets.0]), 0);
    sockets.load().map(|fd| fd as usize)
}

fn close_pair(sockets: [usize; 2]) {
    syscall(CLOSE, &[sockets[0]]);
    syscall(CLOSE, &[sockets[1]]);
}

fn write_all_at_once(m: &mut User, fd: usize, bytes: &[u8]) {
    let data = m.bytes(bytes);
    assert_eq!(
        syscall(WRITE, &[fd, data.0, bytes.len()]),
        bytes.len() as isize
    );
}

/// A page that no access is allowed to.
fn inaccessible_page() -> usize {
    let flags = MAP_PRIVATE | MAP_ANONYMOUS;
    ok(syscall(
        MMAP,
        &[0, PAGE_SIZE, PROT_NONE, flags, usize::MAX, 0],
    ))
}

fn unmap(page: usize) {
    assert_eq!(syscall(MUNMAP, &[page, PAGE_SIZE]), 0);
}

fn set_nonblocking(fd: usize) {
    assert!(syscall(FCNTL, &[fd, F_SETFL, O_NONBLOCK]) >= 0);
}

/// Two buffers: four bytes of memory, and four bytes of `page`.
fn faulting_iovecs(m: &mut User, page: usize) -> (UPtr<u8>, UPtr<[usize; 4]>) {
    let first = m.bytes(&[0; 4]);
    let iovs = m.value([first.0, 4, page, 4]);
    (first, iovs)
}

/// A `struct msghdr` with these buffers and nothing else.
fn message(m: &mut User, iovs: usize, count: usize) -> UPtr<[usize; 7]> {
    m.value([0, 0, iovs, count, 0, 0, 0])
}

/// `read` of the eight bytes of the payload, which must all be there.
fn expect_payload(m: &mut User, fd: usize) {
    let remaining = m.bytes(&[0; 8]);
    assert_eq!(syscall(READ, &[fd, remaining.0, 8]), 8);
    assert!(remaining.holds(PAYLOAD));
}

/// A non-blocking `read` of one byte, which must find nothing.
fn expect_nothing_to_read(m: &mut User, fd: usize) {
    let byte = m.value(0u8);
    assert_eq!(syscall(READ, &[fd, byte.0, 1]), -EAGAIN);
}

/// `FaultingLaterIovecPreservesUnreadData`.
fn faulting_later_iovec_preserves_unread_data(mut m: User) {
    let sockets = socket_pair(&mut m, SOCK_STREAM);
    write_all_at_once(&mut m, sockets[0], PAYLOAD);
    let inaccessible = inaccessible_page();
    let (_, iovs) = faulting_iovecs(&mut m, inaccessible);
    assert_eq!(syscall(READV, &[sockets[1], iovs.0, 2]), -EFAULT);

    set_nonblocking(sockets[1]);
    expect_payload(&mut m, sockets[1]);

    unmap(inaccessible);
    close_pair(sockets);
}

/// `Preadv2CurrentOffsetFaultPreservesStream`.
fn preadv2_current_offset_fault_preserves_stream(mut m: User) {
    let sockets = socket_pair(&mut m, SOCK_STREAM);
    write_all_at_once(&mut m, sockets[0], PAYLOAD);
    let inaccessible = inaccessible_page();
    let iov = m.value([inaccessible, PAYLOAD.len()]);
    // The offset -1, in its two halves: the current one.
    let current = usize::MAX;
    assert_eq!(
        syscall(PREADV2, &[sockets[1], iov.0, 1, current, current, 0]),
        -EFAULT
    );

    set_nonblocking(sockets[1]);
    expect_payload(&mut m, sockets[1]);

    unmap(inaccessible);
    close_pair(sockets);
}

/// `ShortReadDoesNotTouchFaultingLaterIovec`.
fn short_read_does_not_touch_faulting_later_iovec(mut m: User) {
    let sockets = socket_pair(&mut m, SOCK_STREAM);
    write_all_at_once(&mut m, sockets[0], b"abcd");
    let inaccessible = inaccessible_page();
    let (first, iovs) = faulting_iovecs(&mut m, inaccessible);
    assert_eq!(syscall(READV, &[sockets[1], iovs.0, 2]), 4);
    assert!(first.holds(b"abcd"));

    set_nonblocking(sockets[1]);
    expect_nothing_to_read(&mut m, sockets[1]);

    unmap(inaccessible);
    close_pair(sockets);
}

/// `EmptySocketResultPrecedesDestinationFault`.
fn empty_socket_result_precedes_destination_fault(mut m: User) {
    let sockets = socket_pair(&mut m, SOCK_STREAM | SOCK_NONBLOCK);
    let invalid = m.value([0usize, 4]);
    assert_eq!(syscall(READV, &[sockets[1], invalid.0, 1]), -EAGAIN);

    syscall(CLOSE, &[sockets[0]]);
    assert_eq!(syscall(READV, &[sockets[1], invalid.0, 1]), 0);
    syscall(CLOSE, &[sockets[1]]);
}

/// `TcpFaultDoesNotConsumeFailedChunk`.
fn tcp_fault_does_not_consume_failed_chunk(mut m: User) {
    let sockets = create_tcp_pair(&mut m);
    write_all_at_once(&mut m, sockets[0], PAYLOAD);
    let inaccessible = inaccessible_page();
    let (_, iovs) = faulting_iovecs(&mut m, inaccessible);
    assert_eq!(syscall(READV, &[sockets[1], iovs.0, 2]), -EFAULT);

    expect_payload(&mut m, sockets[1]);

    unmap(inaccessible);
    close_pair(sockets);
}

/// `getsockopt(SO_RCVBUF)`, which must fill in an `int`.
fn receive_buffer(m: &mut User, fd: usize) -> i32 {
    let value = m.value(0i32);
    let len = m.value(4u32);
    assert_eq!(
        syscall(GETSOCKOPT, &[fd, SOL_SOCKET, SO_RCVBUF, value.0, len.0]),
        0
    );
    assert_eq!(len.load(), 4);
    value.load()
}

fn set_receive_buffer(m: &mut User, fd: usize, size: i32) {
    let value = m.value(size);
    assert_eq!(
        syscall(SETSOCKOPT, &[fd, SOL_SOCKET, SO_RCVBUF, value.0, 4]),
        0
    );
}

/// `TcpWrappedRxFaultReturnsCommittedPrefix`, a test of the receive ring of
/// DragonOS alone, which is skipped elsewhere.
fn tcp_wrapped_rx_fault_returns_committed_prefix(mut m: User) {
    if !is_dragonos(m) {
        skip("this is not DragonOS with its smoltcp receive ring");
        return;
    }

    let sockets = create_tcp_pair(&mut m);

    // A fresh TCP receive ring starts at its reported buffer size. Force an
    // actual growth: `SO_RCVBUF` doubles this request, and the prepared
    // replacement has exactly the resulting capacity. A later logical shrink
    // retains that physical ring, so use the grown capacity for its cursor.
    let initial = receive_buffer(&mut m, sockets[1]);
    assert!(initial > 0);
    set_receive_buffer(&mut m, sockets[1], initial);
    let physical = receive_buffer(&mut m, sockets[1]);
    assert!(physical > initial);

    set_receive_buffer(&mut m, sockets[1], 0);
    let logical = receive_buffer(&mut m, sockets[1]);
    assert!(logical > 8);
    assert!(logical < physical);

    let cursor_advance = m.bytes(&[b'x'; BLOCK]);
    let drained = m.bytes(&[0; BLOCK]);
    let mut left = physical as usize - 4;
    while left != 0 {
        let chunk = left.min(BLOCK).min(logical as usize / 2);
        let mut written = 0;
        while written != chunk {
            let size = syscall(
                WRITE,
                &[sockets[0], cursor_advance.at(written).0, chunk - written],
            );
            assert!(size > 0, "write: {}", -size);
            written += size as usize;
        }
        let mut received = 0;
        while received != chunk {
            let size = syscall(
                READ,
                &[sockets[1], drained.at(received).0, chunk - received],
            );
            assert!(size > 0, "read: {}", -size);
            received += size as usize;
        }
        let mut bytes = [0u8; BLOCK];
        drained.get(&mut bytes[..chunk]);
        assert!(bytes[..chunk].iter().all(|&byte| byte == b'x'));
        left -= chunk;
    }

    write_all_at_once(&mut m, sockets[0], PAYLOAD);

    let inaccessible = inaccessible_page();
    let (first, iovs) = faulting_iovecs(&mut m, inaccessible);
    assert_eq!(syscall(READV, &[sockets[1], iovs.0, 2]), 4);
    assert!(first.holds(b"abcd"));

    let remaining = m.bytes(&[0; 4]);
    assert_eq!(syscall(READ, &[sockets[1], remaining.0, 4]), 4);
    assert!(remaining.holds(b"efgh"));

    unmap(inaccessible);
    close_pair(sockets);
}

/// What one reader of `ConcurrentTcpReadvDoesNotDuplicateStreamData` uses, in
/// user memory.
#[derive(Clone, Copy)]
struct Reader {
    byte: UPtr<u8>,
    iov: UPtr<[usize; 2]>,
    received: UPtr<u8>,
    len: UPtr<usize>,
}

impl Reader {
    fn new(m: &mut User) -> Self {
        Reader {
            byte: m.room(1),
            iov: m.room(1),
            received: m.room(RECEIVED_CAP),
            len: m.value(0),
        }
    }

    /// Reads a byte at a time until the stream ends.
    fn run(self, fd: usize) {
        let mut len = 0;
        loop {
            self.byte.store(0);
            self.iov.store([self.byte.0, 1]);
            let size = syscall(READV, &[fd, self.iov.0, 1]);
            if size == 0 {
                break;
            }
            assert_eq!(size, 1);
            assert!(len < RECEIVED_CAP, "more bytes than were sent");
            self.received.at(len).store(self.byte.load());
            len += 1;
            syscall(SCHED_YIELD, &[]);
        }
        self.len.store(len);
    }
}

/// `ConcurrentTcpReadvDoesNotDuplicateStreamData`.
fn concurrent_tcp_readv_does_not_duplicate_stream_data(mut m: User) {
    let sockets = create_tcp_pair(&mut m);

    let mut payload = [0u8; STREAM_LEN];
    for (i, byte) in payload.iter_mut().enumerate() {
        *byte = i as u8;
    }
    write_all_at_once(&mut m, sockets[0], &payload);
    assert_eq!(syscall(SHUTDOWN, &[sockets[0], SHUT_WR]), 0);

    let first = Reader::new(&mut m);
    let second = Reader::new(&mut m);
    let fd = sockets[1];
    let [first_reader, second_reader] = [first, second].map(|reader| {
        spawn(move || {
            reader.run(fd);
        })
    });
    first_reader.join();
    second_reader.join();

    let first_len = first.len.load();
    let len = first_len + second.len.load();
    assert_eq!(len, STREAM_LEN);
    let mut received = [0u8; STREAM_LEN];
    first.received.get(&mut received[..first_len]);
    second.received.get(&mut received[first_len..]);
    received.sort_unstable();
    assert_eq!(received, payload);

    close_pair(sockets);
}

/// `ExpectRecvmsgFaultPreservesStream`.
fn expect_recvmsg_fault_preserves_stream(m: &mut User, sockets: [usize; 2]) {
    write_all_at_once(m, sockets[0], PAYLOAD);
    let inaccessible = inaccessible_page();
    let (_, iovs) = faulting_iovecs(m, inaccessible);
    let msg = message(m, iovs.0, 2);
    assert_eq!(syscall(RECVMSG, &[sockets[1], msg.0, 0]), -EFAULT);

    set_nonblocking(sockets[1]);
    expect_payload(m, sockets[1]);

    unmap(inaccessible);
    close_pair(sockets);
}

/// `TcpRecvmsgFaultDoesNotConsumeFailedChunk`.
fn tcp_recvmsg_fault_does_not_consume_failed_chunk(mut m: User) {
    let sockets = create_tcp_pair(&mut m);
    expect_recvmsg_fault_preserves_stream(&mut m, sockets);
}

/// `UnixStreamRecvmsgFaultDoesNotConsumeFailedChunk`.
fn unix_stream_recvmsg_fault_does_not_consume_failed_chunk(mut m: User) {
    let sockets = socket_pair(&mut m, SOCK_STREAM);
    expect_recvmsg_fault_preserves_stream(&mut m, sockets);
}

/// `TcpRecvmsgWaitAllFillsAllIovecs`.
fn tcp_recvmsg_wait_all_fills_all_iovecs(mut m: User) {
    let sockets = create_tcp_pair(&mut m);

    write_all_at_once(&mut m, sockets[0], b"abcd");
    let late = m.bytes(b"efgh");
    // 20 ms.
    let delay = m.value([0i64, 20_000_000]);
    let fd = sockets[0];
    let sender = spawn(move || {
        syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, delay.0, delay.0]);
        assert_eq!(syscall(WRITE, &[fd, late.0, 4]), 4);
    });

    let first = m.bytes(&[0; 4]);
    let second = m.bytes(&[0; 4]);
    let iovs = m.value([first.0, 4, second.0, 4]);
    let msg = message(&mut m, iovs.0, 2);
    assert_eq!(syscall(RECVMSG, &[sockets[1], msg.0, MSG_WAITALL]), 8);
    assert!(first.holds(b"abcd"));
    assert!(second.holds(b"efgh"));

    sender.join();
    close_pair(sockets);
}

/// `UnixSeqpacketFaultConsumesRecord`.
fn unix_seqpacket_fault_consumes_record(mut m: User) {
    for use_recvmsg in [false, true] {
        let sockets = socket_pair(&mut m, SOCK_SEQPACKET);
        write_all_at_once(&mut m, sockets[0], PAYLOAD);
        let inaccessible = inaccessible_page();
        let (_, iovs) = faulting_iovecs(&mut m, inaccessible);
        let result = if use_recvmsg {
            let msg = message(&mut m, iovs.0, 2);
            syscall(RECVMSG, &[sockets[1], msg.0, 0])
        } else {
            syscall(READV, &[sockets[1], iovs.0, 2])
        };
        assert_eq!(result, -EFAULT, "recvmsg: {use_recvmsg}");

        set_nonblocking(sockets[1]);
        expect_nothing_to_read(&mut m, sockets[1]);

        unmap(inaccessible);
        close_pair(sockets);
    }
}

/// `ExpectDatagramRecvmsgFaultSemantics`.
fn expect_datagram_recvmsg_fault_semantics(m: &mut User, sockets: [usize; 2]) {
    let inaccessible = inaccessible_page();
    let payload = m.bytes(PAYLOAD);

    for peek in [false, true] {
        assert_eq!(syscall(SENDTO, &[sockets[0], payload.0, 8, 0, 0, 0]), 8);

        let (_, iovs) = faulting_iovecs(m, inaccessible);
        let msg = message(m, iovs.0, 2);
        let flags = if peek { MSG_PEEK } else { 0 };
        assert_eq!(syscall(RECVMSG, &[sockets[1], msg.0, flags]), -EFAULT);

        let received = m.bytes(&[0; 8]);
        if peek {
            assert_eq!(syscall(RECVFROM, &[sockets[1], received.0, 8, 0, 0, 0]), 8);
            assert!(received.holds(PAYLOAD));
        } else {
            assert_eq!(
                syscall(RECVFROM, &[sockets[1], received.0, 8, MSG_DONTWAIT, 0, 0]),
                -EAGAIN
            );
        }
    }

    unmap(inaccessible);
    close_pair(sockets);
}

/// `UdpRecvmsgFaultHonorsDatagramConsumption`.
fn udp_recvmsg_fault_honors_datagram_consumption(mut m: User) {
    let sockets = create_udp_pair(&mut m);
    expect_datagram_recvmsg_fault_semantics(&mut m, sockets);
}

/// `UnixDatagramRecvmsgFaultHonorsDatagramConsumption`.
fn unix_datagram_recvmsg_fault_honors_datagram_consumption(mut m: User) {
    let sockets = socket_pair(&mut m, SOCK_DGRAM);
    expect_datagram_recvmsg_fault_semantics(&mut m, sockets);
}

pub fn main() {
    // Every test works in a copy of the allocator, so they reuse its memory.
    let m = User::new(0x8000);
    faulting_later_iovec_preserves_unread_data(m);
    preadv2_current_offset_fault_preserves_stream(m);
    short_read_does_not_touch_faulting_later_iovec(m);
    empty_socket_result_precedes_destination_fault(m);
    tcp_fault_does_not_consume_failed_chunk(m);
    tcp_wrapped_rx_fault_returns_committed_prefix(m);
    concurrent_tcp_readv_does_not_duplicate_stream_data(m);
    tcp_recvmsg_fault_does_not_consume_failed_chunk(m);
    unix_stream_recvmsg_fault_does_not_consume_failed_chunk(m);
    tcp_recvmsg_wait_all_fills_all_iovecs(m);
    unix_seqpacket_fault_consumes_record(m);
    udp_recvmsg_fault_honors_datagram_consumption(m);
    unix_datagram_recvmsg_fault_honors_datagram_consumption(m);
    exit_group(0)
}
