//! Translations using the original relibc C ABI and Redox PAL.
use relibc::header::{stdio, unistd};

pub fn write() {
    relibc::kmiri::with_runtime(|| {
        let msg = b"Hello World!\n";
        let send = || unsafe { unistd::write(1, msg.as_ptr().cast(), msg.len()) };
        assert_eq!(send(), 13);
        assert_eq!(kmiri_user::syscall(::syscall::SYS_CLOSE, &[1]), 0);
        assert_eq!(send(), -1);
        assert_eq!(relibc::platform::ERRNO.get(), ::syscall::EBADF);
    });
}

#[allow(
    deprecated,
    reason = "exercise the gettimeofday ABI used by the upstream test"
)]
pub fn time() {
    debug_output();
    relibc::kmiri::with_files(table(), None, || {
        use relibc::header::{sys_select::timeval, sys_time::gettimeofday};
        let mut tv = timeval::default();
        assert_eq!(unsafe { gettimeofday(&mut tv, core::ptr::null_mut()) }, 0);
        assert!(tv.tv_sec >= 0 && (0..1_000_000).contains(&tv.tv_usec));
        assert!(
            unsafe {
                stdio::printf(
                    c"%ld: %ld\n".as_ptr(),
                    tv.tv_sec,
                    core::ffi::c_long::from(tv.tv_usec),
                )
            } > 0
        );
    });
}

pub fn efault() {
    use relibc::kmiri::raw as syscall;
    debug_output();
    // ACID efault_test passes integers to the raw API, including an invalid
    // address. The kernel must validate it before attempting the copy.
    let ret = unsafe { syscall::syscall3(syscall::SYS_WRITE, 1, 0xdeadbeef, 0xfeedface) };
    assert_eq!(ret, Err(syscall::Error::new(syscall::EFAULT)));
}

pub fn monotonic() {
    use relibc::header::time::{CLOCK_MONOTONIC, clock_gettime, timespec};
    relibc::kmiri::with_runtime(|| {
        let mut ts = timespec::default();
        ts.tv_nsec = -1;
        assert_eq!(unsafe { clock_gettime(CLOCK_MONOTONIC, &mut ts) }, 0);
        assert!(ts.tv_sec >= 0 && (0..1_000_000_000).contains(&ts.tv_nsec));
    });
}

#[allow(deprecated, reason = "the upstream mmap test calls getpagesize")]
pub fn mapping() {
    use relibc::header::{stdlib, sys_mman::*};
    const PAGE: usize = 4096;
    const BASE: usize = 0x2_0000_0000;
    debug_output();
    relibc::kmiri::with_files(table(), None, || unsafe {
        let size = unistd::getpagesize();
        assert_eq!(size as usize, PAGE);
        assert!(stdio::printf(c"Page size: %d\n".as_ptr(), size) > 0);
        let say = |line: &core::ffi::CStr| assert!(stdio::puts(line.as_ptr()) >= 0);
        let flags = MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE;
        let map = |addr: usize, len| {
            let ptr = mmap(addr as *mut _, len, PROT_READ | PROT_WRITE, flags, -1, 0);
            assert_eq!(ptr as usize, addr);
        };
        say(c"Mapping 1 page of memory...");
        map(BASE, PAGE);
        // Keep the upstream message even though the request covers four pages.
        say(c"Mapping 3 pages of memory...");
        map(BASE + PAGE, PAGE * 4);
        let _ = madvise((BASE + PAGE + 3) as *mut _, PAGE, PROT_NONE);
        let page = |i: usize| UPtr::<[u8; PAGE]>::new(BASE + i * PAGE);
        let fill = |i| {
            let mut bytes = [0u8; PAGE];
            for byte in &mut bytes {
                *byte = stdlib::rand() as u8;
            }
            page(i).store(bytes);
            assert!(page(i).load() == bytes);
        };
        say(c"Randomizing mapping #1");
        fill(0);
        say(c"Randomizing mapping #2");
        for i in 1..=3 {
            fill(i);
        }
        let left = page(1).load();
        let right = page(3).load();
        say(c"Unmapping page 2 of map2");
        let hole = BASE + PAGE * 2;
        assert_eq!(munmap(hole as *mut _, PAGE), 0);
        let fault = |addr| {
            assert_eq!(
                syscall(::syscall::SYS_CLOCK_GETTIME, &[4, addr]),
                -(::syscall::EFAULT as isize)
            )
        };
        fault(hole);
        say(c"Randomizing page 1 of mapping #2");
        assert!(page(1).load() == left);
        fill(1);
        say(c"Randomizing page 3 of mapping #2");
        assert!(page(3).load() == right);
        fill(3);
        say(c"Unmapping it all at once!");
        assert_eq!(munmap(BASE as *mut _, PAGE * 5), 0);
        fault(BASE);
    });
}

use ::syscall::{GlobalSchemes, SYS_DUP_INTO, UPPER_FDTBL_TAG as UPPER};
use kmiri_user::{UPtr, syscall};

fn duplicate(from: usize, name: &[u8], to: usize) {
    for (i, b) in name.iter().enumerate() {
        UPtr::<u8>::new(0x1500).at(i).store(*b);
    }
    assert_eq!(
        syscall(SYS_DUP_INTO, &[from, 0x1500, name.len(), to]),
        to as isize
    );
}

fn table() -> (usize, usize) {
    let context = UPPER | 30;
    let table = UPPER | 31;
    duplicate(
        UPPER | GlobalSchemes::Proc as usize,
        b"cur-context",
        context,
    );
    duplicate(context, b"filetable-binary", table);
    (context, table)
}

fn debug_output() {
    assert_eq!(
        syscall(
            ::syscall::SYS_OPENAT_INTO2,
            &[
                UPPER | GlobalSchemes::Debug as usize,
                0x1500,
                0,
                ::syscall::O_RDWR,
                1
            ]
        ),
        1
    );
}

fn send(fd: i32, bytes: &[u8]) {
    assert_eq!(
        unsafe { unistd::write(fd, bytes.as_ptr().cast(), bytes.len()) },
        bytes.len() as isize
    );
}

fn read(fd: i32, bytes: &mut [u8]) -> isize {
    unsafe { unistd::read(fd, bytes.as_mut_ptr().cast(), bytes.len()) }
}

pub fn run_c2mir_case(case: &str, live: bool) {
    let root = if live {
        #[cfg(feature = "live")]
        {
            let root = UPPER | 32;
            duplicate(2, b"", root);
            assert_eq!(syscall(::syscall::SYS_CLOSE, &[2]), 0);
            Some(root)
        }
        #[cfg(not(feature = "live"))]
        panic!("c2mir live case {case} requires feature = \"live\"")
    } else {
        None
    };
    for fd in 0..3 {
        assert_eq!(
            syscall(
                ::syscall::SYS_OPENAT_INTO2,
                &[
                    UPPER | GlobalSchemes::Debug as usize,
                    0x1500,
                    0,
                    ::syscall::O_RDWR,
                    fd
                ]
            ),
            fd as isize
        );
    }
    relibc::kmiri::with_files(table(), root, || {
        let rc = super::c2mir::run(case);
        assert_eq!(rc, 0, "c2mir case {case} returned non-zero status {rc}");
        unsafe {
            assert_eq!(stdio::fflush(stdio::stdout), 0);
            assert_eq!(stdio::fflush(stdio::stderr), 0);
        }
        relibc::kmiri::close_open_posix_fds();
    });
    if live {
        syscall(0xffff, &[]);
        panic!("client exit returned");
    }
}

#[cfg(feature = "live")]
pub fn file(case: &str) {
    use ::syscall::{O_RDWR, SYS_CLOSE, SYS_OPENAT_INTO2};
    use relibc::header::fcntl;
    let root = UPPER | 32;
    duplicate(2, b"", root);
    assert_eq!(syscall(SYS_CLOSE, &[2]), 0);
    for fd in 0..3 {
        assert_eq!(
            syscall(
                SYS_OPENAT_INTO2,
                &[UPPER | GlobalSchemes::Debug as usize, 0x1500, 0, O_RDWR, fd]
            ),
            fd as isize
        );
    }
    relibc::kmiri::with_files(table(), Some(root), || {
        let (path, expected): (&core::ffi::CStr, &[u8]) = match case {
            "relibc/fcntl/create" => (c"create.out", b"Hello World!\n"),
            "relibc/unistd/fsync" => {
                // Recreate the empty file shipped in relibc/tests/example_dir.
                assert_eq!(
                    unsafe { relibc::header::sys_stat::mkdir(c"example_dir".as_ptr(), 0o755) },
                    0
                );
                (c"example_dir/1-never-gonna-give-you-up", b"")
            }
            "relibc/unistd/ftruncate" => (c"ftruncate.out", &[0; 100]),
            "relibc/unistd/dup" => (c"dup.out", b"hello fd 4"),
            _ => panic!("unknown file case"),
        };
        let creat = |mode| unsafe { fcntl::creat(path.as_ptr(), mode) };
        let open = |flags| unsafe { fcntl::open(path.as_ptr(), flags) };
        let close = |fd| assert_eq!(unistd::close(fd), 0);
        let fd = creat(if case == "relibc/fcntl/create" {
            0o755
        } else {
            0o777
        });
        assert_eq!(fd, 3);
        match case {
            "relibc/unistd/ftruncate" => {
                assert_eq!(unistd::ftruncate(fd, 100), 0);
                close(fd);
                assert_eq!(unsafe { unistd::truncate(path.as_ptr(), 100) }, 0);
            }
            "relibc/unistd/dup" => {
                let first = open(fcntl::O_RDONLY);
                assert_eq!(first, 4);
                let second = unistd::dup(first);
                assert_eq!(second - first, 1);
                let printed = unsafe {
                    stdio::printf(
                        c"duped fd is %d greater than the original fd\n".as_ptr(),
                        second - first,
                    )
                };
                assert_eq!(printed, 43);
                send(fd, b"ab");
                let mut b = [0];
                assert_eq!(read(first, &mut b), 1);
                assert_eq!(b, *b"a");
                close(first);
                assert_eq!(read(second, &mut b), 1);
                assert_eq!(b, *b"b");
                close(second);
                let reopened = open(fcntl::O_RDWR);
                assert_eq!(reopened, 4);
                assert_eq!(unistd::dup2(reopened, 1), 1);
                assert_eq!(
                    unsafe { stdio::printf(c"hello fd %d".as_ptr(), reopened) },
                    10
                );
                assert_eq!(unsafe { stdio::fflush(stdio::stdout) }, 0);
                close(reopened);
                close(1);
                close(fd);
            }
            "relibc/unistd/fsync" => {
                close(fd);
                let reopened = open(fcntl::O_RDWR);
                assert_eq!(reopened, 3);
                assert_eq!(unistd::fsync(reopened), 0);
                close(reopened);
            }
            _ => {
                send(fd, expected);
                close(fd);
            }
        }
        let fd = open(fcntl::O_RDONLY);
        assert!(fd >= 0);
        let mut data = [0xaa; 101];
        assert_eq!(read(fd, &mut data), expected.len() as isize);
        assert_eq!(&data[..expected.len()], expected);
        assert_eq!(data[expected.len()], 0xaa);
        let saved = data;
        assert_eq!(read(fd, &mut data), 0);
        assert_eq!(saved, data);
        if case == "relibc/unistd/ftruncate" {
            assert_eq!(unistd::ftruncate(fd, 0), -1);
            assert_eq!(relibc::platform::ERRNO.get(), ::syscall::EBADF);
        }
        close(fd);
    });
    syscall(0xffff, &[]);
    panic!("client exit returned");
}

pub fn fork() {
    extern crate alloc;
    #[inline(never)]
    fn nested(local: &mut u8, heap: *mut u8) -> i32 {
        let addr = (local as *mut u8).addr();
        let pid = unsafe { unistd::fork() };
        assert_eq!((local as *mut u8).addr(), addr);
        assert_eq!((*local, unsafe { heap.read() }), (7, 11));
        assert_eq!(relibc::platform::ERRNO.get(), ::syscall::EBADF);
        if pid == 0 {
            *local += 1;
            unsafe { heap.write(12) };
            relibc::platform::ERRNO.set(0);
        }
        pid
    }
    debug_output();
    relibc::kmiri::with_files(table(), None, || {
        let mut local = 7;
        let mut heap = alloc::boxed::Box::new(11u8);
        relibc::platform::ERRNO.set(::syscall::EBADF);
        let pid = nested(&mut local, &raw mut *heap);
        if pid == 0 {
            assert_eq!((local, *heap, relibc::platform::ERRNO.get()), (8, 12, 0));
        } else {
            assert!(pid > 0);
            assert_eq!((local, *heap, relibc::platform::ERRNO.get()), (7, 11, ::syscall::EBADF));
        }
    });
}

pub fn pipe() {
    extern crate alloc;
    for fd in 0..3 {
        assert_eq!(
            syscall(
                ::syscall::SYS_OPENAT_INTO2,
                &[
                    UPPER | GlobalSchemes::Debug as usize,
                    0x1500,
                    0,
                    ::syscall::O_RDWR,
                    fd
                ]
            ),
            fd as isize
        );
    }
    relibc::kmiri::with_files(table(), None, || {
        let mut ends = [-1; 2];
        assert_eq!(unsafe { unistd::pipe(ends.as_mut_ptr()) }, 0);
        assert_eq!(ends, [3, 4]);
        // The pipe orders the child's stores before the parent's checks.
        use relibc::header::sys_mman::*;
        const BASE: usize = 0x2_0000_0000;
        let mapping = unsafe {
            mmap(
                BASE as *mut _,
                4096,
                PROT_READ | PROT_WRITE,
                MAP_SHARED | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE,
                -1,
                0,
            )
        };
        assert_eq!(mapping as usize, BASE);
        let shared = UPtr::<u32>::new(BASE);
        shared.store(17);
        // The child's first write must break COW without changing this page.
        let marker = UPtr::<u32>::new(0x1200);
        marker.store(0x1234);
        let mut local = 7u8;
        let mut heap = alloc::boxed::Box::new(11u8);
        let stack_ptr = &raw mut local;
        let heap_ptr = &raw mut *heap;
        let pid = unsafe { unistd::fork() };
        if pid == 0 {
            assert_eq!(marker.load(), 0x1234);
            assert_eq!(shared.load(), 17);
            unsafe {
                stack_ptr.write(8);
                heap_ptr.write(12);
            }
            assert_eq!((local, *heap), (8, 12));
            shared.store(23);
            marker.store(0x5678);
            assert_eq!(marker.load(), 0x5678);
            assert_eq!(unistd::close(ends[0]), 0);
            send(ends[1], b"Hello World!");
            assert_eq!(unistd::close(ends[1]), 0);
            return;
        }
        assert!(pid > 0);
        assert_eq!(unistd::close(ends[1]), 0);
        let mut bytes = [0; 20];
        assert_eq!(read(ends[0], &mut bytes[..19]), 12);
        assert_eq!(&bytes[..12], b"Hello World!");
        assert_eq!(&bytes[12..], &[0; 8]);
        assert_eq!(read(ends[0], &mut bytes[..19]), 0);
        assert_eq!(marker.load(), 0x1234);
        assert_eq!(shared.load(), 23);
        assert_eq!((local, *heap), (7, 11));
        assert_eq!(unsafe { munmap(mapping, 4096) }, 0);
        assert_eq!(
            unsafe { stdio::printf(c"%s\n".as_ptr(), bytes.as_ptr().cast::<i8>()) },
            13
        );
        assert_eq!(unistd::close(ends[0]), 0);
    });
}

pub fn thread_fork() {
    use core::ffi::c_void;
    use relibc::header::{pthread::{pthread_create, pthread_join}, sys_wait::waitpid};

    use relibc::header::signal::{pthread_sigmask, SIG_SETMASK, SIGUSR1, SIGUSR2};

    const MAIN_MASK: u64 = 1 << (SIGUSR1 - 1);
    const WORKER_MASK: u64 = 1 << (SIGUSR2 - 1);
    fn mask(new: Option<u64>) -> u64 {
        let mut previous = 0;
        let ptr = new.as_ref().map_or(core::ptr::null(), core::ptr::from_ref);
        assert_eq!(unsafe { pthread_sigmask(SIG_SETMASK, ptr, &mut previous) }, 0);
        previous
    }

    #[expect(deprecated, reason = "thread_fork.c uses usleep between iterations")]
    extern "C" fn worker(arg: *mut c_void) -> *mut c_void {
        let tid = arg.addr();
        assert_eq!(mask(Some(WORKER_MASK)), MAIN_MASK);
        for i in 0..3i32 {
            assert!(unsafe { stdio::printf(c"thread %ld loop %i\n".as_ptr(), tid as i64, i) } > 0);
            let pid = unsafe { unistd::fork() };
            assert_eq!(mask(None), WORKER_MASK);
            if pid == 0 {
                unistd::_exit(0);
            }
            assert!(pid > 0);
            assert_eq!(unsafe { waitpid(pid, core::ptr::null_mut(), 0) }, pid);
            assert_eq!(unistd::usleep(1000), 0);
        }
        core::ptr::null_mut()
    }

    debug_output();
    relibc::kmiri::with_files(table(), None, || unsafe {
        let original = mask(Some(MAIN_MASK));
        let mut threads = [core::ptr::null_mut(); 4];
        for (i, thread) in threads.iter_mut().enumerate() {
            assert_eq!(pthread_create(thread, core::ptr::null(), worker, i as *mut _), 0);
        }
        assert!(stdio::printf(c"joining threads\n".as_ptr()) > 0);
        for thread in threads {
            assert_eq!(pthread_join(thread, core::ptr::null_mut()), 0);
        }
        assert_eq!(mask(Some(original)), MAIN_MASK);
    });
}

// Keep another thread blocked in the kernel while the process leader forks.
// Only the parent retains the reader. The child's single byte wakes it.
pub fn main_fork() {
    use core::ffi::c_void;
    use relibc::header::{pthread::{pthread_create, pthread_join}, sys_wait::waitpid};

    extern "C" fn reader(arg: *mut c_void) -> *mut c_void {
        let mut byte = [0u8];
        assert_eq!(read(arg.addr() as i32, &mut byte), 1);
        assert_eq!(byte, [42]);
        byte[0] as usize as *mut c_void
    }

    debug_output();
    relibc::kmiri::with_files(table(), None, || unsafe {
        let mut ends = [-1; 2];
        assert_eq!(unistd::pipe(ends.as_mut_ptr()), 0);
        let mut thread = core::ptr::null_mut();
        assert_eq!(pthread_create(&mut thread, core::ptr::null(), reader, ends[0] as usize as *mut _), 0);
        let pid = unistd::fork();
        if pid == 0 {
            send(ends[1], &[42]);
            unistd::_exit(7);
        }
        assert!(pid > 0);
        let mut status = -1;
        assert_eq!(waitpid(pid, &mut status, 0), pid);
        assert_eq!(status, 7 << 8);
        assert_eq!(waitpid(pid, core::ptr::null_mut(), 0), -1);
        assert_eq!(relibc::platform::ERRNO.get(), ::syscall::ECHILD);
        let mut result = core::ptr::null_mut();
        assert_eq!(pthread_join(thread, &mut result), 0);
        assert_eq!(result.addr(), 42);
        assert_eq!(unistd::close(ends[1]), 0);
        assert_eq!(unistd::close(ends[0]), 0);
    });
}
