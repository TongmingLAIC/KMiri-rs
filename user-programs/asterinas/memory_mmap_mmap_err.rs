//! Asterinas, `memory/mmap/mmap_err.c`: the errors of `mmap`, `mremap`,
//! `munmap`, `mprotect`, `madvise` and `msync` for lengths, addresses, offsets
//! and flags that are zero, unaligned, too large or out of range. Where Linux
//! and Asterinas differ, the values are those of Asterinas. From `mmap_err.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const MREMAP: usize = 25;
const MSYNC: usize = 26;
const MADVISE: usize = 28;
const OPENAT: usize = 257;

// Errors.
const EPERM: isize = 1;
const ENOMEM: isize = 12;
const EFAULT: isize = 14;
const EEXIST: isize = 17;
const EINVAL: isize = 22;
const EOVERFLOW: isize = 75;
const EOPNOTSUPP: isize = 95;

// `open`, `mmap`, `mremap` and `madvise`.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_SHARED: usize = 0x01;
const MAP_PRIVATE: usize = 0x02;
const MAP_SHARED_VALIDATE: usize = 0x03;
const MAP_FIXED: usize = 0x10;
const MAP_ANONYMOUS: usize = 0x20;
const MAP_SYNC: usize = 0x8_0000;
const MAP_FIXED_NOREPLACE: usize = 0x10_0000;
const MREMAP_MAYMOVE: usize = 1;
const MREMAP_FIXED: usize = 2;
const MADV_NORMAL: usize = 0;

// `struct stat`: its size, and where `st_blksize` is.
const SIZEOF_STAT: usize = 144;
const ST_BLKSIZE: usize = 56;

/// `BUFSIZ`, the largest buffer of a stream.
const BUFSIZ: usize = 8192;

const PAGE_SIZE: usize = 4096;

/// The global variables of the test.
#[derive(Clone, Copy)]
struct Globals {
    mmap_min_addr: usize,
    valid_addr: usize,
    avail_addr: usize,
    fd: usize,
}

fn mmap(addr: usize, len: usize, prot: usize, flags: usize, fd: usize, offset: usize) -> isize {
    syscall(MMAP, &[addr, len, prot, flags, fd, offset])
}

/// `mmap` of anonymous private memory, with `fd` 0 and offset 0.
fn mmap_anon(addr: usize, len: usize, prot: usize, flags: usize) -> isize {
    mmap(addr, len, prot, MAP_PRIVATE | MAP_ANONYMOUS | flags, 0, 0)
}

fn mremap(addr: usize, old_len: usize, new_len: usize, flags: usize) -> isize {
    syscall(MREMAP, &[addr, old_len, new_len, flags])
}

fn munmap(addr: usize, len: usize) -> isize {
    syscall(MUNMAP, &[addr, len])
}

fn mprotect(addr: usize, len: usize, prot: usize) -> isize {
    syscall(MPROTECT, &[addr, len, prot])
}

fn madvise(addr: usize, len: usize, advice: usize) -> isize {
    syscall(MADVISE, &[addr, len, advice])
}

fn msync(addr: usize, len: usize, flags: usize) -> isize {
    syscall(MSYNC, &[addr, len, flags])
}

/// `fopen`, `fscanf(.., "%lu", ..)` and `fclose` of the file at `path`.
fn read_number(m: &mut User, path: &str) -> usize {
    let path = m.str(path);
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    assert!(fd >= 0, "fopen failed: errno={}", -fd);
    let fd = fd as usize;

    // The stream reads in blocks of the size that `fstat` gives.
    let statbuf = m.room::<u8>(SIZEOF_STAT);
    let blksize = if syscall(FSTAT, &[fd, statbuf.0]) == 0 {
        statbuf.field::<i64>(ST_BLKSIZE).load()
    } else {
        0
    };
    let block = if blksize > 0 && (blksize as usize) < BUFSIZ {
        blksize as usize
    } else {
        BUFSIZ
    };
    let buffer = m.room::<u8>(BUFSIZ);
    let n = syscall(READ, &[fd, buffer.0, block]);
    let mut value = 0;
    let mut digits = 0;
    while (digits as isize) < n && buffer.at(digits).load().is_ascii_digit() {
        value = value * 10 + usize::from(buffer.at(digits).load() - b'0');
        digits += 1;
    }
    // `fscanf` converted one item.
    assert!(digits > 0);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    value
}

/// `setup_init`: `mmap_min_addr`, one mapped page before three free ones, and
/// a descriptor of the program's own file.
fn setup_init(m: &mut User) -> Globals {
    let mmap_min_addr = read_number(m, "/proc/sys/vm/mmap_min_addr");

    let valid_addr = ok(mmap_anon(0, PAGE_SIZE * 4, PROT_READ, 0));

    let mut avail_addr = valid_addr + PAGE_SIZE;
    assert_eq!(munmap(avail_addr, PAGE_SIZE * 3), 0);
    avail_addr += PAGE_SIZE;

    let exe = m.str("/proc/self/exe");
    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, exe, O_RDONLY, 0]));

    Globals {
        mmap_min_addr,
        valid_addr,
        avail_addr,
        fd,
    }
}

fn test_overflow_len(g: Globals) {
    let valid = g.valid_addr;
    let len = !1usize;
    assert_eq!(mmap_anon(valid, len, PROT_READ, 0), -ENOMEM);
    assert_eq!(mmap_anon(valid, len, PROT_READ, MAP_FIXED), -ENOMEM);
    assert_eq!(mremap(valid, len, PAGE_SIZE, 0), -EINVAL);
    assert_eq!(mremap(valid, len, PAGE_SIZE, MREMAP_MAYMOVE), -EINVAL);
    assert_eq!(mremap(valid, PAGE_SIZE, len, 0), -EINVAL);
    assert_eq!(mremap(valid, PAGE_SIZE, len, MREMAP_MAYMOVE), -EINVAL);
    assert_eq!(munmap(valid, len), -EINVAL);
    assert_eq!(mprotect(valid, len, PROT_READ), -ENOMEM);
    assert_eq!(madvise(valid, len, MADV_NORMAL), -EINVAL);
    // Linux "aligns up" this length to zero, and succeeds. Asterinas does not.
    assert_eq!(msync(valid, len, 0), -ENOMEM);
}

fn test_zero_len(g: Globals) {
    let valid = g.valid_addr;
    assert_eq!(mmap_anon(valid, 0, PROT_READ, 0), -EINVAL);
    assert_eq!(mmap_anon(valid, 0, PROT_READ, MAP_FIXED), -EINVAL);
    assert_eq!(mremap(valid, 0, PAGE_SIZE, 0), -EINVAL);
    assert_eq!(mremap(valid, 0, PAGE_SIZE, MREMAP_MAYMOVE), -EINVAL);
    assert_eq!(mremap(valid, PAGE_SIZE, 0, 0), -EINVAL);
    assert_eq!(mremap(valid, PAGE_SIZE, 0, MREMAP_MAYMOVE), -EINVAL);
    assert_eq!(munmap(valid, 0), -EINVAL);
    assert_eq!(mprotect(valid, 0, PROT_READ), 0);
    assert_eq!(madvise(valid, 0, MADV_NORMAL), 0);
    assert_eq!(msync(valid, 0, 0), 0);
}

fn test_overflow_addr(g: Globals) {
    let valid = g.valid_addr;
    let exact_len = valid.wrapping_neg();

    for diff in -1isize..=1 {
        let len = exact_len.wrapping_add_signed(diff);

        assert_eq!(mmap_anon(valid, len, PROT_READ, 0), -ENOMEM);
        assert_eq!(mmap_anon(valid, len, PROT_READ, MAP_FIXED), -ENOMEM);
        assert_eq!(mremap(valid, len, PAGE_SIZE, 0), -EINVAL);
        assert_eq!(mremap(valid, len, PAGE_SIZE, MREMAP_MAYMOVE), -EINVAL);
        assert_eq!(mremap(valid, PAGE_SIZE, len, 0), -EINVAL);
        // Asterinas returns `ENOMEM` here, unlike the error that the test
        // expects of Linux.
        assert_eq!(mremap(valid, PAGE_SIZE, len, MREMAP_MAYMOVE), -ENOMEM);
        assert_eq!(munmap(valid, len), -EINVAL);
        assert_eq!(mprotect(valid, len, PROT_READ), -ENOMEM);
        assert_eq!(madvise(valid, len, MADV_NORMAL), -EINVAL);
        assert_eq!(msync(valid, len, 0), -ENOMEM);
    }
}

fn test_underflow_addr(g: Globals) {
    let addr = PAGE_SIZE;

    // `mmap` without `MAP_FIXED`. The hint address is rounded to
    // `mmap_min_addr`, unless it is in the first page, in which case the hint
    // is ignored.
    let addr2 = ok(mmap_anon(addr, PAGE_SIZE, PROT_READ, 0));
    assert_eq!(addr2, g.mmap_min_addr);
    assert_eq!(munmap(addr2, PAGE_SIZE), 0);
    let addr2 = ok(mmap_anon(addr + 1, PAGE_SIZE, PROT_READ, 0));
    assert_eq!(addr2, g.mmap_min_addr);
    assert_eq!(munmap(addr2, PAGE_SIZE), 0);
    let addr2 = ok(mmap_anon(addr - 1, PAGE_SIZE, PROT_READ, 0));
    assert_ne!(addr2, g.mmap_min_addr);
    assert_eq!(munmap(addr2, PAGE_SIZE), 0);

    assert_eq!(mmap_anon(addr, PAGE_SIZE, PROT_READ, MAP_FIXED), -EPERM);
    assert_eq!(mremap(addr, PAGE_SIZE, PAGE_SIZE, 0), -EFAULT);
    assert_eq!(mremap(addr, PAGE_SIZE, PAGE_SIZE, MREMAP_MAYMOVE), -EFAULT);
    assert_eq!(
        syscall(
            MREMAP,
            &[g.valid_addr, PAGE_SIZE, PAGE_SIZE, MREMAP_FIXED, addr]
        ),
        -EINVAL
    );
    assert_eq!(munmap(addr, PAGE_SIZE), 0);
    assert_eq!(mprotect(addr, PAGE_SIZE, PROT_READ), -ENOMEM);
    assert_eq!(madvise(addr, PAGE_SIZE, MADV_NORMAL), -ENOMEM);
    assert_eq!(msync(addr, PAGE_SIZE, 0), -ENOMEM);
}

fn test_unaligned_addr(g: Globals) {
    let valid = g.valid_addr;
    let avail = g.avail_addr;

    // `mmap` without `MAP_FIXED`. The hint address need not be page-aligned
    // and is rounded down to a page boundary. It is ignored if there are
    // conflicting mappings.
    let addr = ok(mmap_anon(valid + 1, PAGE_SIZE, PROT_READ, 0));
    assert_ne!(addr, valid);
    assert_eq!(munmap(addr, PAGE_SIZE), 0);
    let addr = ok(mmap_anon(avail + 1, PAGE_SIZE, PROT_READ, 0));
    assert_eq!(addr, avail);
    assert_eq!(munmap(addr, PAGE_SIZE), 0);
    let addr = ok(mmap_anon(avail + (PAGE_SIZE - 1), PAGE_SIZE, PROT_READ, 0));
    assert_eq!(addr, avail);
    assert_eq!(munmap(addr, PAGE_SIZE), 0);

    assert_eq!(
        mmap_anon(valid + 1, PAGE_SIZE, PROT_READ, MAP_FIXED),
        -EINVAL
    );
    assert_eq!(mremap(valid + 1, PAGE_SIZE, PAGE_SIZE, 0), -EINVAL);
    assert_eq!(
        mremap(valid + 1, PAGE_SIZE, PAGE_SIZE, MREMAP_MAYMOVE),
        -EINVAL
    );
    assert_eq!(
        syscall(
            MREMAP,
            &[valid, PAGE_SIZE, PAGE_SIZE, MREMAP_FIXED, valid + 1]
        ),
        -EINVAL
    );
    assert_eq!(munmap(valid + 1, PAGE_SIZE), -EINVAL);
    assert_eq!(mprotect(valid + 1, PAGE_SIZE, PROT_READ), -EINVAL);
    assert_eq!(madvise(valid + 1, PAGE_SIZE, MADV_NORMAL), -EINVAL);
    assert_eq!(msync(valid + 1, PAGE_SIZE, 0), -EINVAL);
}

fn test_kernel_addr(g: Globals) {
    let addr = 0xffff_ffff_ffff_0000usize;

    // Some applications, gVisor for one, probe the largest mappable address by
    // whether an unaligned large address gives `ENOMEM` or `EINVAL`. It must be
    // `ENOMEM`, even if the address is not page-aligned.
    for addr in [addr + 1, addr, addr - 1] {
        assert_eq!(mmap_anon(addr, 512, PROT_NONE, MAP_FIXED), -ENOMEM);
    }

    for addr in [g.valid_addr + 1, g.valid_addr - 1] {
        assert_eq!(mmap_anon(addr, 512, PROT_NONE, MAP_FIXED), -EINVAL);
    }
}

/// `test_overflow_offset`: an offset near the end of the range overflows for a
/// file, and is ignored for anonymous memory.
///
/// `test_unaligned_offset`, which comes next in the C, is left out: its two
/// `mmap`s have offsets that are not multiples of the page size, which the C
/// library refuses with `EINVAL` itself. No system call is made.
fn test_overflow_offset(g: Globals) {
    let offset = PAGE_SIZE.wrapping_neg() - PAGE_SIZE;
    let Globals { valid_addr, fd, .. } = g;

    for i in -1isize..=1 {
        let one = PAGE_SIZE.wrapping_add_signed(i);
        let two = (PAGE_SIZE * 2).wrapping_add_signed(i);
        for len in [one, two] {
            assert_eq!(
                mmap(valid_addr, len, PROT_READ, MAP_PRIVATE, fd, offset),
                -EOVERFLOW
            );
        }

        for len in [one, two] {
            let addr = ok(mmap(
                valid_addr,
                len,
                PROT_READ,
                MAP_PRIVATE | MAP_ANONYMOUS,
                fd,
                offset,
            ));
            assert_eq!(munmap(addr, len), 0);
        }
    }
}

fn test_mmap_flags(g: Globals) {
    let Globals {
        valid_addr,
        avail_addr,
        fd,
        ..
    } = g;
    let map = |addr, flags| mmap(addr, PAGE_SIZE, PROT_READ, flags, fd, 0);

    let addr = ok(map(0, MAP_SHARED | MAP_SYNC));
    assert_eq!(munmap(addr, PAGE_SIZE), 0);

    assert_eq!(map(0, MAP_SYNC), -EINVAL);
    assert_eq!(map(0, MAP_SHARED_VALIDATE | MAP_SYNC), -EOPNOTSUPP);
    assert_eq!(
        map(avail_addr, MAP_SHARED_VALIDATE | MAP_FIXED_NOREPLACE),
        -EOPNOTSUPP
    );
    assert_eq!(map(valid_addr, MAP_SHARED | MAP_FIXED_NOREPLACE), -EEXIST);
    assert_eq!(
        mmap(
            0,
            PAGE_SIZE,
            PROT_READ | PROT_WRITE,
            MAP_SHARED_VALIDATE | MAP_ANONYMOUS,
            usize::MAX,
            0
        ),
        -EINVAL
    );
}

/// `setup_cleanup`.
fn setup_cleanup(g: Globals) {
    assert_eq!(munmap(g.valid_addr, PAGE_SIZE), 0);
    assert_eq!(syscall(CLOSE, &[g.fd]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let g = setup_init(&mut m);
    test_overflow_len(g);
    test_zero_len(g);
    test_overflow_addr(g);
    test_underflow_addr(g);
    test_unaligned_addr(g);
    test_kernel_addr(g);
    test_overflow_offset(g);
    test_mmap_flags(g);
    setup_cleanup(g);
    exit_group(0)
}
