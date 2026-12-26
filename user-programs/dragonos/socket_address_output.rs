//! DragonOS, `socket_address_output.cc`: the output arguments of the socket
//! calls that write an address. `getsockname` and `getpeername` always ask for
//! an address, so they copy it only as far as the capacity that the caller
//! declares, and a pointer that they cannot read or write is `EFAULT` after
//! the descriptor has been checked; `recvfrom` and `accept` may omit the
//! address, which also omits the length; a negative capacity is `EINVAL`
//! before the address is copied (`recvfrom` has copied the payload by then); and the address is copied before the final
//! length, so an output buffer may overlap its own length. A page mapped at
//! numeric address zero makes a `NULL` output pointer usable, as any other
//! address. From `socket_address_output.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls.
const CLOSE: usize = 3;
const POLL: usize = 7;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const DUP: usize = 32;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const ACCEPT: usize = 43;
const SENDTO: usize = 44;
const RECVFROM: usize = 45;
const SENDMSG: usize = 46;
const RECVMSG: usize = 47;
const SHUTDOWN: usize = 48;
const BIND: usize = 49;
const LISTEN: usize = 50;
const GETSOCKNAME: usize = 51;
const GETPEERNAME: usize = 52;
const SOCKETPAIR: usize = 53;
const ACCEPT4: usize = 288;
const MEMFD_CREATE: usize = 319;
const FTRUNCATE: usize = 77;
const OPENAT: usize = 257;

// Errors.
const EAGAIN: isize = 11;
const EBADF: isize = 9;
const EFAULT: isize = 14;
const EINVAL: isize = 22;
const ENOTSOCK: isize = 88;
const ENOTCONN: isize = 107;

// Address families, socket types and protocols.
const AF_UNIX: usize = 1;
const AF_INET: usize = 2;
const AF_INET6: usize = 10;
const AF_VSOCK: usize = 40;
const SOCK_STREAM: usize = 1;
const SOCK_DGRAM: usize = 2;

// Flags.
const MSG_NOSIGNAL: usize = 0x4000;
const MSG_PEEK: usize = 2;
const MSG_DONTWAIT: usize = 0x40;
const SHUT_WR: usize = 1;
const POLLIN: usize = 1;
const SOCK_NONBLOCK: usize = 0x800;
const SOCK_CLOEXEC: usize = 0x80000;
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_SHARED: usize = 0x01;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;
const MAP_FIXED_NOREPLACE: usize = 0x100000;
const O_RDONLY: usize = 0;
const AT_FDCWD: isize = -100;

// The `int` `-1` that the C library passes zero-extended.
const BAD_FD: isize = u32::MAX as isize;

// Sizes and offsets.
/// `sysconf(_SC_PAGESIZE)`, which the C library has without a system call.
const PAGE_SIZE: usize = 4096;
/// `sizeof(struct sockaddr_storage)`.
const SOCKADDR_STORAGE: usize = 128;
/// `sizeof(struct sockaddr_in)` and `sizeof(struct sockaddr_vm)`.
const SOCKADDR_IN: usize = 16;
/// `sizeof(struct sockaddr_in6)`.
const SOCKADDR_IN6: usize = 28;
const SOCKADDR_VM: usize = 16;
/// `sizeof(sa_family_t)`.
const SA_FAMILY_T: usize = 2;
/// `sizeof(socklen_t)`.
const SOCKLEN_T: usize = 4;
/// `sizeof(struct pollfd)`.
const POLLFD: usize = 8;
/// `sizeof(struct iovec)`.
const IOVEC: usize = 16;
/// `sizeof(struct msghdr)`.
const MSGHDR: usize = 56;
/// `msg_iov` and `msg_iovlen` of `struct msghdr`.
const MSG_IOV: usize = 16;
const MSG_IOVLEN: usize = 24;
/// `INT_MAX` and `INT_MIN` as the `socklen_t` values of the test.
const INT_MAX: u32 = 0x7fff_ffff;
const INT_MIN: u32 = 0x8000_0000;

// `Boundary` of the stream test.
const B_NULL_ADDRESS: usize = 0;
const B_NULL_ADDRESS_BAD_LENGTH: usize = 1;
const B_NULL_ADDRESS_READ_ONLY_LENGTH: usize = 2;
const B_NULL_LENGTH: usize = 3;
const B_BAD_LENGTH: usize = 4;
const B_NEGATIVE_LENGTH: usize = 5;
const B_READ_ONLY_LENGTH: usize = 6;
const B_BAD_ADDRESS: usize = 7;
const B_PROTECTED_ADDRESS: usize = 8;
const B_NORMAL: usize = 9;
const B_ZERO_CAPACITY: usize = 10;
const B_INT_MIN_LENGTH: usize = 11;
const B_INT_MAX_LENGTH: usize = 12;
const B_CROSSING_LENGTH: usize = 13;

// `Receive` of the stream test.
const R_CONSUME: usize = 0;
const R_PEEK: usize = 1;
const R_ZERO: usize = 2;
const R_EMPTY: usize = 3;
const R_EOF: usize = 4;

// `NameBoundary` of the name tests.
const N_NORMAL: usize = 0;
const N_SHORT: usize = 1;
const N_INT_MAX: usize = 2;
const N_NULL_ZERO: usize = 3;
const N_NULL_POSITIVE: usize = 4;
const N_NULL_INT_MAX: usize = 5;
const N_NULL_NEGATIVE: usize = 6;
const N_NULL_INT_MIN: usize = 7;
const N_NULL_LENGTH: usize = 8;
const N_BAD_LENGTH: usize = 9;
const N_CROSSING_LENGTH: usize = 10;
const N_NULL_NULL_LENGTH: usize = 11;
const N_NULL_BAD_LENGTH: usize = 12;
const N_NULL_CROSSING_LENGTH: usize = 13;
const N_NULL_READ_ONLY_LENGTH: usize = 14;
const N_NEGATIVE: usize = 15;
const N_INT_MIN: usize = 16;
const N_READ_ONLY_LENGTH: usize = 17;
const N_READ_ONLY_ZERO_LENGTH: usize = 18;
const N_NULL_READ_ONLY_ZERO_LENGTH: usize = 19;
const N_BAD_ADDRESS_ZERO: usize = 20;
const N_PROTECTED_ADDRESS_ZERO: usize = 21;
const N_READ_ONLY_ADDRESS: usize = 22;
const N_READ_ONLY_ADDRESS_ZERO: usize = 23;
const N_BAD_ADDRESS: usize = 24;
const N_PROTECTED_ADDRESS: usize = 25;

/// `OutputPages`: three adjacent pages; the third is `PROT_NONE` after
/// `Initialize`, and the first two hold the address and the length. The
/// constructor is the `mmap`; `unmap` is the destructor.
struct Pages {
    bytes: usize,
}

/// `memset(bytes, 0x55, len)`, in chunks that fit the stack.
fn fill_55(ptr: UPtr<u8>, len: usize) {
    const CHUNK: usize = 512;
    let pattern = [0x55u8; CHUNK];
    let mut offset = 0;
    while offset < len {
        let n = CHUNK.min(len - offset);
        ptr.at(offset).put(&pattern[..n]);
        offset += n;
    }
}

impl Pages {
    /// `OutputPages()`: `mmap(nullptr, 3 * page_, PROT_READ | PROT_WRITE,
    /// MAP_PRIVATE | MAP_ANONYMOUS, -1, 0)`. `ASSERT_TRUE(Valid())` of
    /// `Initialize` is `ok(..)`, which panics on `MAP_FAILED`.
    fn new() -> Self {
        let bytes = ok(syscall(
            MMAP,
            &[
                0,
                3 * PAGE_SIZE,
                PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANONYMOUS,
                usize::MAX,
                0,
            ],
        ));
        Pages { bytes }
    }

    /// `Address()`.
    fn address(&self) -> UPtr<u8> {
        UPtr::new(self.bytes)
    }

    /// `Length()`.
    fn length(&self) -> UPtr<u32> {
        UPtr::new(self.bytes + PAGE_SIZE)
    }

    /// `CrossingLength()`: the four-byte load crosses into the third page.
    fn crossing_length(&self) -> UPtr<u32> {
        UPtr::new(self.bytes + 2 * PAGE_SIZE - 2)
    }

    /// `Initialize()`.
    fn initialize(&self) {
        fill_55(self.address(), 3 * PAGE_SIZE);
        self.length().store(SOCKADDR_STORAGE as u32);
        let protected = syscall(
            MPROTECT,
            &[self.bytes + 2 * PAGE_SIZE, PAGE_SIZE, PROT_NONE],
        );
        assert_eq!(
            protected, 0,
            "mprotect(PROT_NONE) failed: errno={}",
            -protected
        );
    }

    /// `ReadOnlyLength()`.
    fn read_only_length(&self) {
        assert_eq!(
            syscall(MPROTECT, &[self.bytes + PAGE_SIZE, PAGE_SIZE, PROT_READ]),
            0
        );
    }

    /// `ReadOnlyAddress()`.
    fn read_only_address(&self) {
        assert_eq!(syscall(MPROTECT, &[self.bytes, PAGE_SIZE, PROT_READ]), 0);
    }

    /// `ProtectAddress()`.
    fn protect_address(&self) {
        assert_eq!(syscall(MPROTECT, &[self.bytes, PAGE_SIZE, PROT_NONE]), 0);
    }

    /// `ExpectAddressUnchanged()`: the first `sizeof(sockaddr_storage)` bytes
    /// are still `0x55`.
    fn expect_address_unchanged(&self) {
        for i in 0..SOCKADDR_STORAGE {
            assert_eq!(self.address().at(i).load(), 0x55, "byte {i}");
        }
    }

    /// `~OutputPages()`.
    fn unmap(&self) {
        syscall(MUNMAP, &[self.bytes, 3 * PAGE_SIZE]);
    }
}

/// `Loopback(family)`: a zeroed `sockaddr_storage` with the loopback address.
fn loopback(m: &mut User, family: usize) -> UPtr<u8> {
    let address = m.room::<u8>(SOCKADDR_STORAGE);
    address.field::<u16>(0).store(family as u16);
    if family == AF_INET {
        // `sin_addr.s_addr = htonl(INADDR_LOOPBACK)`.
        address.at(4).put(&[127, 0, 0, 1]);
    } else if family == AF_INET6 {
        // `sin6_addr = in6addr_loopback`.
        address
            .at(8)
            .put(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    } else {
        // `svm_port = VMADDR_PORT_ANY`, `svm_cid = VMADDR_CID_ANY`: both are -1U.
        address.field::<u32>(4).store(u32::MAX);
        address.field::<u32>(8).store(u32::MAX);
    }
    address
}

/// `AddressSize(family)`.
fn address_size(family: usize) -> usize {
    if family == AF_INET {
        SOCKADDR_IN
    } else if family == AF_INET6 {
        SOCKADDR_IN6
    } else {
        SOCKADDR_VM
    }
}

/// `WaitReadable(fd)`.
fn wait_readable(m: &mut User, fd: isize) {
    let ready = m.room::<u8>(POLLFD);
    ready.field::<i32>(0).store(fd as i32);
    ready.field::<u16>(4).store(POLLIN as u16);
    ready.field::<u16>(6).store(0);
    let result = syscall(POLL, &[ready.0, 1, 3000]);
    assert_eq!(result, 1, "poll failed: errno={}", -result);
    assert_ne!(ready.field::<u16>(6).load() & POLLIN as u16, 0);
}

/// `GetName(peer, fd, address, length)`.
fn get_name(peer: bool, fd: isize, address: usize, length: usize) -> isize {
    syscall(
        if peer { GETPEERNAME } else { GETSOCKNAME },
        &[fd as usize, address, length],
    )
}

/// `SharedZeroPage::Initialize`: a memfd that backs both an ordinary alias and
/// the page at numeric address zero. The caller destroys it in the order of
/// the destructor: `munmap(0)`, `munmap(alias)`, `close(backing)`.
struct SharedZero {
    alias: usize,
    backing: isize,
}

fn shared_zero_page(m: &mut User) -> SharedZero {
    let name = m.str("socket-name-zero");
    let backing = syscall(MEMFD_CREATE, &[name, 0]);
    assert!(backing >= 0, "memfd_create failed: errno={}", -backing);
    assert_eq!(syscall(FTRUNCATE, &[backing as usize, PAGE_SIZE]), 0);
    let alias = ok(syscall(
        MMAP,
        &[
            0,
            PAGE_SIZE,
            PROT_READ | PROT_WRITE,
            MAP_SHARED,
            backing as usize,
            0,
        ],
    ));
    assert_ne!(alias, 0);
    let mapped = ok(syscall(
        MMAP,
        &[
            0,
            PAGE_SIZE,
            PROT_READ | PROT_WRITE,
            MAP_SHARED | MAP_FIXED_NOREPLACE,
            backing as usize,
            0,
        ],
    ));
    assert_eq!(
        mapped, 0,
        "MAP_FIXED_NOREPLACE did not map numeric address zero"
    );
    SharedZero { alias, backing }
}

/// `~SharedZeroPage`.
fn drop_shared_zero(zero: &SharedZero) {
    syscall(MUNMAP, &[0, PAGE_SIZE]);
    syscall(MUNMAP, &[zero.alias, PAGE_SIZE]);
    syscall(CLOSE, &[zero.backing as usize]);
}

/// `VerifyNameOutput(fd, peer)`: `GetName` against every `NameBoundary`.
fn verify_name_output(m: &mut User, fd: isize, peer: bool) {
    let expected = m.room::<u8>(SOCKADDR_STORAGE);
    let actual_length = m.value(SOCKADDR_STORAGE as u32);
    let result = get_name(peer, fd, expected.0, actual_length.0);
    assert_eq!(result, 0, "GetName failed: errno={}", -result);
    let actual_length = actual_length.load();
    assert!(actual_length > 0);
    assert!(actual_length <= SOCKADDR_STORAGE as u32);

    for boundary in 0..=N_PROTECTED_ADDRESS {
        let pages = Pages::new();
        pages.initialize();
        let mut address = pages.address().0;
        let mut length = pages.length();
        let mut capacity = SOCKADDR_STORAGE as u32;
        let mut error = 0isize;
        let mut readable_address = true;
        match boundary {
            N_NORMAL => {}
            N_SHORT => capacity = 1,
            N_INT_MAX => capacity = INT_MAX,
            N_NULL_ZERO => {
                address = 0;
                capacity = 0;
            }
            N_NULL_POSITIVE => {
                address = 0;
                error = EFAULT;
            }
            N_NULL_INT_MAX => {
                address = 0;
                capacity = INT_MAX;
                error = EFAULT;
            }
            N_NULL_NEGATIVE => {
                address = 0;
                capacity = u32::MAX;
                error = EINVAL;
            }
            N_NULL_INT_MIN => {
                address = 0;
                capacity = INT_MIN;
                error = EINVAL;
            }
            N_NULL_LENGTH => {
                length = UPtr::new(0);
                error = EFAULT;
            }
            N_BAD_LENGTH => {
                length = UPtr::new(1);
                error = EFAULT;
            }
            N_CROSSING_LENGTH => {
                length = pages.crossing_length();
                error = EFAULT;
            }
            N_NULL_NULL_LENGTH => {
                address = 0;
                length = UPtr::new(0);
                error = EFAULT;
            }
            N_NULL_BAD_LENGTH => {
                address = 0;
                length = UPtr::new(1);
                error = EFAULT;
            }
            N_NULL_CROSSING_LENGTH => {
                address = 0;
                length = pages.crossing_length();
                error = EFAULT;
            }
            N_NULL_READ_ONLY_LENGTH => {
                address = 0;
                error = EFAULT;
            }
            N_NEGATIVE => {
                capacity = u32::MAX;
                error = EINVAL;
            }
            N_INT_MIN => {
                capacity = INT_MIN;
                error = EINVAL;
            }
            N_READ_ONLY_LENGTH => error = EFAULT,
            N_READ_ONLY_ZERO_LENGTH => {
                capacity = 0;
                error = EFAULT;
            }
            N_NULL_READ_ONLY_ZERO_LENGTH => {
                address = 0;
                capacity = 0;
                error = EFAULT;
            }
            N_BAD_ADDRESS_ZERO => {
                address = 1;
                capacity = 0;
            }
            N_PROTECTED_ADDRESS_ZERO => {
                capacity = 0;
                readable_address = false;
            }
            N_READ_ONLY_ADDRESS => error = EFAULT,
            N_READ_ONLY_ADDRESS_ZERO => capacity = 0,
            N_BAD_ADDRESS => {
                address = 1;
                error = EFAULT;
            }
            N_PROTECTED_ADDRESS => {
                readable_address = false;
                error = EFAULT;
            }
            _ => unreachable!(),
        }
        pages.length().store(capacity);
        if boundary == N_READ_ONLY_LENGTH
            || boundary == N_NULL_READ_ONLY_LENGTH
            || boundary == N_READ_ONLY_ZERO_LENGTH
            || boundary == N_NULL_READ_ONLY_ZERO_LENGTH
        {
            pages.read_only_length();
        }
        if !readable_address {
            pages.protect_address();
        }
        if boundary == N_READ_ONLY_ADDRESS || boundary == N_READ_ONLY_ADDRESS_ZERO {
            pages.read_only_address();
        }
        let address_copy = address == pages.address().0
            && capacity > 0
            && (error == 0 || boundary == N_READ_ONLY_LENGTH);
        let result = get_name(peer, fd, address, length.0);
        // `error` is 0 where the call succeeds; a failing call returns `-errno`.
        assert_eq!(result, -error, "GetName failed: errno={}", -result);
        assert_eq!(
            pages.length().load(),
            if error != 0 { capacity } else { actual_length }
        );
        if readable_address {
            if address_copy {
                let copied = capacity.min(actual_length) as usize;
                for i in 0..copied {
                    assert_eq!(
                        pages.address().at(i).load(),
                        expected.at(i).load(),
                        "byte {i}"
                    );
                }
                for i in copied..SOCKADDR_STORAGE {
                    assert_eq!(pages.address().at(i).load(), 0x55, "byte {i}");
                }
            } else {
                pages.expect_address_unchanged();
            }
        }
        pages.unmap();
    }

    // Output faults must not change the local/peer endpoint or connection.
    let after = m.room::<u8>(SOCKADDR_STORAGE);
    let after_length = m.value(SOCKADDR_STORAGE as u32);
    let result = get_name(peer, fd, after.0, after_length.0);
    assert_eq!(result, 0, "GetName failed: errno={}", -result);
    assert_eq!(after_length.load(), actual_length);
    for i in 0..actual_length as usize {
        assert_eq!(after.at(i).load(), expected.at(i).load(), "byte {i}");
    }
}

/// `SetUp` of `SocketAddressOutputStream`: the listener, the writer and the
/// reader; the listener is closed at the end of `SetUp`.
fn stream_set_up(m: &mut User, family: usize) -> (isize, isize) {
    let listener = syscall(SOCKET, &[family, SOCK_STREAM, 0]);
    assert!(listener >= 0, "socket failed: errno={}", -listener);
    let address = loopback(m, family);
    let size = m.value(address_size(family) as u32);
    let bound = syscall(BIND, &[listener as usize, address.0, size.load() as usize]);
    assert_eq!(bound, 0, "bind failed: errno={}", -bound);
    let named = syscall(GETSOCKNAME, &[listener as usize, address.0, size.0]);
    assert_eq!(named, 0, "getsockname failed: errno={}", -named);
    if family == AF_VSOCK {
        // `VMADDR_CID_LOCAL` (1).
        address.field::<u32>(8).store(1);
    }
    let listening = syscall(LISTEN, &[listener as usize, 2]);
    assert_eq!(listening, 0, "listen failed: errno={}", -listening);
    let writer = syscall(SOCKET, &[family, SOCK_STREAM, 0]);
    assert!(writer >= 0, "socket failed: errno={}", -writer);
    let connected = syscall(CONNECT, &[writer as usize, address.0, size.load() as usize]);
    assert_eq!(connected, 0, "connect failed: errno={}", -connected);
    let reader = syscall(ACCEPT, &[listener as usize, 0, 0]);
    assert!(reader >= 0, "accept failed: errno={}", -reader);
    // `~Fd listener`.
    syscall(CLOSE, &[listener as usize]);
    (reader, writer)
}

/// `SocketAddressOutputStream.OutputLengthAndReceiveOrdering`.
fn stream_case(m: &mut User, family: usize, boundary: usize, receive: usize) {
    let (reader, writer) = stream_set_up(m, family);

    if receive == R_EOF {
        let result = syscall(SHUTDOWN, &[writer as usize, SHUT_WR]);
        assert_eq!(result, 0, "shutdown failed: errno={}", -result);
        wait_readable(m, reader);
    } else if receive != R_EMPTY {
        let abc = m.bytes(b"abc");
        let sent = syscall(SENDTO, &[writer as usize, abc.0, 3, MSG_NOSIGNAL, 0, 0]);
        assert_eq!(sent, 3, "send failed: errno={}", -sent);
        wait_readable(m, reader);
        let queued = m.room::<[u8; 3]>(1);
        let peeked = syscall(
            RECVFROM,
            &[reader as usize, queued.0, 3, MSG_PEEK | MSG_DONTWAIT, 0, 0],
        );
        assert_eq!(peeked, 3, "recv(MSG_PEEK) failed: errno={}", -peeked);
        assert_eq!(queued.load(), *b"abc");
    }

    let pages = Pages::new();
    pages.initialize();
    let mut address = pages.address().0;
    let mut length = pages.length();
    let mut original_length = SOCKADDR_STORAGE as u32;
    let mut output_error = 0isize;
    let mut ignored = false;
    let mut protected_address = false;
    match boundary {
        B_NULL_ADDRESS => {
            address = 0;
            ignored = true;
        }
        B_NULL_ADDRESS_BAD_LENGTH => {
            address = 0;
            length = UPtr::new(1);
            ignored = true;
        }
        B_NULL_ADDRESS_READ_ONLY_LENGTH => {
            address = 0;
            ignored = true;
            pages.read_only_length();
        }
        B_NULL_LENGTH => {
            length = UPtr::new(0);
            output_error = EFAULT;
        }
        B_BAD_LENGTH => {
            length = UPtr::new(1);
            output_error = EFAULT;
        }
        B_NEGATIVE_LENGTH => {
            original_length = u32::MAX;
            length.store(original_length);
            output_error = EINVAL;
        }
        B_READ_ONLY_LENGTH => {
            pages.read_only_length();
            output_error = EFAULT;
        }
        B_BAD_ADDRESS => address = 1,
        B_PROTECTED_ADDRESS => {
            pages.protect_address();
            protected_address = true;
        }
        B_NORMAL => {}
        B_ZERO_CAPACITY => {
            original_length = 0;
            length.store(0);
        }
        B_INT_MIN_LENGTH => {
            original_length = INT_MIN;
            length.store(original_length);
            output_error = EINVAL;
        }
        B_INT_MAX_LENGTH => {
            original_length = INT_MAX;
            length.store(original_length);
        }
        B_CROSSING_LENGTH => {
            length = pages.crossing_length();
            output_error = EFAULT;
        }
        _ => unreachable!(),
    }

    let payload = m.room::<[u8; 3]>(1);
    let got = syscall(
        RECVFROM,
        &[
            reader as usize,
            payload.0,
            if receive == R_ZERO { 0 } else { 3 },
            MSG_DONTWAIT | if receive == R_PEEK { MSG_PEEK } else { 0 },
            address,
            length.0,
        ],
    );
    if receive == R_EMPTY {
        assert_eq!(got, -EAGAIN);
    } else if output_error != 0 {
        assert_eq!(got, -output_error);
    } else {
        assert_eq!(
            got,
            if receive == R_ZERO || receive == R_EOF {
                0
            } else {
                3
            },
            "errno={}",
            -got
        );
    }
    if receive != R_ZERO && receive != R_EMPTY && receive != R_EOF {
        assert_eq!(payload.load(), *b"abc");
    }
    assert_eq!(
        pages.length().load(),
        if receive == R_EMPTY || output_error != 0 || ignored {
            original_length
        } else {
            0
        }
    );
    if !protected_address {
        pages.expect_address_unchanged();
    }

    let remaining = m.room::<[u8; 3]>(1);
    let next = syscall(
        RECVFROM,
        &[reader as usize, remaining.0, 3, MSG_DONTWAIT, 0, 0],
    );
    if receive == R_PEEK || receive == R_ZERO {
        assert_eq!(next, 3, "errno={}", -next);
        assert_eq!(remaining.load(), *b"abc");
    } else if receive == R_EOF {
        assert_eq!(next, 0);
    } else {
        assert_eq!(next, -EAGAIN);
    }

    pages.unmap();
    syscall(CLOSE, &[writer as usize]);
    syscall(CLOSE, &[reader as usize]);
}

/// `SocketAddressOutputWrite.DatagramErrorsFollowPayloadAndAddressCopy`.
fn datagram_errors_follow_payload_and_address_copy(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    let sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(receiver >= 0, "socket failed: errno={}", -receiver);
    assert!(sender >= 0, "socket failed: errno={}", -sender);
    let address = loopback(m, family);
    let size = m.value(address_size(family) as u32);
    let bound = syscall(BIND, &[receiver as usize, address.0, size.load() as usize]);
    assert_eq!(bound, 0, "bind failed: errno={}", -bound);
    let named = syscall(GETSOCKNAME, &[receiver as usize, address.0, size.0]);
    assert_eq!(named, 0, "getsockname failed: errno={}", -named);
    let connected = syscall(CONNECT, &[sender as usize, address.0, size.load() as usize]);
    assert_eq!(connected, 0, "connect failed: errno={}", -connected);
    let source = m.room::<u8>(SOCKADDR_STORAGE);
    let source_size = m.value(SOCKADDR_STORAGE as u32);
    let named = syscall(GETSOCKNAME, &[sender as usize, source.0, source_size.0]);
    assert_eq!(named, 0, "getsockname failed: errno={}", -named);
    let source_size = source_size.load() as usize;
    for boundary in 0..5 {
        let abc = m.bytes(b"abc");
        let sent = syscall(SENDTO, &[sender as usize, abc.0, 3, 0, 0, 0]);
        assert_eq!(sent, 3, "send failed: errno={}", -sent);
        wait_readable(m, receiver);
        let pages = Pages::new();
        pages.initialize();
        let mut length = pages.length();
        if boundary == 0 {
            length = UPtr::new(0);
        }
        if boundary == 1 {
            length.store(u32::MAX);
        }
        if boundary == 2 {
            pages.read_only_length();
        }
        if boundary == 3 {
            length.store(0);
        }
        if boundary == 4 {
            length.store(2);
        }
        let payload = m.room::<[u8; 3]>(1);
        let result = syscall(
            RECVFROM,
            &[
                receiver as usize,
                payload.0,
                3,
                MSG_DONTWAIT,
                pages.address().0,
                length.0,
            ],
        );
        assert_eq!(payload.load(), *b"abc");
        if boundary < 3 {
            assert_eq!(result, if boundary == 1 { -EINVAL } else { -EFAULT });
        } else {
            assert_eq!(result, 3, "errno={}", -result);
            assert_eq!(length.load(), source_size as u32);
        }
        if boundary == 2 {
            for i in 0..source_size {
                assert_eq!(
                    pages.address().at(i).load(),
                    source.at(i).load(),
                    "byte {i}"
                );
            }
            assert_eq!(length.load(), SOCKADDR_STORAGE as u32);
        } else if boundary == 4 {
            for i in 0..2 {
                assert_eq!(
                    pages.address().at(i).load(),
                    source.at(i).load(),
                    "byte {i}"
                );
            }
            assert_eq!(pages.address().at(2).load(), 0x55);
        } else {
            pages.expect_address_unchanged();
        }
        let next = syscall(
            RECVFROM,
            &[receiver as usize, payload.0, 3, MSG_DONTWAIT, 0, 0],
        );
        assert_eq!(next, -EAGAIN);
        pages.unmap();
    }
    syscall(CLOSE, &[sender as usize]);
    syscall(CLOSE, &[receiver as usize]);
}

/// `SocketAddressOutputWrite.DatagramAddressMayOverlapLength`.
fn datagram_address_may_overlap_length(m: &mut User, family: usize) {
    let receiver = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    let sender = syscall(SOCKET, &[family, SOCK_DGRAM, 0]);
    assert!(receiver >= 0, "socket failed: errno={}", -receiver);
    assert!(sender >= 0, "socket failed: errno={}", -sender);
    let destination = loopback(m, family);
    let size = m.value(address_size(family) as u32);
    let bound = syscall(
        BIND,
        &[receiver as usize, destination.0, size.load() as usize],
    );
    assert_eq!(bound, 0, "bind failed: errno={}", -bound);
    let named = syscall(GETSOCKNAME, &[receiver as usize, destination.0, size.0]);
    assert_eq!(named, 0, "getsockname failed: errno={}", -named);
    let connected = syscall(
        CONNECT,
        &[sender as usize, destination.0, size.load() as usize],
    );
    assert_eq!(connected, 0, "connect failed: errno={}", -connected);
    let source = m.room::<u8>(SOCKADDR_STORAGE);
    let source_size = m.value(SOCKADDR_STORAGE as u32);
    let named = syscall(GETSOCKNAME, &[sender as usize, source.0, source_size.0]);
    assert_eq!(named, 0, "getsockname failed: errno={}", -named);
    let source_size = source_size.load() as usize;
    let abc = m.bytes(b"abc");
    let sent = syscall(SENDTO, &[sender as usize, abc.0, 3, 0, 0, 0]);
    assert_eq!(sent, 3, "send failed: errno={}", -sent);
    wait_readable(m, receiver);
    let pages = Pages::new();
    pages.initialize();
    // `length` is the address itself: the capacity is its first four bytes.
    let length = pages.address();
    length.field::<u32>(0).store(SOCKADDR_STORAGE as u32);
    let payload = m.room::<[u8; 3]>(1);
    let result = syscall(
        RECVFROM,
        &[
            receiver as usize,
            payload.0,
            3,
            MSG_DONTWAIT,
            pages.address().0,
            length.0,
        ],
    );
    assert_eq!(result, 3, "errno={}", -result);
    assert_eq!(payload.load(), *b"abc");
    assert_eq!(length.field::<u32>(0).load(), source_size as u32);
    for i in SOCKLEN_T..source_size {
        assert_eq!(
            pages.address().at(i).load(),
            source.at(i).load(),
            "byte {i}"
        );
    }
    pages.unmap();
    syscall(CLOSE, &[sender as usize]);
    syscall(CLOSE, &[receiver as usize]);
}

/// `SocketAddressOutputWrite.SocketNamesValidateLengthBeforeCopy`.
fn socket_names_validate_length_before_copy(m: &mut User, family: usize) {
    let listener = syscall(SOCKET, &[family, SOCK_STREAM, 0]);
    let client = syscall(SOCKET, &[family, SOCK_STREAM, 0]);
    assert!(listener >= 0, "socket failed: errno={}", -listener);
    assert!(client >= 0, "socket failed: errno={}", -client);
    let address = loopback(m, family);
    let size = m.value(address_size(family) as u32);
    let bound = syscall(BIND, &[listener as usize, address.0, size.load() as usize]);
    assert_eq!(bound, 0, "bind failed: errno={}", -bound);
    let named = syscall(GETSOCKNAME, &[listener as usize, address.0, size.0]);
    assert_eq!(named, 0, "getsockname failed: errno={}", -named);
    let listening = syscall(LISTEN, &[listener as usize, 2]);
    assert_eq!(listening, 0, "listen failed: errno={}", -listening);
    let connected = syscall(CONNECT, &[client as usize, address.0, size.load() as usize]);
    assert_eq!(connected, 0, "connect failed: errno={}", -connected);
    let accepted = syscall(ACCEPT, &[listener as usize, 0, 0]);
    assert!(accepted >= 0, "accept failed: errno={}", -accepted);
    for peer in [false, true] {
        for negative in [false, true] {
            let pages = Pages::new();
            pages.initialize();
            let length = if negative {
                pages.length()
            } else {
                UPtr::new(0)
            };
            if negative {
                length.store(u32::MAX);
            }
            let result = get_name(peer, accepted, pages.address().0, length.0);
            assert_eq!(result, if negative { -EINVAL } else { -EFAULT });
            pages.expect_address_unchanged();
            pages.unmap();
        }
    }
    syscall(CLOSE, &[accepted as usize]);
    syscall(CLOSE, &[client as usize]);
    syscall(CLOSE, &[listener as usize]);
}

/// `SocketAddressOutputWrite.FailedAcceptDoesNotInstallDescriptor`.
fn failed_accept_does_not_install_descriptor(m: &mut User, family: usize) {
    let listener = syscall(SOCKET, &[family, SOCK_STREAM, 0]);
    assert!(listener >= 0, "socket failed: errno={}", -listener);
    let address = loopback(m, family);
    let size = m.value(address_size(family) as u32);
    let bound = syscall(BIND, &[listener as usize, address.0, size.load() as usize]);
    assert_eq!(bound, 0, "bind failed: errno={}", -bound);
    let named = syscall(GETSOCKNAME, &[listener as usize, address.0, size.0]);
    assert_eq!(named, 0, "getsockname failed: errno={}", -named);
    let listening = syscall(LISTEN, &[listener as usize, 2]);
    assert_eq!(listening, 0, "listen failed: errno={}", -listening);
    for accept_four in [false, true] {
        for negative in [false, true] {
            let client = syscall(SOCKET, &[family, SOCK_STREAM, 0]);
            assert!(client >= 0, "socket failed: errno={}", -client);
            let connected = syscall(CONNECT, &[client as usize, address.0, size.load() as usize]);
            assert_eq!(connected, 0, "connect failed: errno={}", -connected);
            wait_readable(m, listener);
            let pages = Pages::new();
            pages.initialize();
            let length = if negative {
                pages.length()
            } else {
                UPtr::new(0)
            };
            if negative {
                length.store(u32::MAX);
            }
            let expected_fd = syscall(DUP, &[listener as usize]);
            assert!(expected_fd >= 0, "dup failed: errno={}", -expected_fd);
            let closed = syscall(CLOSE, &[expected_fd as usize]);
            assert_eq!(closed, 0, "close failed: errno={}", -closed);
            let result = if accept_four {
                syscall(
                    ACCEPT4,
                    &[
                        listener as usize,
                        pages.address().0,
                        length.0,
                        SOCK_NONBLOCK | SOCK_CLOEXEC,
                    ],
                )
            } else {
                syscall(ACCEPT, &[listener as usize, pages.address().0, length.0])
            };
            assert_eq!(result, if negative { -EINVAL } else { -EFAULT });
            pages.expect_address_unchanged();
            let next = syscall(DUP, &[listener as usize]);
            assert!(next >= 0, "dup failed: errno={}", -next);
            assert_eq!(next, expected_fd);
            // `~Fd next`, `~OutputPages`, `~Fd client`.
            syscall(CLOSE, &[next as usize]);
            pages.unmap();
            syscall(CLOSE, &[client as usize]);
        }
        // An omitted address suppresses even an invalid length pointer.
        let client = syscall(SOCKET, &[family, SOCK_STREAM, 0]);
        assert!(client >= 0, "socket failed: errno={}", -client);
        let connected = syscall(CONNECT, &[client as usize, address.0, size.load() as usize]);
        assert_eq!(connected, 0, "connect failed: errno={}", -connected);
        wait_readable(m, listener);
        let accepted = if accept_four {
            syscall(
                ACCEPT4,
                &[listener as usize, 0, 1, SOCK_NONBLOCK | SOCK_CLOEXEC],
            )
        } else {
            syscall(ACCEPT, &[listener as usize, 0, 1])
        };
        assert!(accepted >= 0, "accept failed: errno={}", -accepted);
        // `~Fd accepted`, then `~Fd client`.
        syscall(CLOSE, &[accepted as usize]);
        syscall(CLOSE, &[client as usize]);
    }
    syscall(CLOSE, &[listener as usize]);
}

/// `SetUp` of `SocketAddressOutputName`: a socket pair for `AF_UNIX`, a
/// listener and a connection otherwise. The listener is closed at the end.
fn name_set_up(m: &mut User, family: usize) -> (isize, isize) {
    if family == AF_UNIX {
        let pair = m.room::<i32>(2);
        let made = syscall(SOCKETPAIR, &[AF_UNIX, SOCK_STREAM, 0, pair.0]);
        assert_eq!(made, 0, "socketpair failed: errno={}", -made);
        return (pair.at(0).load() as isize, pair.at(1).load() as isize);
    }
    let listener = syscall(SOCKET, &[family, SOCK_STREAM, 0]);
    assert!(listener >= 0, "socket failed: errno={}", -listener);
    let address = loopback(m, family);
    let length = m.value(address_size(family) as u32);
    let bound = syscall(
        BIND,
        &[listener as usize, address.0, length.load() as usize],
    );
    assert_eq!(bound, 0, "bind failed: errno={}", -bound);
    let named = syscall(GETSOCKNAME, &[listener as usize, address.0, length.0]);
    assert_eq!(named, 0, "getsockname failed: errno={}", -named);
    if family == AF_VSOCK {
        address.field::<u32>(8).store(1);
    }
    let listening = syscall(LISTEN, &[listener as usize, 2]);
    assert_eq!(listening, 0, "listen failed: errno={}", -listening);
    let counterpart = syscall(SOCKET, &[family, SOCK_STREAM, 0]);
    assert!(counterpart >= 0, "socket failed: errno={}", -counterpart);
    let connected = syscall(
        CONNECT,
        &[counterpart as usize, address.0, length.load() as usize],
    );
    assert_eq!(connected, 0, "connect failed: errno={}", -connected);
    let endpoint = syscall(ACCEPT, &[listener as usize, 0, 0]);
    assert!(endpoint >= 0, "accept failed: errno={}", -endpoint);
    // `~Fd listener`.
    syscall(CLOSE, &[listener as usize]);
    (endpoint, counterpart)
}

/// `SocketAddressOutputName.RequiredOutputHonorsCapacityAndFaultOrdering`.
fn name_required_output(m: &mut User, family: usize) {
    let (endpoint, counterpart) = name_set_up(m, family);
    for peer in [false, true] {
        let length = m.value(0u32);
        let result = get_name(peer, endpoint, 0, length.0);
        assert_eq!(result, 0, "GetName failed: errno={}", -result);
        let expected = if family == AF_UNIX {
            SA_FAMILY_T
        } else {
            address_size(family)
        };
        assert_eq!(length.load(), expected as u32);
        verify_name_output(m, endpoint, peer);
    }
    let x = m.value(b'x');
    let sent = syscall(SENDTO, &[counterpart as usize, x.0, 1, MSG_NOSIGNAL, 0, 0]);
    assert_eq!(sent, 1, "send failed: errno={}", -sent);
    let payload = m.value(0u8);
    let received = syscall(RECVFROM, &[endpoint as usize, payload.0, 1, 0, 0, 0]);
    assert_eq!(received, 1, "recv failed: errno={}", -received);
    assert_eq!(payload.load(), b'x');
    // `~Fd counterpart`, then `~Fd endpoint`.
    syscall(CLOSE, &[counterpart as usize]);
    syscall(CLOSE, &[endpoint as usize]);
}

/// `SocketAddressOutputName.AddressMayOverlapLength`.
fn name_address_may_overlap(m: &mut User, family: usize) {
    let (endpoint, counterpart) = name_set_up(m, family);
    for peer in [false, true] {
        let expected = m.room::<u8>(SOCKADDR_STORAGE);
        let actual_length = m.value(SOCKADDR_STORAGE as u32);
        let result = get_name(peer, endpoint, expected.0, actual_length.0);
        assert_eq!(result, 0, "GetName failed: errno={}", -result);
        let actual_length = actual_length.load();
        let output = m.room::<u8>(SOCKADDR_STORAGE);
        output.field::<u32>(0).store(SOCKADDR_STORAGE as u32);
        let result = get_name(peer, endpoint, output.0, output.0);
        assert_eq!(result, 0, "GetName failed: errno={}", -result);
        let resulting_length = output.field::<u32>(0).load();
        assert_eq!(resulting_length, actual_length);
        if actual_length > SOCKLEN_T as u32 {
            for i in SOCKLEN_T..actual_length as usize {
                assert_eq!(output.at(i).load(), expected.at(i).load(), "byte {i}");
            }
        }
    }
    // `~Fd counterpart`, then `~Fd endpoint`.
    syscall(CLOSE, &[counterpart as usize]);
    syscall(CLOSE, &[endpoint as usize]);
}

/// `SocketAddressOutputNames.MappedNumericZeroUsesNormalOutputProtocol`.
fn mapped_numeric_zero_uses_normal_output_protocol(m: &mut User) {
    let zero = shared_zero_page(m);
    let alias = UPtr::<u8>::new(zero.alias);
    let pair = m.room::<i32>(2);
    let made = syscall(SOCKETPAIR, &[AF_UNIX, SOCK_STREAM, 0, pair.0]);
    assert_eq!(made, 0, "socketpair failed: errno={}", -made);
    let endpoint = pair.at(0).load() as isize;
    let counterpart = pair.at(1).load() as isize;
    for peer in [false, true] {
        let expected = m.room::<u8>(SOCKADDR_STORAGE);
        let actual_length = m.value(SOCKADDR_STORAGE as u32);
        let result = get_name(peer, endpoint, expected.0, actual_length.0);
        assert_eq!(result, 0, "GetName failed: errno={}", -result);
        assert_eq!(actual_length.load(), SA_FAMILY_T as u32);
        let actual_length = actual_length.load();
        for boundary in 0..4 {
            alias.put(&[0x55; SOCKADDR_STORAGE]);
            let address = m.room::<u8>(SOCKADDR_STORAGE);
            address.put(&[0x55; SOCKADDR_STORAGE]);
            let capacity = if boundary == 2 {
                0
            } else {
                SOCKADDR_STORAGE as u32
            };
            let ordinary_length = m.value(capacity);
            if boundary != 0 {
                alias.field::<u32>(0).store(capacity);
            }
            let output = if boundary == 1 { address.0 } else { 0 };
            let length = if boundary == 0 { ordinary_length.0 } else { 0 };
            let result = get_name(peer, endpoint, output, length);
            assert_eq!(result, 0, "GetName failed: errno={}", -result);
            let resulting_length = if boundary != 0 {
                alias.field::<u32>(0).load()
            } else {
                ordinary_length.load()
            };
            assert_eq!(resulting_length, actual_length);
            if boundary < 2 {
                let actual = if boundary == 0 { alias } else { address };
                for i in 0..actual_length as usize {
                    assert_eq!(actual.at(i).load(), expected.at(i).load(), "byte {i}");
                }
            }
            // Aliased output writes its final length after any address copy.
            let written = if boundary == 0 {
                actual_length as usize
            } else {
                SOCKLEN_T
            };
            for i in written..SOCKADDR_STORAGE {
                assert_eq!(alias.at(i).load(), 0x55, "byte {i}");
            }
        }
    }
    // `~Fd counterpart`, `~Fd endpoint`, then `~SharedZeroPage`.
    syscall(CLOSE, &[counterpart as usize]);
    syscall(CLOSE, &[endpoint as usize]);
    drop_shared_zero(&zero);
}

/// `SocketAddressOutputNames.MappedNumericZeroIovecsRespectMappingPermissions`.
fn mapped_numeric_zero_iovecs_respect_mapping_permissions(m: &mut User) {
    let zero = shared_zero_page(m);
    let alias = UPtr::<u8>::new(zero.alias);
    let pair = m.room::<i32>(2);
    let made = syscall(SOCKETPAIR, &[AF_UNIX, SOCK_DGRAM, 0, pair.0]);
    assert_eq!(made, 0, "socketpair failed: errno={}", -made);
    let receiver = pair.at(0).load() as isize;
    let sender = pair.at(1).load() as isize;
    let prefix = m.value(b'a');
    alias.put(b"bc");
    let input = m.room::<usize>(2 * IOVEC / 8);
    input.field::<usize>(0).store(prefix.0);
    input.field::<usize>(8).store(1);
    input.field::<usize>(IOVEC).store(0);
    input.field::<usize>(IOVEC + 8).store(2);
    let outgoing = m.room::<usize>(MSGHDR / 8);
    outgoing.field::<usize>(MSG_IOV).store(input.0);
    outgoing.field::<usize>(MSG_IOVLEN).store(2);
    let sent = syscall(SENDMSG, &[sender as usize, outgoing.0, MSG_NOSIGNAL]);
    assert_eq!(sent, 3, "sendmsg failed: errno={}", -sent);
    let received_prefix = m.value(0u8);
    let output = m.room::<usize>(2 * IOVEC / 8);
    output.field::<usize>(0).store(received_prefix.0);
    output.field::<usize>(8).store(1);
    output.field::<usize>(IOVEC).store(0);
    output.field::<usize>(IOVEC + 8).store(2);
    let incoming = m.room::<usize>(MSGHDR / 8);
    incoming.field::<usize>(MSG_IOV).store(output.0);
    incoming.field::<usize>(MSG_IOVLEN).store(2);
    alias.put(&[0x55; SOCKADDR_STORAGE]);
    let received = syscall(RECVMSG, &[receiver as usize, incoming.0, MSG_DONTWAIT]);
    assert_eq!(received, 3, "recvmsg failed: errno={}", -received);
    assert_eq!(received_prefix.load(), b'a');
    assert_eq!(alias.at(0).load(), b'b');
    assert_eq!(alias.at(1).load(), b'c');
    for i in 2..SOCKADDR_STORAGE {
        assert_eq!(alias.at(i).load(), 0x55, "byte {i}");
    }
    for protection in [PROT_READ, PROT_NONE] {
        alias.put(&[0x55; SOCKADDR_STORAGE]);
        received_prefix.store(0);
        let protected = syscall(MPROTECT, &[0, PAGE_SIZE, protection]);
        assert_eq!(protected, 0, "mprotect failed: errno={}", -protected);
        let def = m.bytes(b"def");
        let sent = syscall(SENDTO, &[sender as usize, def.0, 3, MSG_NOSIGNAL, 0, 0]);
        assert_eq!(sent, 3, "send failed: errno={}", -sent);
        let received = syscall(RECVMSG, &[receiver as usize, incoming.0, MSG_DONTWAIT]);
        assert_eq!(received, -EFAULT);
        // Sequential copying may expose the valid first iovec before the
        // protected second iovec fails.
        assert_eq!(received_prefix.load(), b'd');
        for i in 0..SOCKADDR_STORAGE {
            assert_eq!(alias.at(i).load(), 0x55, "byte {i}");
        }
    }
    // `~Fd sender`, `~Fd receiver`, then `~SharedZeroPage`.
    syscall(CLOSE, &[sender as usize]);
    syscall(CLOSE, &[receiver as usize]);
    drop_shared_zero(&zero);
}

/// `SocketAddressOutputNames.DescriptorErrorsPrecedeOutputAccess`.
fn descriptor_errors_precede_output_access(m: &mut User) {
    let path = m.str("/dev/null");
    let regular = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    assert!(regular >= 0, "open /dev/null failed: errno={}", -regular);
    for peer in [false, true] {
        for fd in [BAD_FD, regular] {
            for boundary in 0..4 {
                let pages = Pages::new();
                pages.initialize();
                pages.length().store(u32::MAX);
                if boundary == 3 {
                    pages.read_only_length();
                }
                let address = if boundary == 0 { 0 } else { pages.address().0 };
                let length = if boundary == 0 {
                    0
                } else if boundary == 1 {
                    1
                } else {
                    pages.length().0
                };
                let result = get_name(peer, fd, address, length);
                assert_eq!(
                    result,
                    if fd == BAD_FD { -EBADF } else { -ENOTSOCK },
                    "GetName failed: errno={}",
                    -result
                );
                assert_eq!(pages.length().load(), u32::MAX);
                pages.expect_address_unchanged();
                pages.unmap();
            }
        }
    }
    // `~Fd regular`.
    syscall(CLOSE, &[regular as usize]);
}

/// `SocketAddressOutputUnconnectedName.ProtocolErrorsPrecedeOutputAndLocalZeroCapacitySucceeds`.
fn unconnected_name(m: &mut User, family: usize) {
    let socket_fd = syscall(SOCKET, &[family, SOCK_STREAM, 0]);
    assert!(socket_fd >= 0, "socket failed: errno={}", -socket_fd);
    for boundary in 0..4 {
        let pages = Pages::new();
        pages.initialize();
        pages.length().store(u32::MAX);
        if boundary == 3 {
            pages.read_only_length();
        }
        let address = if boundary == 0 { 0 } else { pages.address().0 };
        let length = if boundary == 0 {
            0
        } else if boundary == 1 {
            1
        } else {
            pages.length().0
        };
        let result = get_name(true, socket_fd, address, length);
        assert_eq!(result, -ENOTCONN, "getpeername failed: errno={}", -result);
        assert_eq!(pages.length().load(), u32::MAX);
        pages.expect_address_unchanged();
        pages.unmap();
    }
    let length = m.value(0u32);
    let result = get_name(false, socket_fd, 0, length.0);
    assert_eq!(result, 0, "getsockname failed: errno={}", -result);
    let expected = if family == AF_UNIX {
        SA_FAMILY_T
    } else {
        address_size(family)
    };
    assert_eq!(length.load(), expected as u32);
    // `~Fd socket_fd`.
    syscall(CLOSE, &[socket_fd as usize]);
}

/// `SocketAddressOutputVsockName.LocalRequiredOutputHonorsCapacityAndFaultOrdering`.
fn vsock_name(m: &mut User) {
    let socket_fd = syscall(SOCKET, &[AF_VSOCK, SOCK_STREAM, 0]);
    assert!(socket_fd >= 0, "socket failed: errno={}", -socket_fd);
    verify_name_output(m, socket_fd, false);
    // `~Fd socket_fd`.
    syscall(CLOSE, &[socket_fd as usize]);
}

pub fn main() {
    let mut m = User::new(0x2_0000);

    // `SocketAddressOutputNames`, in the order in which gtest runs it.
    mapped_numeric_zero_uses_normal_output_protocol(&mut m);
    mapped_numeric_zero_iovecs_respect_mapping_permissions(&mut m);
    descriptor_errors_precede_output_access(&mut m);
    // `SocketAddressOutputVsockName`.
    vsock_name(&mut m);

    // `Ipv4AndIpv6/SocketAddressOutputStream`: family, then boundary, then
    // receive; then `VsockLocal/SocketAddressOutputStream`.
    for family in [AF_INET, AF_INET6] {
        for boundary in 0..=B_CROSSING_LENGTH {
            for receive in R_CONSUME..=R_EOF {
                stream_case(&mut m, family, boundary, receive);
            }
        }
    }
    for boundary in 0..=B_CROSSING_LENGTH {
        for receive in R_CONSUME..=R_EOF {
            stream_case(&mut m, AF_VSOCK, boundary, receive);
        }
    }

    // `Ipv4AndIpv6/SocketAddressOutputWrite`: the first test with both
    // families, then the next.
    for family in [AF_INET, AF_INET6] {
        datagram_errors_follow_payload_and_address_copy(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        datagram_address_may_overlap_length(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        socket_names_validate_length_before_copy(&mut m, family);
    }
    for family in [AF_INET, AF_INET6] {
        failed_accept_does_not_install_descriptor(&mut m, family);
    }

    // `InetAndUnix/SocketAddressOutputName`, then `VsockLocal`.
    for family in [AF_INET, AF_INET6, AF_UNIX] {
        name_required_output(&mut m, family);
    }
    for family in [AF_INET, AF_INET6, AF_UNIX] {
        name_address_may_overlap(&mut m, family);
    }
    name_required_output(&mut m, AF_VSOCK);
    name_address_may_overlap(&mut m, AF_VSOCK);

    // `InetAndUnix/SocketAddressOutputUnconnectedName`, then `VsockLocal`.
    for family in [AF_INET, AF_INET6, AF_UNIX] {
        unconnected_name(&mut m, family);
    }
    unconnected_name(&mut m, AF_VSOCK);

    exit_group(0)
}
