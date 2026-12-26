//! Asterinas, `memory/mmap/rev_map_tmpfs.c`: the reverse mappings between a
//! file and its mappings, with the file on tmpfs. A store through a shared
//! mapping must be what `pread` reads, a `pwrite` must be what a load through
//! the mapping reads, an `mprotect` must not lose the page's dirty state, and
//! `ftruncate` must remove the mapped pages of a shared mapping, while the COWed
//! page of a private one stays (on Asterinas; Linux removes it too). The test
//! cases are in `rev_map_common.h`, which the file includes.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const OPENAT: usize = 257;
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const PREAD64: usize = 17;
const PWRITE64: usize = 18;
const WAIT4: usize = 61;
const FTRUNCATE: usize = 77;
const UNLINK: usize = 87;

// `open`, `mmap`, `wait`, and errors.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 0x2;
const O_CREAT: usize = 0x40;
const O_TRUNC: usize = 0x200;
const O_DIRECT: usize = 0x4000;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const PROT_EXEC: usize = 4;
const MAP_SHARED: usize = 1;
const MAP_PRIVATE: usize = 2;
const EFAULT: isize = 14;

// Asterinas ends with `SIGSEGV` a process that touches a page which a truncate
// removed; `check_page_does_not_exist` asks for it.
const SIGSEGV: i32 = 11;

const PAGE: usize = 4096;
const TEST_FILE: &str = "/tmp/test_rev_map";

/// The file-scope variables of the C program: the descriptor of the test file,
/// its two-page shared mapping, and the two page buffers that the tests
/// compare.
#[derive(Clone, Copy)]
struct Globals {
    fd: usize,
    mapped_buf: UPtr<u8>,
    read_buf: UPtr<u8>,
    expected_buf: UPtr<u8>,
}

/// The page at `ptr`, as `memcmp` reads it.
fn page(ptr: UPtr<u8>) -> [u8; PAGE] {
    ptr.field::<[u8; PAGE]>(0).load()
}

/// `strcmp(ptr, s) == 0`, where `s` is a C string with its final 0.
fn strcmp_eq(ptr: UPtr<u8>, s: &[u8]) -> bool {
    let mut i = 0;
    loop {
        let byte = ptr.at(i).load();
        if byte != s[i] {
            return false;
        }
        if byte == 0 {
            return true;
        }
        i += 1;
    }
}

fn wifsignaled(status: i32) -> bool {
    !matches!(status & 0x7f, 0 | 0x7f)
}

fn wtermsig(status: i32) -> i32 {
    status & 0x7f
}

/// `setup_open`: the two page-aligned buffers, the test file, its shared
/// mapping, and the length of the file.
fn setup_open(m: &mut User) -> Globals {
    // `read_buf` and `expected_buf` are aligned to the page in C, so they come
    // first, where the memory of `User` still starts at a page.
    let read_buf = m.room::<u8>(PAGE);
    let expected_buf = m.room::<u8>(PAGE);

    let path = m.str(TEST_FILE);
    let fd = syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            path,
            O_RDWR | O_CREAT | O_TRUNC | O_DIRECT,
            0o644,
        ],
    );
    assert!(fd >= 0);
    let fd = fd as usize;

    let mapped_buf = UPtr::<u8>::new(ok(syscall(
        MMAP,
        &[0, 2 * PAGE, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0],
    )));

    assert_eq!(syscall(FTRUNCATE, &[fd, 2 * PAGE]), 0);

    Globals {
        fd,
        mapped_buf,
        read_buf,
        expected_buf,
    }
}

/// `memory_write_then_syscall_read`: what the program stores through the
/// mapping, `pread` reads back.
fn memory_write_then_syscall_read(g: &Globals) {
    g.mapped_buf.at(3).put(b"hello\0");
    g.expected_buf.at(3).put(b"hello\0");

    assert_eq!(
        syscall(PREAD64, &[g.fd, g.read_buf.0, PAGE, 0]),
        PAGE as isize
    );
    assert!(page(g.read_buf) == page(g.expected_buf));
    assert!(page(g.mapped_buf) == page(g.expected_buf));
}

/// `syscall_write_then_memory_read`: what the program writes with `pwrite`, a
/// load through the mapping reads back.
fn syscall_write_then_memory_read(g: &Globals) {
    g.expected_buf.at(6).put(b"world\0");
    assert_eq!(
        syscall(PWRITE64, &[g.fd, g.expected_buf.0, PAGE, 0]),
        PAGE as isize
    );

    assert!(page(g.mapped_buf) == page(g.expected_buf));

    assert_eq!(
        syscall(PREAD64, &[g.fd, g.read_buf.0, PAGE, 0]),
        PAGE as isize
    );
    assert!(page(g.read_buf) == page(g.expected_buf));
}

/// `memory_write_after_mprotect`: a store after `mprotect` is still dirty, so
/// `pread` sees it.
fn memory_write_after_mprotect(g: &Globals) {
    assert_eq!(
        syscall(
            MPROTECT,
            &[g.mapped_buf.0, PAGE, PROT_READ | PROT_WRITE | PROT_EXEC]
        ),
        0
    );
    g.mapped_buf.at(9).put(b"protected\0");
    g.expected_buf.at(9).put(b"protected\0");

    assert_eq!(
        syscall(PREAD64, &[g.fd, g.read_buf.0, PAGE, 0]),
        PAGE as isize
    );
    assert!(page(g.read_buf) == page(g.expected_buf));
    assert!(page(g.mapped_buf) == page(g.expected_buf));
}

/// `check_page_does_not_exist`: a child stores through `ptr`; the page that a
/// truncate removed ends the child with `SIGSEGV` on Asterinas, and the parent,
/// who has waited for it, reports success.
fn check_page_does_not_exist(m: &mut User, ptr: UPtr<u8>) -> isize {
    let child = fork_tid(m.room::<u32>(1), move || {
        ptr.store(1);
        1
    });
    assert!(child >= 0);

    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[usize::MAX, status.0, 0, 0]), child);
    let status = status.load();

    if wifsignaled(status) && wtermsig(status) == SIGSEGV {
        0
    } else {
        -EFAULT
    }
}

/// `truncate_mapped_pages`: truncating the file removes the pages of its
/// shared mapping, and the page that the file gets back is a zero page.
fn truncate_mapped_pages(m: &mut User, g: &Globals) {
    g.mapped_buf.at(PAGE).put(b"hello, world\0");

    assert_eq!(syscall(FTRUNCATE, &[g.fd, PAGE]), 0);
    assert_eq!(check_page_does_not_exist(m, g.mapped_buf.at(PAGE)), 0);

    assert_eq!(syscall(FTRUNCATE, &[g.fd, 2 * PAGE]), 0);
    assert_eq!(g.mapped_buf.at(PAGE).load(), 0);
}

/// `truncate_cowed_pages`: a private mapping shares the file's pages until it
/// writes to one, and Asterinas keeps that COWed page when the file is
/// truncated.
fn truncate_cowed_pages(m: &mut User) {
    let path = m.str(TEST_FILE);
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDWR]);
    assert!(fd >= 0);
    let fd = fd as usize;

    let private_buf = UPtr::<u8>::new(ok(syscall(
        MMAP,
        &[0, 2 * PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, 0],
    )));

    let hello = m.bytes(b"hello\0");
    let world = m.bytes(b"world\0");
    let foofoobarbar = m.bytes(b"foofoobarbar");

    // The page shares. Nothing is written yet, so there are no COWs.
    assert_eq!(syscall(PWRITE64, &[fd, hello.0, 6, PAGE]), 6);
    assert!(strcmp_eq(private_buf.at(PAGE), b"hello\0"));

    // This ensures that the page shares.
    assert_eq!(syscall(PWRITE64, &[fd, world.0, 6, PAGE]), 6);
    assert!(strcmp_eq(private_buf.at(PAGE), b"world\0"));

    // Now COWs happen.
    private_buf.at(PAGE).put(b"deadbeef\0");
    assert_eq!(syscall(PWRITE64, &[fd, foofoobarbar.0, 12, PAGE]), 12);
    assert!(strcmp_eq(private_buf.at(PAGE), b"deadbeef\0"));

    // Asterinas builds reverse mappings only for shared mappings, so the
    // COWed page survives the truncation.
    assert_eq!(syscall(FTRUNCATE, &[fd, PAGE]), 0);
    assert!(strcmp_eq(private_buf.at(PAGE), b"deadbeef\0"));

    assert_eq!(syscall(MUNMAP, &[private_buf.0, 2 * PAGE]), 0);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `setup_cleanup`: the shared mapping, the descriptor, and the file.
fn setup_cleanup(m: &mut User, g: &Globals) {
    assert_eq!(syscall(MUNMAP, &[g.mapped_buf.0, 2 * PAGE]), 0);
    assert_eq!(syscall(CLOSE, &[g.fd]), 0);
    let path = m.str(TEST_FILE);
    assert_eq!(syscall(UNLINK, &[path]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let g = setup_open(&mut m);
    memory_write_then_syscall_read(&g);
    syscall_write_then_memory_read(&g);
    memory_write_after_mprotect(&g);
    truncate_mapped_pages(&mut m, &g);
    truncate_cowed_pages(&mut m);
    setup_cleanup(&mut m, &g);
    exit_group(0)
}
