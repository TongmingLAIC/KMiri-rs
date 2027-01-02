//! Clients and a scheme server in distinct Redox address spaces.
//! The live build serves requests with RedoxFS. Other cases use protocol fixtures.
use ::syscall::{
    F_SETFL, O_RDWR, SYS_CLOSE, SYS_FCNTL, SYS_OPENAT_INTO2, SYS_READ, SYS_WRITE,
    schemev2::{Opcode, Sqe},
};
use core::mem::offset_of;
use kmiri_user::{UPtr, syscall};

const SOCKET: usize = 1;
const ROOT: usize = 2;
const BUF: usize = 0x1500;

fn disconnect() -> bool {
    matches!(
        option_env!("REDOX_KMIRI_CASE"),
        Some("scheme/disconnect" | "scheme/live-disconnect")
    )
}

// Use the three metadata words consumed by the kernel's STD_FS dispatcher.
// The file operations themselves have no payload.
#[cfg(feature = "live")]
fn file_operation(truncate: bool) {
    use ::syscall::{CallFlags, O_CREAT, O_EXCL, O_RDONLY, SYS_CALL, StdFsCallKind, StdFsCallMeta};
    const FD: usize = 3;
    const META: usize = BUF + 64;
    const DATA: usize = BUF + 128;
    let path: &[u8] = if truncate { b"ftruncate.out" } else { b"sync" };
    for (i, &byte) in path.iter().enumerate() {
        UPtr::<u8>::new(BUF).at(i).store(byte);
    }
    let open = |flags| {
        assert_eq!(
            syscall(SYS_OPENAT_INTO2, &[ROOT, BUF, path.len(), flags, FD]),
            FD as isize
        )
    };
    let close = || assert_eq!(syscall(SYS_CLOSE, &[FD]), 0);
    let call = |kind, arg| {
        let meta = StdFsCallMeta::new(kind, arg, 0);
        UPtr::<[u64; 3]>::new(META).store(meta[..].try_into().unwrap());
        let flags = CallFlags::STD_FS | CallFlags::READ | CallFlags::WRITE;
        syscall(SYS_CALL, &[FD, DATA, 0, flags.bits() | meta.len(), META])
    };
    open(O_CREAT | O_EXCL | O_RDWR | 0o777);
    if truncate {
        assert_eq!(call(StdFsCallKind::Ftruncate, 100), 0);
        close();
        // Re-open by name as truncate(path, 100) does.
        open(O_RDWR);
        assert_eq!(call(StdFsCallKind::Ftruncate, 100), 0);
    } else {
        // Supply a pre-existing file for the upstream open/fsync/close sequence.
        assert_eq!(super::write(FD as i32, b"redox").unwrap(), 5);
        close();
        open(O_RDWR);
        assert_eq!(call(StdFsCallKind::Fsync, 0), 0);
    }
    close();
    open(O_RDONLY);
    let data = UPtr::<[u8; 101]>::new(DATA);
    data.store([0xaa; 101]);
    let n = syscall(SYS_READ, &[FD, DATA, 101]);
    let bytes = data.load();
    if truncate {
        assert_eq!(n, 100);
        assert_eq!(&bytes[..100], &[0; 100]);
        assert_eq!(bytes[100], 0xaa);
        assert_eq!(
            call(StdFsCallKind::Ftruncate, 0),
            -(::syscall::EBADF as isize)
        );
    } else {
        assert_eq!(n, 5);
        assert_eq!(&bytes[..5], b"redox");
        assert_eq!(bytes[5], 0xaa);
    }
    assert_eq!(syscall(SYS_READ, &[FD, DATA, 1]), 0);
    assert_eq!(data.load(), bytes);
    close();
    assert_eq!(syscall(SYS_CLOSE, &[ROOT]), 0);
    syscall(0xffff, &[]);
    panic!("client exit returned");
}

#[cfg(feature = "live")]
fn create_or_dup(duplicate: bool) {
    use ::syscall::{O_CREAT, O_RDONLY, O_TRUNC, O_WRONLY, SYS_DUP_INTO};
    const DATA: usize = BUF + 128;
    let path: &[u8] = if duplicate { b"dup.out" } else { b"create.out" };
    for (i, &byte) in path.iter().enumerate() {
        UPtr::<u8>::new(BUF).at(i).store(byte);
    }
    let open = |fd, flags| {
        assert_eq!(
            syscall(SYS_OPENAT_INTO2, &[ROOT, BUF, path.len(), flags, fd]),
            fd as isize
        );
    };
    let close = |fd| assert_eq!(syscall(SYS_CLOSE, &[fd]), 0);
    let read = |fd, expected: &[u8]| {
        assert_eq!(
            syscall(SYS_READ, &[fd, DATA, expected.len()]),
            expected.len() as isize
        );
        for (i, &byte) in expected.iter().enumerate() {
            assert_eq!(UPtr::<u8>::new(DATA).at(i).load(), byte);
        }
    };
    let create = O_WRONLY | O_CREAT | O_TRUNC;
    if duplicate {
        open(3, create | 0o777);
        open(4, O_RDONLY);
        // The bootstrap client supplies the next free slot explicitly.
        assert_eq!(syscall(SYS_DUP_INTO, &[4, BUF, 0, 5]), 5);
        assert_eq!(super::write(3, b"ab").unwrap(), 2);
        read(4, b"a");
        close(4);
        read(5, b"b");
        close(5);
        open(4, O_RDWR);
        assert_eq!(syscall(SYS_DUP_INTO, &[4, BUF, 0, 1]), 1);
        assert_eq!(super::write(1, b"hello fd 4").unwrap(), 10);
        close(4);
        close(1);
        close(3);
        open(3, O_RDONLY);
        read(3, b"hello fd 4");
    } else {
        open(3, create | 0o755);
        assert_eq!(super::write(3, b"Hello World!\n").unwrap(), 13);
        close(3);
        open(3, O_RDONLY);
        read(3, b"Hello World!\n");
    }
    assert_eq!(syscall(SYS_READ, &[3, DATA, 1]), 0);
    close(3);
    close(ROOT);
    syscall(0xffff, &[]);
    panic!("client exit returned");
}

pub fn client() {
    #[cfg(all(feature = "original", feature = "live"))]
    if let Some(case) = option_env!("REDOX_KMIRI_CASE") {
        if super::generated_cases::is_c2mir(case) {
            return super::original::run_c2mir_case(case, true);
        }
        if case.starts_with("relibc/") {
            return super::original::file(case);
        }
    }
    #[cfg(feature = "live")]
    match option_env!("REDOX_KMIRI_CASE") {
        Some("relibc/fcntl/create") => return create_or_dup(false),
        Some("relibc/unistd/dup") => return create_or_dup(true),
        Some("relibc/unistd/fsync") => return file_operation(false),
        Some("relibc/unistd/ftruncate") => return file_operation(true),
        _ => {}
    }
    let path = UPtr::<[u8; 4]>::new(BUF);
    if super::client_count() == 2 {
        path.store(*b"deny");
        assert_eq!(
            syscall(SYS_OPENAT_INTO2, &[ROOT, BUF, 4, O_RDWR, 3]),
            -(::syscall::EACCES as isize)
        );
    }
    path.store(*b"note");
    let open = |flags| {
        let fd = syscall(SYS_OPENAT_INTO2, &[ROOT, BUF, 4, flags, 3]);
        assert_eq!(fd, 3);
        fd as usize
    };
    if disconnect() {
        assert_eq!(
            syscall(SYS_OPENAT_INTO2, &[ROOT, BUF, 4, O_RDWR, 3]),
            -(::syscall::ENODEV as isize)
        );
        assert_eq!(syscall(SYS_CLOSE, &[3]), -(::syscall::EBADF as isize));
        assert_eq!(syscall(SYS_CLOSE, &[ROOT]), -(::syscall::ENODEV as isize));
        syscall(0xffff, &[]);
        panic!("client exit returned");
    }
    let fd = open(if super::client_count() == 2 && cfg!(feature = "live") {
        ::syscall::O_RDONLY
    } else if recording() || replaying() || cfg!(feature = "live") {
        O_RDWR | ::syscall::O_CREAT | ::syscall::O_EXCL | 0o600
    } else {
        O_RDWR
    });
    let read = |fd, bytes: &mut [u8]| {
        super::calls::read(fd, bytes, |fd, bytes| {
            let count =
                ::syscall::Error::demux(syscall(SYS_READ, &[fd, BUF + 16, bytes.len()]) as usize)?;
            let data = UPtr::<u8>::new(BUF + 16);
            for (i, byte) in bytes[..count].iter_mut().enumerate() {
                *byte = data.at(i).load();
            }
            Ok(count)
        })
    };
    let mut data = [0; 5];
    assert_eq!(read(-1, &mut data).unwrap_err().errno, ::syscall::EBADF);
    if super::client_count() == 2 {
        for expected in [*b"re", *b"do"] {
            assert_eq!(read(fd as i32, &mut data[..2]).unwrap(), 2);
            assert_eq!(data, [expected[0], expected[1], 0, 0, 0]);
        }
    } else {
        assert_eq!(super::write(fd as i32, b"redox").unwrap(), 5);
        assert_eq!(syscall(SYS_CLOSE, &[fd]), 0);
        let fd = open(O_RDWR);
        assert_eq!(read(fd as i32, &mut data).unwrap(), 5);
        assert_eq!(&data, b"redox");
    }
    assert_eq!(syscall(SYS_CLOSE, &[fd]), 0);
    assert_eq!(syscall(SYS_CLOSE, &[ROOT]), 0);
    syscall(0xffff, &[]);
    panic!("client exit returned")
}

fn replaying() -> bool {
    matches!(option_env!("REDOX_KMIRI_CASE"), Some("scheme/replies"))
}

fn recording() -> bool {
    matches!(option_env!("REDOX_KMIRI_CASE"), Some("scheme/record"))
}

#[cfg(not(feature = "live"))]
#[path = "fixture.rs"]
mod fixture;
#[cfg(not(feature = "live"))]
pub use fixture::serve;

#[cfg(feature = "live")]
pub fn live(mut mount: redoxfs_kmiri_service::Mount) {
    if super::client_count() == 2 {
        mount.prepare_readers();
    }
    assert_eq!(syscall(SYS_FCNTL, &[SOCKET, F_SETFL, 0]), 0);
    assert_eq!(syscall(0xfffe, &[]), -(::syscall::ENOSYS as isize));
    loop {
        assert_eq!(syscall(SYS_READ, &[SOCKET, BUF, 64]), 64);
        let packet = UPtr::<[u8; 64]>::new(BUF).load();
        let op = Opcode::try_from_raw(packet[0]).unwrap();
        let args = UPtr::<u8>::new(BUF)
            .field::<[u64; 6]>(offset_of!(Sqe, args))
            .load();
        let mut data = [0; 256];
        let buf = &mut data[..args[2] as usize];
        let user = UPtr::<u8>::new(args[1] as usize);
        if matches!(op, Opcode::OpenAt | Opcode::Write) {
            for (i, byte) in buf.iter_mut().enumerate() {
                *byte = user.at(i).load();
            }
        }
        if disconnect() {
            // Stop after receiving the request, before publishing any completion.
            assert!(matches!(op, Opcode::OpenAt));
            assert_eq!(args[0], mount.root as u64);
            assert_eq!(buf, b"note");
            break;
        }
        if let Some(reply) = mount.handle(packet, buf) {
            if matches!(op, Opcode::Read) {
                let n = u64::from_le_bytes(reply[8..].try_into().unwrap()) as usize;
                if n <= buf.len() {
                    for (i, byte) in buf[..n].iter().enumerate() {
                        user.at(i).store(*byte);
                    }
                }
            }
            UPtr::<[u8; 16]>::new(BUF).store(reply);
            assert_eq!(syscall(SYS_WRITE, &[SOCKET, BUF, 16]), 16);
        } else if args[0] == mount.root as u64 {
            break;
        }
    }
    assert_eq!(syscall(SYS_CLOSE, &[SOCKET]), 0);
}
