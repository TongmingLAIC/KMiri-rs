//! DragonOS, `mknod_socket.cc`: `mknod` with `S_IFSOCK` makes a pathname
//! socket node that no socket is bound to. `lstat` reports it as a socket with
//! the mode it was made with, opening it fails with `ENXIO`, and a
//! `SOCK_SEQPACKET` socket that connects to it fails with `ECONNREFUSED`.
//! From `mknod_socket.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const GETPID: usize = 39;
const SOCKET: usize = 41;
const CONNECT: usize = 42;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const OPENAT: usize = 257;
const MKNODAT: usize = 259;
const NEWFSTATAT: usize = 262;

// Errors.
const ENXIO: isize = 6;
const ECONNREFUSED: isize = 111;

const AT_FDCWD: isize = -100;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;
const O_RDONLY: usize = 0;
const AF_UNIX: u16 = 1;
const SOCK_SEQPACKET: usize = 5;

// The type of the node, and the mode that `mknod` gives it.
const S_IFMT: u32 = 0o170_000;
const S_IFSOCK: u32 = 0o140_000;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at offset 24.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;

/// `struct sockaddr_un`: `sun_family` at 0, `sun_path` at 2, 110 bytes in all.
const SOCKADDR_UN_SIZE: usize = 110;
const SUN_FAMILY: usize = 0;
const SUN_PATH: usize = 2;

/// `char tmpl[128]`.
const PATH_CAP: usize = 128;

/// The template of `mkdtemp`, whose random `XXXXXX` is fixed to `AAAAAA`.
const PREFIX: &[u8] = b"/tmp/dunitest-mknod-socket-";

/// `PREFIX`, `pid`, `-AAAAAA`, then `tail`, as a C string at `dst`. Returns
/// its length, without the final `0`.
fn put_path(dst: UPtr<u8>, pid: usize, tail: &[u8]) -> usize {
    let mut at = 0;
    for &byte in PREFIX {
        dst.at(at).store(byte);
        at += 1;
    }
    let mut digits = [0u8; 20];
    let mut count = 0;
    let mut value = pid;
    loop {
        digits[count] = b'0' + (value % 10) as u8;
        count += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    while count > 0 {
        count -= 1;
        dst.at(at).store(digits[count]);
        at += 1;
    }
    for &byte in b"-AAAAAA" {
        dst.at(at).store(byte);
        at += 1;
    }
    for &byte in tail {
        dst.at(at).store(byte);
        at += 1;
    }
    dst.at(at).store(0);
    at
}

/// `MknodSocket.CreatesDisconnectedPathnameSocketNode`.
fn creates_disconnected_pathname_socket_node(m: &mut User) {
    // `TempDir dir("dunitest-mknod-socket")`: `mkdtemp` makes the directory.
    let pid = syscall(GETPID, &[]) as usize;
    let dir = m.room::<u8>(PATH_CAP);
    put_path(dir, pid, b"");
    let made = syscall(MKDIR, &[dir.0, 0o700]);
    assert_eq!(made, 0, "mkdtemp failed: errno={}", -made);

    // `std::string socket_path = dir.path() + "/sock"`.
    let node = m.room::<u8>(PATH_CAP);
    let node_len = put_path(node, pid, b"/sock");

    let made_socket = syscall(
        MKNODAT,
        &[AT_FDCWD as usize, node.0, (S_IFSOCK | 0o600) as usize, 0],
    );
    assert_eq!(
        made_socket, 0,
        "mknod(S_IFSOCK) failed: errno={}",
        -made_socket
    );

    let st = m.room::<u8>(STAT_SIZE);
    assert_eq!(
        syscall(
            NEWFSTATAT,
            &[AT_FDCWD as usize, node.0, st.0, AT_SYMLINK_NOFOLLOW]
        ),
        0
    );
    let mode = st.field::<u32>(ST_MODE).load();
    assert_eq!(mode & S_IFMT, S_IFSOCK);
    assert_eq!(mode & 0o777, 0o600);

    assert_eq!(
        syscall(OPENAT, &[AT_FDCWD as usize, node.0, O_RDONLY, 0]),
        -ENXIO
    );

    let sock = syscall(SOCKET, &[AF_UNIX as usize, SOCK_SEQPACKET, 0]);
    assert!(
        sock >= 0,
        "socket(AF_UNIX, SOCK_SEQPACKET) failed: errno={}",
        -sock
    );

    // `struct sockaddr_un addr {}` with `sun_path` a copy of the node's path.
    let addr = m.room::<u8>(SOCKADDR_UN_SIZE);
    addr.field::<u16>(SUN_FAMILY).store(AF_UNIX);
    for i in 0..=node_len {
        addr.at(SUN_PATH + i).store(node.at(i).load());
    }
    assert_eq!(
        syscall(CONNECT, &[sock as usize, addr.0, SOCKADDR_UN_SIZE]),
        -ECONNREFUSED
    );

    // `~FdGuard` and `~TempDir`.
    syscall(CLOSE, &[sock as usize]);
    syscall(UNLINK, &[node.0]);
    syscall(RMDIR, &[dir.0]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    creates_disconnected_pathname_socket_node(&mut m);
    exit_group(0)
}
