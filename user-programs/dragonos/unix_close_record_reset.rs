//! DragonOS, `unix_close_record_reset.cc`: closing the receiving end of a Unix
//! socket that still has unread records leaves one pending error on the other
//! end. `poll` reports `POLLERR` unless the queue is empty or holds nothing but
//! one empty record, `SO_ERROR` and a `recv` both consume that one
//! `ECONNRESET`, and after it EOF is stable: `recv` keeps returning 0 and
//! `SO_ERROR` stays 0. The cases cover a `socketpair` and a bound listener,
//! `SOCK_SEQPACKET` and `SOCK_STREAM`, records of length 0 and 1, an
//! `SCM_RIGHTS` record, a consumed head, and both ways of observing the error.
//! From `unix_close_record_reset.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const POLL: usize = 7;
const GETPID: usize = 39;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const ACCEPT: usize = 43;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const SENDMSG: usize = 46;
const BIND: usize = 49;
const LISTEN: usize = 50;
const SOCKETPAIR: usize = 53;
const GETSOCKOPT: usize = 55;
const PIPE2: usize = 293;

// Errors.
const ECONNRESET: i32 = 104;

// Address families, socket types, and socket options.
const AF_UNIX: usize = 1;
const SOCK_STREAM: usize = 1;
const SOCK_SEQPACKET: usize = 5;
const SOL_SOCKET: usize = 1;
const SO_ERROR: usize = 4;
const SCM_RIGHTS: usize = 1;

// The flags of `send` and of `recv`, and the events of `poll`.
const MSG_DONTWAIT: usize = 0x40;
const MSG_NOSIGNAL: usize = 0x4000;
const POLLIN: u16 = 0x001;
const POLLERR: u16 = 0x008;

/// `struct sockaddr_un`: `sun_family` at 0 and `sun_path` at 2; 110 bytes.
const SOCKADDR_UN: usize = 110;
const SUN_FAMILY: usize = 0;
const SUN_PATH: usize = 2;
/// `sizeof(sun_path)`.
const SUN_PATH_SIZE: usize = 108;

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6; 8 bytes.
const POLLFD_SIZE: usize = 8;
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;

/// `struct iovec`: `iov_base` at 0, `iov_len` at 8; 16 bytes.
const IOVEC_SIZE: usize = 16;
const IOV_BASE: usize = 0;
const IOV_LEN: usize = 8;

/// `struct msghdr`: `msg_name` at 0, `msg_namelen` at 8, `msg_iov` at 16,
/// `msg_iovlen` at 24, `msg_control` at 32, `msg_controllen` at 40 and
/// `msg_flags` at 48; 56 bytes.
const MSGHDR_SIZE: usize = 56;
const MSG_IOV: usize = 16;
const MSG_IOVLEN: usize = 24;
const MSG_CONTROL: usize = 32;
const MSG_CONTROLLEN: usize = 40;

/// `struct cmsghdr`: `cmsg_len` at 0, `cmsg_level` at 8, `cmsg_type` at 12;
/// 16 bytes.
const CMSHDR_SIZE: usize = 16;
const CMSG_LEN: usize = 0;
const CMSG_LEVEL: usize = 8;
const CMSG_TYPE: usize = 12;
const CMSG_DATA: usize = 16;

/// `CMSG_LEN(sizeof(int))`: the header and the descriptor.
const CMSG_LEN_INT: usize = CMSHDR_SIZE + 4;
/// `CMSG_SPACE(sizeof(int))`: that length, rounded up to a word.
const CMSG_SPACE_INT: usize = 24;

/// `struct CloseCase`: the lengths of the records that the test sends, and how
/// it observes the error. `Cases()` uses at most two records.
#[derive(Clone, Copy)]
struct CloseCase {
    bound: bool,
    /// The lengths, the first `count` of them.
    records: [usize; 2],
    count: usize,
    consume_error: bool,
    first_rights: bool,
    consume_first: bool,
}

/// The number of cases that `Cases()` makes.
const CASE_COUNT: usize = 48;

/// The record lengths of the plain cases, `{}`, `{0}`, `{1}`, `{0, 1}`, `{0, 0}`
/// and `{1, 0}`, each with how many lengths it has.
const PLAIN_RECORDS: [([usize; 2], usize); 6] = [
    ([0, 0], 0),
    ([0, 0], 1),
    ([1, 0], 1),
    ([0, 1], 2),
    ([0, 0], 2),
    ([1, 0], 2),
];

/// The record lengths of the cases with rights and of those with a consumed
/// head: `{0}`, `{0, 0}` and `{0, 1}`.
const RIGHT_RECORDS: [([usize; 2], usize); 3] = [([0, 0], 1), ([0, 0], 2), ([0, 1], 2)];

/// `Cases()`.
fn cases() -> [CloseCase; CASE_COUNT] {
    let mut cases = [CloseCase {
        bound: false,
        records: [0; 2],
        count: 0,
        consume_error: false,
        first_rights: false,
        consume_first: false,
    }; CASE_COUNT];
    let mut next = 0;
    for bound in [false, true] {
        for consume_error in [false, true] {
            for (records, count) in PLAIN_RECORDS {
                cases[next] = CloseCase {
                    bound,
                    records,
                    count,
                    consume_error,
                    first_rights: false,
                    consume_first: false,
                };
                next += 1;
            }
            for (records, count) in RIGHT_RECORDS {
                cases[next] = CloseCase {
                    bound,
                    records,
                    count,
                    consume_error,
                    first_rights: true,
                    consume_first: false,
                };
                next += 1;
                cases[next] = CloseCase {
                    bound,
                    records,
                    count,
                    consume_error,
                    first_rights: false,
                    consume_first: true,
                };
                next += 1;
            }
        }
    }
    assert_eq!(next, CASE_COUNT);
    cases
}

/// `class Connection`: the two ends of the socket and, when it is bound, the
/// listener that made them.
struct Connection {
    /// `int fds_[2]`: `survivor()` is `fds_[0]` and `closing()` is `fds_[1]`.
    fds: [isize; 2],
    /// `int listener_`.
    listener: isize,
}

impl Connection {
    /// `int survivor() const`.
    fn survivor(&self) -> isize {
        self.fds[0]
    }

    /// `int closing() const`.
    fn closing(&self) -> isize {
        self.fds[1]
    }

    /// `int CloseReceiver()`.
    fn close_receiver(&mut self) -> isize {
        let fd = self.fds[1];
        self.fds[1] = -1;
        syscall(CLOSE, &[fd as usize])
    }

    /// `~Connection()`.
    fn close(&mut self) {
        for fd in self.fds {
            if fd >= 0 {
                syscall(CLOSE, &[fd as usize]);
            }
        }
        if self.listener >= 0 {
            syscall(CLOSE, &[self.listener as usize]);
        }
    }
}

/// `Connection::Open`: a `socketpair`, or a listener on an abstract name with
/// the client that connects to it and the socket that `accept` returns. The
/// `return false` of the C is `None`, after `~Connection` closed what it had.
fn open(m: &mut User, bound: bool, kind: usize, serial: &mut u32) -> Option<Connection> {
    let mut connection = Connection {
        fds: [-1, -1],
        listener: -1,
    };
    if !bound {
        // `int fds_[2] = {-1, -1}`.
        let pair = m.value([-1i32, -1i32]);
        if syscall(SOCKETPAIR, &[AF_UNIX, kind, 0, pair.0]) != 0 {
            connection.close();
            return None;
        }
        let [first, second] = pair.load();
        connection.fds = [first as isize, second as isize];
        return Some(connection);
    }

    let listener = syscall(SOCKET, &[AF_UNIX, kind, 0]);
    if listener < 0 {
        return None;
    }
    connection.listener = listener;

    // `sockaddr_un address = {}`, with the abstract name at `sun_path + 1`.
    let address = m.bytes(&[0u8; SOCKADDR_UN]);
    address.field::<u16>(SUN_FAMILY).store(AF_UNIX as u16);
    let pid = syscall(GETPID, &[]) as usize;
    let length = put_text(
        address.at(SUN_PATH + 1),
        format_args!("dunitest-close-record-{pid}-{}", *serial),
    );
    *serial += 1;
    // `length < 0 || static_cast<size_t>(length) >= sizeof(address.sun_path) - 1`.
    if length >= SUN_PATH_SIZE - 1 {
        connection.close();
        return None;
    }
    // `offsetof(sockaddr_un, sun_path) + 1 + length`.
    let address_length = SUN_PATH + 1 + length;

    if syscall(BIND, &[listener as usize, address.0, address_length]) != 0
        || syscall(LISTEN, &[listener as usize, 1]) != 0
    {
        connection.close();
        return None;
    }
    let client = syscall(SOCKET, &[AF_UNIX, kind, 0]);
    if client < 0 {
        connection.close();
        return None;
    }
    connection.fds[0] = client;
    if syscall(CONNECT, &[client as usize, address.0, address_length]) != 0 {
        connection.close();
        return None;
    }
    let accepted = syscall(ACCEPT, &[listener as usize, 0, 0]);
    if accepted < 0 {
        connection.close();
        return None;
    }
    connection.fds[1] = accepted;
    Some(connection)
}

/// `SocketError`: the pending error of `fd`, or -1 when `getsockopt` fails.
fn socket_error(m: &mut User, fd: isize) -> i32 {
    // `int error = -1; socklen_t size = sizeof(error);`.
    let error = m.value(-1i32);
    let size = m.value(4u32);
    if syscall(
        GETSOCKOPT,
        &[fd as usize, SOL_SOCKET, SO_ERROR, error.0, size.0],
    ) != 0
    {
        return -1;
    }
    error.load()
}

/// `UnixCloseRecordReset.QueueTopologyDeterminesOnePendingError`.
fn queue_topology_determines_one_pending_error(m: &mut User, test: &CloseCase, serial: &mut u32) {
    let opened = open(m, test.bound, SOCK_SEQPACKET, serial);
    assert!(opened.is_some(), "Connection::Open failed");
    let mut connection = opened.unwrap();

    // The `"x"` of `send`, and the `char byte = 'x'` of the rights case.
    let payload = m.value(b'x');
    for index in 0..test.count {
        let length = test.records[index];
        if test.first_rights && index == 0 {
            // `int descriptors[2]`.
            let descriptors = m.value([-1i32, -1i32]);
            let piped = syscall(PIPE2, &[descriptors.0, 0]);
            assert_eq!(piped, 0, "pipe failed: errno={}", -piped);
            let [read_end, write_end] = descriptors.load();

            // `alignas(cmsghdr) char control[CMSG_SPACE(sizeof(int))] = {}`.
            let control = m.bytes(&[0u8; CMSG_SPACE_INT]);
            // `iovec vector = {&byte, length}`.
            let vector = m.bytes(&[0u8; IOVEC_SIZE]);
            vector.field::<usize>(IOV_BASE).store(payload.0);
            vector.field::<usize>(IOV_LEN).store(length);
            // `msghdr message = {}`.
            let message = m.bytes(&[0u8; MSGHDR_SIZE]);
            message.field::<usize>(MSG_IOV).store(vector.0);
            message.field::<usize>(MSG_IOVLEN).store(1);
            message.field::<usize>(MSG_CONTROL).store(control.0);
            message.field::<usize>(MSG_CONTROLLEN).store(CMSG_SPACE_INT);

            // `cmsghdr* header = CMSG_FIRSTHDR(&message)`.
            control.field::<usize>(CMSG_LEN).store(CMSG_LEN_INT);
            control.field::<i32>(CMSG_LEVEL).store(SOL_SOCKET as i32);
            control.field::<i32>(CMSG_TYPE).store(SCM_RIGHTS as i32);
            // `memcpy(CMSG_DATA(header), &descriptors[0], sizeof(int))`.
            control.field::<i32>(CMSG_DATA).store(read_end);

            let sent = syscall(
                SENDMSG,
                &[connection.survivor() as usize, message.0, MSG_NOSIGNAL],
            );
            // `const int saved_errno = errno;`.
            let saved_errno = -sent;
            syscall(CLOSE, &[read_end as usize]);
            syscall(CLOSE, &[write_end as usize]);
            assert_eq!(sent, length as isize, "sendmsg failed: errno={saved_errno}");
        } else {
            let sent = syscall(
                SENDTO,
                &[
                    connection.survivor() as usize,
                    payload.0,
                    length,
                    MSG_NOSIGNAL,
                    0,
                    0,
                ],
            );
            assert_eq!(sent, length as isize, "send failed: errno={}", -sent);
        }
    }

    // `std::vector<size_t> unread = test.records`.
    let mut unread = test.records;
    let mut count = test.count;
    if test.consume_first {
        // `char byte = 0`.
        let byte = m.value(0u8);
        let received = syscall(
            RECVFROM,
            &[connection.closing() as usize, byte.0, 1, MSG_DONTWAIT, 0, 0],
        );
        assert_eq!(received, 0, "recv failed: errno={}", -received);
        // `unread.erase(unread.begin())`.
        unread[0] = unread[1];
        count -= 1;
    }
    // `const bool reset = !unread.empty() && (unread.front() != 0 || unread.size() > 1)`.
    let reset = count > 0 && (unread[0] != 0 || count > 1);

    let closed = connection.close_receiver();
    assert_eq!(closed, 0, "close failed: errno={}", -closed);

    // `pollfd state = {connection.survivor(), POLLIN, 0}`.
    let state = m.bytes(&[0u8; POLLFD_SIZE]);
    state
        .field::<i32>(POLLFD_FD)
        .store(connection.survivor() as i32);
    state.field::<u16>(POLLFD_EVENTS).store(POLLIN);
    let polled = syscall(POLL, &[state.0, 1, 0]);
    assert_eq!(polled, 1, "poll failed: errno={}", -polled);
    let in_error = (state.field::<u16>(POLLFD_REVENTS).load() & POLLERR) != 0;
    assert_eq!(reset, in_error);

    // `char byte = 0`.
    let byte = m.value(0u8);
    if test.consume_error {
        assert_eq!(
            socket_error(m, connection.survivor()),
            if reset { ECONNRESET } else { 0 }
        );
        assert_eq!(socket_error(m, connection.survivor()), 0);
    } else if reset {
        // `errno = 0`, then `recv` fails.
        let received = syscall(
            RECVFROM,
            &[
                connection.survivor() as usize,
                byte.0,
                1,
                MSG_DONTWAIT,
                0,
                0,
            ],
        );
        assert_eq!(
            received,
            -(ECONNRESET as isize),
            "recv failed: errno={}",
            -received
        );
    }

    // Either observation consumes the same error: EOF and poll stay stable.
    let received = syscall(
        RECVFROM,
        &[
            connection.survivor() as usize,
            byte.0,
            1,
            MSG_DONTWAIT,
            0,
            0,
        ],
    );
    assert_eq!(received, 0, "recv failed: errno={}", -received);
    let received = syscall(
        RECVFROM,
        &[
            connection.survivor() as usize,
            byte.0,
            1,
            MSG_DONTWAIT,
            0,
            0,
        ],
    );
    assert_eq!(received, 0, "recv failed: errno={}", -received);
    assert_eq!(socket_error(m, connection.survivor()), 0);

    // `state.revents = 0`.
    state.field::<u16>(POLLFD_REVENTS).store(0);
    let polled = syscall(POLL, &[state.0, 1, 0]);
    assert_eq!(polled, 1, "poll failed: errno={}", -polled);
    assert_eq!(state.field::<u16>(POLLFD_REVENTS).load() & POLLERR, 0);

    // `~Connection`.
    connection.close();
}

/// `UnixCloseRecordResetStream.OrdinaryStreamQueueControl`.
fn ordinary_stream_queue_control(m: &mut User, serial: &mut u32) {
    // The `"x"` of `send`.
    let payload = m.value(b'x');
    for bound in [false, true] {
        for unread in [false, true] {
            let opened = open(m, bound, SOCK_STREAM, serial);
            assert!(opened.is_some(), "Connection::Open failed");
            let mut connection = opened.unwrap();

            if unread {
                let sent = syscall(
                    SENDTO,
                    &[
                        connection.survivor() as usize,
                        payload.0,
                        1,
                        MSG_NOSIGNAL,
                        0,
                        0,
                    ],
                );
                assert_eq!(sent, 1, "send failed: errno={}", -sent);
            }
            let closed = connection.close_receiver();
            assert_eq!(closed, 0, "close failed: errno={}", -closed);
            assert_eq!(
                socket_error(m, connection.survivor()),
                if unread { ECONNRESET } else { 0 }
            );
            assert_eq!(socket_error(m, connection.survivor()), 0);

            // `char byte = 0`.
            let byte = m.value(0u8);
            let received = syscall(
                RECVFROM,
                &[
                    connection.survivor() as usize,
                    byte.0,
                    1,
                    MSG_DONTWAIT,
                    0,
                    0,
                ],
            );
            assert_eq!(received, 0, "recv failed: errno={}", -received);

            // `~Connection`.
            connection.close();
        }
    }
}

pub fn main() {
    let mut m = User::new(0x8000);
    // `static unsigned serial` of `Connection::Open`.
    let mut serial = 0u32;
    // gtest runs the test that is not parameterized first.
    ordinary_stream_queue_control(&mut m, &mut serial);
    // `DefaultLinuxConfiguration/UnixCloseRecordReset.QueueTopologyDeterminesOnePendingError`.
    for test in cases() {
        queue_topology_determines_one_pending_error(&mut m, &test, &mut serial);
    }
    exit_group(0)
}
