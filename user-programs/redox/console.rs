#![no_std]
#![cfg_attr(feature = "original", feature(thread_local))]
//! Redox bootstrap capability table and console ABI on x86_64.
use ::syscall::{
    EBADF, EFAULT, GlobalSchemes, KernelSchemeInfo, O_RDWR, SYS_CLOCK_GETTIME, SYS_CLOSE,
    SYS_OPENAT_INTO2, SYS_WRITE,
};
use kmiri_user::{UPtr, syscall};

// Compile the same Redox platform conversions as relibc. Only the transport
// below knows how to copy Rust data into the bootstrap user mapping.
#[cfg_attr(feature = "original", allow(dead_code))]
#[path = "../../Redox/relibc/src/platform/redox/calls.rs"]
mod calls;
#[cfg(feature = "original")]
mod c2mir;
mod generated_cases;
mod ipc;
#[cfg(feature = "original")]
mod original;
pub fn pipe_case() -> bool {
    matches!(option_env!("REDOX_KMIRI_CASE"), Some("relibc/unistd/pipe"))
}

pub fn threaded() -> bool {
    matches!(
        option_env!("REDOX_KMIRI_CASE"),
        Some("relibc/pthread/thread_fork" | "relibc/pthread/main_fork")
    ) || option_env!("REDOX_KMIRI_CASE").is_some_and(generated_cases::is_threaded)
}

pub fn library_fork() -> bool {
    ORIGINAL_LIBC
        && (threaded()
            || pipe_case()
            || option_env!("REDOX_KMIRI_CASE") == Some("relibc/unistd/fork")
            || option_env!("REDOX_KMIRI_CASE").is_some_and(generated_cases::is_library_fork))
}

pub fn client() {
    #[cfg(not(feature = "original"))]
    if pipe_case() {
        assert_eq!(syscall(SYS_CLOSE, &[2]), 0);
        assert_eq!(write(3, b"Hello World!").unwrap(), 12);
        assert_eq!(syscall(SYS_CLOSE, &[3]), 0);
        syscall(0xffff, &[]);
        panic!("child exit returned");
    }
    ipc::client();
}
pub const ORIGINAL_LIBC: bool = cfg!(feature = "original");
pub const CLIENT_PC: usize = 0x1050;

pub fn paired() -> bool {
    client_count() != 0
}

pub fn client_count() -> usize {
    match option_env!("REDOX_KMIRI_CASE") {
        Some(
            "scheme/ipc"
            | "scheme/live"
            | "scheme/live-disconnect"
            | "relibc/fcntl/create"
            | "relibc/unistd/dup"
            | "relibc/unistd/fsync"
            | "relibc/unistd/ftruncate"
            | "scheme/record"
            | "scheme/replies"
            | "scheme/disconnect",
        ) => 1,
        Some("scheme/offsets" | "scheme/live-offsets") => 2,
        Some("relibc/pthread/thread_fork") => 16,
        Some("relibc/pthread/main_fork") => 2,
        Some("relibc/unistd/pipe" | "relibc/unistd/fork") => 1,
        Some(case) => generated_cases::client_count(case).unwrap_or(0),
        None => 0,
    }
}

const PAGE_SIZE: usize = 4096;
const MAP_ANONYMOUS: i32 = 0x20;

fn write(fd: i32, bytes: &[u8]) -> ::syscall::error::Result<usize> {
    calls::write(fd, bytes, |fd, bytes| {
        assert!(bytes.len() <= 0x1000 - 0x200);
        let out = UPtr::<u8>::new(0x1200);
        for (i, &byte) in bytes.iter().enumerate() {
            out.at(i).store(byte);
        }
        ::syscall::Error::demux(syscall(SYS_WRITE, &[fd, 0x1200, bytes.len()]) as usize)
    })
}

pub fn main() {
    match option_env!("REDOX_KMIRI_CASE").unwrap_or("console") {
        "console" => console(false),
        #[cfg(feature = "original")]
        "relibc/pthread/main_fork" => original::main_fork(),
        #[cfg(feature = "original")]
        "relibc/pthread/thread_fork" => original::thread_fork(),
        #[cfg(feature = "original")]
        "relibc/unistd/fork" => original::fork(),
        #[cfg(feature = "original")]
        "relibc/unistd/pipe" => original::pipe(),
        #[cfg(not(feature = "original"))]
        "relibc/unistd/pipe" => pipe(),
        #[cfg(feature = "original")]
        "acid/efault" => original::efault(),
        #[cfg(not(feature = "original"))]
        "acid/efault" => console(true),
        "scheme/socket"
        | "scheme/ipc"
        | "scheme/live"
        | "scheme/live-disconnect"
        | "relibc/fcntl/create"
        | "relibc/unistd/dup"
        | "relibc/unistd/fsync"
        | "relibc/unistd/ftruncate"
        | "scheme/record"
        | "scheme/replies"
        | "scheme/offsets"
        | "scheme/live-offsets"
        | "scheme/disconnect" => scheme_socket(),
        #[cfg(feature = "original")]
        "os-test/basic/time/clock_gettime" => original::monotonic(),
        #[cfg(not(feature = "original"))]
        "os-test/basic/time/clock_gettime" => monotonic(),
        #[cfg(feature = "original")]
        "relibc/sys_mman/mmap" => original::mapping(),
        #[cfg(feature = "original")]
        "relibc/time/gettimeofday" => original::time(),
        #[cfg(not(feature = "original"))]
        "relibc/sys_mman/mmap" => mmap(),
        #[cfg(not(feature = "original"))]
        "relibc/time/gettimeofday" => realtime(),
        "relibc/unistd/write" => console(false),
        case if generated_cases::is_c2mir(case) => {
            if generated_cases::is_live(case) {
                scheme_socket();
            } else {
                #[cfg(feature = "original")]
                original::run_c2mir_case(case, false);
                #[cfg(not(feature = "original"))]
                panic!("c2mir case {case} requires original relibc");
            }
        }
        _ => panic!("unknown Redox program"),
    }
    syscall(0xffff, &[]);
    panic!("exit returned");
}

fn capability(scheme: GlobalSchemes) -> usize {
    let count = UPtr::<usize>::new(0x7fff_ffff_c000);
    let n = count.load();
    assert!((1..=64).contains(&n));
    let mut root = None;
    for i in 0..n {
        let entry = count.at(1).field::<u8>(i * size_of::<KernelSchemeInfo>());
        if entry.load() == scheme as u8 {
            root = Some(
                entry
                    .field::<usize>(core::mem::offset_of!(KernelSchemeInfo, fd))
                    .load(),
            );
            break;
        }
    }
    root.unwrap()
}

fn console(check_fault: bool) {
    let count = UPtr::<usize>::new(0x7fff_ffff_c000);
    let n = count.load();
    // Each invocation gets a fresh descriptor table.
    assert_eq!(syscall(SYS_WRITE, &[1, 0x1200, 13]), -(EBADF as isize));
    let fd = syscall(
        SYS_OPENAT_INTO2,
        &[capability(GlobalSchemes::Debug), 0x1000, 0, O_RDWR, 1],
    );
    assert_eq!(fd, 1);
    #[cfg(feature = "original")]
    if option_env!("REDOX_KMIRI_CASE") == Some("relibc/unistd/write") {
        return original::write();
    }
    let fd = fd as usize;
    if check_fault {
        assert_eq!(
            syscall(SYS_WRITE, &[fd, 0xdeadbeef, 0xfeedface]),
            -(EFAULT as isize)
        );
        assert_eq!(syscall(SYS_CLOSE, &[fd]), 0);
        return;
    }
    let message = b"Hello World!\n";
    assert_eq!(write(-1, message).unwrap_err().errno, ::syscall::EBADFD);
    assert_eq!(write(fd as i32, message).unwrap(), message.len());
    assert_eq!(syscall(SYS_CLOSE, &[fd]), 0);
    assert_eq!(write(fd as i32, message).unwrap_err().errno, EBADF);
    for addr in [0x2000, 0x7fff_ffff_c000] {
        assert_eq!(syscall(SYS_CLOCK_GETTIME, &[4, addr]), -(EFAULT as isize));
    }
    assert_eq!(count.load(), n);
    realtime();
    // Redox copies tv_sec before faulting on the next page at tv_nsec.
    let tail = UPtr::<u64>::new(0x1ff8);
    tail.store(u64::MAX);
    assert_eq!(syscall(SYS_CLOCK_GETTIME, &[4, 0x1ff8]), -(EFAULT as isize));
    assert_ne!(tail.load(), u64::MAX);
}

// Shared console boundary probe.
fn realtime() {
    let (sec, micros) = calls::gettimeofday(|clock, ts| {
        let result =
            ::syscall::Error::demux(syscall(SYS_CLOCK_GETTIME, &[clock, 0x1100]) as usize)?;
        ts.tv_sec = UPtr::<i64>::new(0x1100).load();
        ts.tv_nsec = UPtr::<i32>::new(0x1108).load();
        Ok(result)
    })
    .unwrap();
    assert_eq!(sec, UPtr::<i64>::new(0x1100).load());
    let nanos = UPtr::<i32>::new(0x1108).load();
    assert!((0..1_000_000_000).contains(&nanos));
    assert_eq!(micros, nanos / 1000);
    assert!((0..1_000_000).contains(&micros));
    let failed = calls::gettimeofday(|clock, _| {
        ::syscall::Error::demux(syscall(SYS_CLOCK_GETTIME, &[clock, 0x2000]) as usize)
    });
    assert_eq!(failed.unwrap_err().errno, EFAULT);
}

#[cfg(not(feature = "original"))]
fn monotonic() {
    let ts = 0x1100;
    assert_eq!(
        syscall(SYS_CLOCK_GETTIME, &[::syscall::CLOCK_MONOTONIC, ts]),
        0
    );
    assert!(UPtr::<i64>::new(ts).load() >= 0);
    assert!((0..1_000_000_000).contains(&UPtr::<i32>::new(ts + 8).load()));
}

#[cfg(not(feature = "original"))]
fn mmap() {
    use ::syscall::{Map, MapFlags, SYS_FMAP, SYS_FUNMAP};
    const PAGE: usize = 4096;
    const BASE: usize = 0x2_0000_0000;
    const ARG: usize = 0x1300;
    let flags = 0x02 | 0x0c | MAP_ANONYMOUS;
    let prot = 0x04 | 0x02;
    assert_eq!(calls::map_length(0).unwrap_err().errno, ::syscall::EINVAL);
    assert_eq!(
        calls::map_length(usize::MAX).unwrap_err().errno,
        ::syscall::ENOMEM
    );
    let (file, req) = calls::mmap(BASE, PAGE + 1, prot, 2, 7, 4096).unwrap();
    assert_eq!((file, req.size, req.offset), (7, PAGE * 2, 4096));
    for (addr, length) in [(BASE, PAGE), (BASE + PAGE, 4 * PAGE)] {
        let (fd, map) = calls::mmap(addr, length, prot, flags, -1, 0).unwrap();
        assert_eq!(
            map.flags,
            MapFlags::MAP_PRIVATE
                | MapFlags::MAP_FIXED_NOREPLACE
                | MapFlags::PROT_READ
                | MapFlags::PROT_WRITE
        );
        let arg = UPtr::<usize>::new(ARG);
        arg.field::<usize>(core::mem::offset_of!(Map, offset))
            .store(map.offset);
        arg.field::<usize>(core::mem::offset_of!(Map, size))
            .store(map.size);
        arg.field::<usize>(core::mem::offset_of!(Map, flags))
            .store(map.flags.bits());
        arg.field::<usize>(core::mem::offset_of!(Map, address))
            .store(map.address);
        assert_eq!(
            syscall(SYS_FMAP, &[fd, ARG, size_of::<Map>()]),
            addr as isize
        );
    }
    for i in 0..4 {
        UPtr::<[u8; PAGE]>::new(BASE + PAGE * i).store([i as u8; PAGE]);
    }
    let hole = BASE + PAGE * 2;
    assert_eq!(
        syscall(SYS_FUNMAP, &[hole, calls::map_length(PAGE).unwrap()]),
        0
    );
    assert_eq!(syscall(SYS_CLOCK_GETTIME, &[4, hole]), -(EFAULT as isize));
    for i in [1, 3] {
        let page = UPtr::<[u8; PAGE]>::new(BASE + PAGE * i);
        assert!(page.load() == [i as u8; PAGE]);
        page.store([0x55; PAGE]);
        assert!(page.load() == [0x55; PAGE]);
    }
    assert_eq!(
        syscall(SYS_FUNMAP, &[BASE, calls::map_length(PAGE * 5).unwrap()]),
        0
    );
    assert_eq!(syscall(SYS_CLOCK_GETTIME, &[4, BASE]), -(EFAULT as isize));
}

// The scheme creation capability follows the array of boot capabilities.
fn scheme_socket() {
    use ::syscall::{
        EAGAIN, EINVAL, ENODEV, F_SETFL, NewFdParams, O_NONBLOCK, SYS_DUP_INTO, SYS_FCNTL,
        SYS_READ,
        schemev2::{Opcode, Sqe},
    };
    const ARG: usize = 0x1300;
    const QUEUE: usize = 0x1400;
    let info = UPtr::<usize>::new(0x7fff_ffff_c000);
    let count = info.load();
    assert!((1..=64).contains(&count));
    let cap = info
        .at(1)
        .field::<usize>(count * size_of::<KernelSchemeInfo>())
        .load();
    let name = UPtr::<[u8; 13]>::new(ARG);
    name.store(*b"create-scheme");
    assert_eq!(
        syscall(SYS_DUP_INTO, &[cap, ARG, 12, 1]),
        -(EINVAL as isize)
    );
    let socket = syscall(SYS_DUP_INTO, &[cap, ARG, 13, 1]);
    assert_eq!(socket, 1);
    let socket = socket as usize;
    assert_eq!(syscall(SYS_FCNTL, &[socket, F_SETFL, O_NONBLOCK]), 0);
    let read = || syscall(SYS_READ, &[socket, QUEUE, size_of::<Sqe>()]);
    assert_eq!(read(), -(EAGAIN as isize));

    #[cfg(feature = "live")]
    let mount = redoxfs_kmiri_service::Mount::new();
    #[cfg(feature = "live")]
    let resource = mount.root;
    #[cfg(not(feature = "live"))]
    let resource = 37;
    // Publish a resource through the same scheme socket and duplicate its file
    // description. Only dropping the last descriptor should enqueue CloseMsg.
    UPtr::<[u8; size_of::<NewFdParams>()]>::new(ARG).store([0; size_of::<NewFdParams>()]);
    let params = UPtr::<u8>::new(ARG);
    params
        .field::<usize>(core::mem::offset_of!(NewFdParams, number))
        .store(resource);
    params
        .field::<usize>(core::mem::offset_of!(NewFdParams, flags))
        .store(O_RDWR);
    let publish = |fd| syscall(SYS_DUP_INTO, &[socket, ARG, size_of::<NewFdParams>(), fd]);
    assert_eq!(publish(2), 2);
    if paired() {
        #[cfg(feature = "live")]
        return ipc::live(mount);
        #[cfg(not(feature = "live"))]
        return ipc::serve();
    }
    assert_eq!(syscall(SYS_DUP_INTO, &[2, ARG, 0, 3]), 3);
    assert_eq!(syscall(SYS_CLOSE, &[2]), 0);
    assert_eq!(read(), -(EAGAIN as isize));
    assert_eq!(syscall(SYS_CLOSE, &[3]), 0);
    assert_eq!(read(), size_of::<Sqe>() as isize);
    let packet = UPtr::<u8>::new(QUEUE);
    assert_eq!(
        packet
            .field::<u8>(core::mem::offset_of!(Sqe, opcode))
            .load(),
        Opcode::CloseMsg as u8
    );
    assert_eq!(
        packet.field::<u64>(core::mem::offset_of!(Sqe, args)).load(),
        37
    );
    assert_eq!(read(), -(EAGAIN as isize));
    assert_eq!(publish(2), 2);
    assert_eq!(syscall(SYS_CLOSE, &[socket]), 0);
    assert_eq!(syscall(SYS_READ, &[2, QUEUE, 1]), -(ENODEV as isize));
    assert_eq!(syscall(SYS_CLOSE, &[2]), -(ENODEV as isize));
    assert_eq!(syscall(SYS_CLOSE, &[2]), -(EBADF as isize));
}

#[cfg(not(feature = "original"))]
fn pipe() {
    use ::syscall::{F_SETFL, O_RDONLY, O_WRONLY, SYS_DUP_INTO, SYS_FCNTL, SYS_READ};
    let debug = capability(GlobalSchemes::Debug);
    let pipe = capability(GlobalSchemes::Pipe);
    assert_eq!(syscall(SYS_OPENAT_INTO2, &[debug, 0x1000, 0, O_RDWR, 1]), 1);
    assert_eq!(
        syscall(SYS_OPENAT_INTO2, &[pipe, 0x1000, 0, O_RDONLY, 2]),
        2
    );
    UPtr::<[u8; 5]>::new(0x1300).store(*b"write");
    assert_eq!(syscall(SYS_DUP_INTO, &[2, 0x1300, 5, 3]), 3);
    assert_eq!(syscall(SYS_FCNTL, &[3, F_SETFL, O_WRONLY]), 0);
    assert_eq!(syscall(0xfffe, &[]), -(::syscall::ENOSYS as isize));
    assert_eq!(syscall(SYS_CLOSE, &[3]), 0);
    let input = UPtr::<[u8; 20]>::new(0x1400);
    input.store([0; 20]);
    assert_eq!(syscall(SYS_READ, &[2, 0x1400, 19]), 12);
    let mut bytes = input.load();
    assert_eq!(&bytes[..12], b"Hello World!");
    assert_eq!(&bytes[12..], &[0; 8]);
    assert_eq!(syscall(SYS_READ, &[2, 0x1400, 19]), 0);
    assert_eq!(syscall(SYS_CLOSE, &[2]), 0);
    bytes[12] = b'\n';
    assert_eq!(write(1, &bytes[..13]).unwrap(), 13);
    assert_eq!(syscall(SYS_CLOSE, &[1]), 0);
}
