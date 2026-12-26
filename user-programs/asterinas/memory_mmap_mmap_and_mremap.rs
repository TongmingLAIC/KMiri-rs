//! Asterinas, `memory/mmap/mmap_and_mremap.c`: `mremap` checks its arguments,
//! grows and moves mappings, anonymous and of files, merged from pieces, and
//! with `MREMAP_DONTUNMAP` leaves the old range mapped. From
//! `mmap_and_mremap.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const WRITE: usize = 1;
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MUNMAP: usize = 11;
const MREMAP: usize = 25;
const FTRUNCATE: usize = 77;
const UNLINK: usize = 87;
const OPENAT: usize = 257;

// Errors.
const ENOMEM: isize = 12;
const EFAULT: isize = 14;
const EINVAL: isize = 22;

// `open`, `mmap` and `mremap`.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_RDWR: usize = 0o2;
const O_CREAT: usize = 0o100;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_SHARED: usize = 0x01;
const MAP_PRIVATE: usize = 0x02;
const MAP_FIXED: usize = 0x10;
const MAP_ANONYMOUS: usize = 0x20;
const MREMAP_MAYMOVE: usize = 1;
const MREMAP_FIXED: usize = 2;
const MREMAP_DONTUNMAP: usize = 4;
/// `~0` as the `int` of the flags.
const ALL_FLAGS: usize = 0xffff_ffff;

const PAGE_SIZE: usize = 4096;
const RW: usize = PROT_READ | PROT_WRITE;

/// `content`, with its 0.
const CONTENT: &[u8] = b"kjfkljk*wigo&h\0";

/// `mmap`, which must succeed.
fn mmap(addr: usize, len: usize, prot: usize, flags: usize, fd: usize, offset: usize) -> usize {
    ok(syscall(MMAP, &[addr, len, prot, flags, fd, offset]))
}

/// A new readable and writable anonymous mapping, wherever the kernel puts it.
fn mmap_anon(len: usize) -> usize {
    mmap(0, len, RW, MAP_PRIVATE | MAP_ANONYMOUS, usize::MAX, 0)
}

/// The same at `addr`.
fn mmap_anon_fixed(addr: usize, len: usize) -> usize {
    mmap(
        addr,
        len,
        RW,
        MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED,
        usize::MAX,
        0,
    )
}

fn mremap(addr: usize, old_len: usize, new_len: usize, flags: usize, new_addr: usize) -> isize {
    syscall(MREMAP, &[addr, old_len, new_len, flags, new_addr])
}

fn munmap(addr: usize, len: usize) {
    assert_eq!(syscall(MUNMAP, &[addr, len]), 0);
}

/// The bytes of user memory at `addr`.
fn bytes(addr: usize) -> UPtr<u8> {
    UPtr::new(addr)
}

fn test_mremap() {
    let addr = mmap_anon(5 * PAGE_SIZE);
    munmap(addr + 2 * PAGE_SIZE, PAGE_SIZE);

    // The old address is not page-aligned.
    assert_eq!(mremap(addr + 1, PAGE_SIZE, PAGE_SIZE, 0, 0), -EINVAL);

    // The old size or the new size is not page-aligned.
    assert_eq!(mremap(addr, 1, PAGE_SIZE, 0, 0), addr as isize);
    assert_eq!(mremap(addr, PAGE_SIZE, 1, 0, 0), addr as isize);

    let may_move_fixed = MREMAP_MAYMOVE | MREMAP_FIXED;
    // The new address is not page-aligned.
    assert_eq!(
        mremap(
            addr,
            PAGE_SIZE,
            PAGE_SIZE,
            may_move_fixed,
            addr + 2 * PAGE_SIZE + 1
        ),
        -EINVAL
    );

    // The flags or the combination of the flags is invalid.
    for flags in [MREMAP_FIXED, ALL_FLAGS] {
        assert_eq!(
            mremap(addr, PAGE_SIZE, PAGE_SIZE, flags, addr + 2 * PAGE_SIZE),
            -EINVAL
        );
    }

    // Copying a private mapping should not be allowed. See the "BUGS" section of
    // the manual page of `mremap`.
    assert_eq!(mremap(addr, 0, PAGE_SIZE, 0, 0), -EINVAL);

    // There is not enough room to expand the mapping.
    assert_eq!(mremap(addr, PAGE_SIZE, 2 * PAGE_SIZE, 0, 0), -ENOMEM);

    let hole = addr + 2 * PAGE_SIZE;

    // There is no mapping at the old address.
    assert_eq!(mremap(hole, 2 * PAGE_SIZE, PAGE_SIZE, 0, 0), -EFAULT);
    assert_eq!(
        mremap(hole, 2 * PAGE_SIZE, PAGE_SIZE, MREMAP_MAYMOVE, 0),
        -EFAULT
    );
    assert_eq!(
        mremap(hole, 2 * PAGE_SIZE, PAGE_SIZE, may_move_fixed, addr),
        -EFAULT
    );
    // The new address is checked before the old mapping is looked up.
    assert_eq!(
        mremap(hole, PAGE_SIZE, PAGE_SIZE, may_move_fixed, hole + 1),
        -EINVAL
    );

    munmap(addr, 5 * PAGE_SIZE);
}

fn test_mmap_and_mremap() {
    let addr = mmap_anon(3 * PAGE_SIZE);
    munmap(addr, 3 * PAGE_SIZE);

    let addr = mmap_anon_fixed(addr, PAGE_SIZE);
    bytes(addr).put(CONTENT);

    let addr2 = mmap_anon_fixed(addr + 2 * PAGE_SIZE, PAGE_SIZE);

    let new_addr = ok(mremap(addr, PAGE_SIZE, 3 * PAGE_SIZE, MREMAP_MAYMOVE, 0));

    // The mapping at the old address does not exist any more.
    assert_eq!(mremap(addr, PAGE_SIZE, PAGE_SIZE, 0, 0), -EFAULT);

    assert!(bytes(new_addr).holds(CONTENT));
    bytes(new_addr + PAGE_SIZE).put(b"Writing to page 2 (new)\0");
    bytes(new_addr + 2 * PAGE_SIZE).put(b"Writing to page 3 (new)\0");

    munmap(new_addr, 3 * PAGE_SIZE);
    munmap(addr2, PAGE_SIZE);
}

fn test_mmap_and_mremap_fixed() {
    let addr1 = mmap_anon(PAGE_SIZE * 2);
    bytes(addr1).put(CONTENT);

    // Unmap a target region, so that we know that it is free.
    let addr2 = addr1 + PAGE_SIZE;
    munmap(addr2, PAGE_SIZE);

    let may_move_fixed = MREMAP_MAYMOVE | MREMAP_FIXED;
    // Remap from the first address to the second address.
    assert_eq!(
        mremap(addr1, PAGE_SIZE, PAGE_SIZE, may_move_fixed, addr2),
        addr2 as isize
    );
    assert!(bytes(addr2).holds(CONTENT));

    // Remap from the second address to the first address.
    assert_eq!(
        mremap(addr2, PAGE_SIZE, PAGE_SIZE, may_move_fixed, addr1),
        addr1 as isize
    );
    assert!(bytes(addr1).holds(CONTENT));

    munmap(addr1, PAGE_SIZE);
}

fn test_mmap_and_mremap_auto_merge_anon() {
    let addr = mmap_anon(6 * PAGE_SIZE);
    munmap(addr, 6 * PAGE_SIZE);

    mmap_anon_fixed(addr, PAGE_SIZE);
    bytes(addr).put(CONTENT);
    mmap_anon_fixed(addr + 2 * PAGE_SIZE, PAGE_SIZE);
    mmap_anon_fixed(addr + PAGE_SIZE, PAGE_SIZE);

    let new_addr = ok(mremap(
        addr,
        3 * PAGE_SIZE,
        3 * PAGE_SIZE,
        MREMAP_MAYMOVE | MREMAP_FIXED,
        addr + 3 * PAGE_SIZE,
    ));
    assert!(bytes(new_addr).holds(CONTENT));
    munmap(new_addr, 3 * PAGE_SIZE);
}

fn test_mmap_and_mremap_auto_merge_file(m: &mut User) {
    let filename = m.str("mremap_test_file");
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, filename, O_CREAT | O_RDWR, 0o600],
    ));
    assert_eq!(syscall(FTRUNCATE, &[fd, 6 * PAGE_SIZE]), 0);

    let addr = mmap(0, 6 * PAGE_SIZE, RW, MAP_PRIVATE, fd, 0);
    munmap(addr, 6 * PAGE_SIZE);

    let map_page = |page: usize| {
        mmap(
            addr + page * PAGE_SIZE,
            PAGE_SIZE,
            RW,
            MAP_PRIVATE | MAP_FIXED,
            fd,
            page * PAGE_SIZE,
        )
    };
    map_page(0);
    bytes(addr).put(CONTENT);
    map_page(2);
    map_page(1);

    let new_addr = ok(mremap(
        addr,
        3 * PAGE_SIZE,
        3 * PAGE_SIZE,
        MREMAP_MAYMOVE | MREMAP_FIXED,
        addr + 3 * PAGE_SIZE,
    ));
    assert!(bytes(new_addr).holds(CONTENT));
    munmap(new_addr, 3 * PAGE_SIZE);

    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(syscall(UNLINK, &[filename]), 0);
}

fn test_mremap_may_fail_after_unmap(m: &mut User) {
    let shell = m.str("/bin/sh");
    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, shell, O_RDONLY, 0]));
    let addr = mmap(0, 5 * PAGE_SIZE, PROT_READ, MAP_SHARED, fd, 0);
    munmap(addr + PAGE_SIZE, 4 * PAGE_SIZE);
    assert_eq!(
        mmap_anon_fixed(addr + PAGE_SIZE, 4 * PAGE_SIZE),
        addr + PAGE_SIZE
    );
    assert_eq!(syscall(CLOSE, &[fd]), 0);

    // Shared, Anonymous, Anonymous, Anonymous, Anonymous
    // [ Page 1-3: source         ] [ Page 4-5: target  ]
    //
    // This `mremap` fails because pages 1 and 2 are of different types.
    // However, it still shrinks the source mapping and clears the target
    // mapping, so pages 3, 4 and 5 are unmapped.
    assert_eq!(
        mremap(
            addr,
            3 * PAGE_SIZE,
            2 * PAGE_SIZE,
            MREMAP_MAYMOVE | MREMAP_FIXED,
            addr + 3 * PAGE_SIZE
        ),
        -EFAULT
    );
    // Pages 1 and 2 still exist.
    for page in [addr, addr + PAGE_SIZE] {
        assert_eq!(mremap(page, PAGE_SIZE, PAGE_SIZE, 0, 0), page as isize);
    }
    // Pages 3, 4 and 5 do not exist any more.
    for i in 2..5 {
        assert_eq!(
            mremap(addr + i * PAGE_SIZE, PAGE_SIZE, PAGE_SIZE, 0, 0),
            -EFAULT
        );
    }

    munmap(addr, 5 * PAGE_SIZE);
}

fn test_mremap_fails_before_unmap() {
    let addr = mmap_anon(4 * PAGE_SIZE);
    for i in 0..4 {
        bytes(addr + i * PAGE_SIZE).store(b'a' + i as u8);
    }

    // Each `mremap` below would shrink the source mapping to one page, but it
    // fails because of the new address before it unmaps anything: the new range
    // overlaps the source range, though not its first page; the new address is
    // not page-aligned; the new range is not in user space.
    for new_addr in [
        addr + 2 * PAGE_SIZE,
        addr + 4 * PAGE_SIZE + 1,
        0xffff_8000_0000_0000,
    ] {
        assert_eq!(
            mremap(
                addr,
                4 * PAGE_SIZE,
                PAGE_SIZE,
                MREMAP_MAYMOVE | MREMAP_FIXED,
                new_addr
            ),
            -EINVAL
        );
    }

    // All four pages still exist and keep their contents.
    for i in 0..4 {
        let page = addr + i * PAGE_SIZE;

        assert_eq!(mremap(page, PAGE_SIZE, PAGE_SIZE, 0, 0), page as isize);
        assert_eq!(bytes(page).load(), b'a' + i as u8);
    }

    munmap(addr, 4 * PAGE_SIZE);
}

fn test_mremap_dontunmap() {
    let old_addr = mmap_anon(PAGE_SIZE);
    bytes(old_addr).put(b"hello\0");

    let keep = MREMAP_MAYMOVE | MREMAP_DONTUNMAP;
    // `MREMAP_DONTUNMAP` without `MREMAP_MAYMOVE` should fail.
    assert_eq!(
        mremap(old_addr, PAGE_SIZE, PAGE_SIZE, MREMAP_DONTUNMAP, 0),
        -EINVAL
    );

    // `MREMAP_DONTUNMAP` with a different size should fail.
    assert_eq!(mremap(old_addr, PAGE_SIZE, 2 * PAGE_SIZE, keep, 0), -EINVAL);

    // `MREMAP_DONTUNMAP` with unaligned sizes that would align to the same page.
    assert_eq!(mremap(old_addr, 1, PAGE_SIZE, keep, 0), -EINVAL);

    // Basic `MREMAP_MAYMOVE | MREMAP_DONTUNMAP`.
    let new_addr = ok(mremap(old_addr, PAGE_SIZE, PAGE_SIZE, keep, 0));
    assert!(bytes(new_addr).holds(b"hello\0"));

    // The old address is still mapped (no `SIGSEGV`).
    assert_eq!(bytes(old_addr).load(), 0);
    assert_eq!(bytes(old_addr).at(1).load(), 0);

    // `MREMAP_DONTUNMAP | MREMAP_FIXED`: move to a given address, keep the old
    // mapping.
    let target = mmap_anon(PAGE_SIZE);
    munmap(target, PAGE_SIZE);
    bytes(new_addr).put(b"fixed\0");
    let fixed_new = ok(mremap(
        new_addr,
        PAGE_SIZE,
        PAGE_SIZE,
        keep | MREMAP_FIXED,
        target,
    ));
    assert_eq!(fixed_new, target);
    assert!(bytes(fixed_new).holds(b"fixed\0"));

    munmap(old_addr, PAGE_SIZE);
    munmap(fixed_new, PAGE_SIZE);
}

/// `MREMAP_DONTUNMAP` where the old size is smaller than the whole mapping.
fn test_mremap_dontunmap_trim() {
    let addr = mmap_anon(3 * PAGE_SIZE);
    bytes(addr).put(b"left\0");
    bytes(addr + PAGE_SIZE).put(b"middle\0");
    bytes(addr + 2 * PAGE_SIZE).put(b"right\0");

    // Move only the middle page.
    let new_addr = ok(mremap(
        addr + PAGE_SIZE,
        PAGE_SIZE,
        PAGE_SIZE,
        MREMAP_MAYMOVE | MREMAP_DONTUNMAP,
        0,
    ));
    assert!(bytes(new_addr).holds(b"middle\0"));

    // The old address range is still mapped and reads as zero.
    assert_eq!(bytes(addr + PAGE_SIZE).load(), 0);

    // The left and right pages are untouched.
    assert!(bytes(addr).holds(b"left\0"));
    assert!(bytes(addr + 2 * PAGE_SIZE).holds(b"right\0"));

    munmap(new_addr, PAGE_SIZE);
    munmap(addr, 3 * PAGE_SIZE);
}

fn test_mremap_dontunmap_file_backed(m: &mut User) {
    let filename = m.str("mremap_dontunmap_file");
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, filename, O_CREAT | O_RDWR, 0o600],
    ));
    let content = m.bytes(b"filecontent");
    assert_eq!(syscall(WRITE, &[fd, content.0, 11]), 11);

    let addr = mmap(0, PAGE_SIZE, RW, MAP_PRIVATE, fd, 0);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    bytes(addr).put(b"filecontent\0");

    // File-backed `DONTUNMAP`: move the pages, keep the old file-backed mapping.
    let new_addr = ok(mremap(
        addr,
        PAGE_SIZE,
        PAGE_SIZE,
        MREMAP_MAYMOVE | MREMAP_DONTUNMAP,
        0,
    ));
    assert!(bytes(new_addr).holds(b"filecontent\0"));

    // The old address is still a file-backed mapping, and reading it reads from
    // the page cache of the file.
    let mut buf = [0u8; 12];
    bytes(addr).get(&mut buf[..11]);
    assert_eq!(&buf, b"filecontent\0");

    munmap(new_addr, PAGE_SIZE);
    munmap(addr, PAGE_SIZE);
    munmap(new_addr, PAGE_SIZE);
    assert_eq!(syscall(UNLINK, &[filename]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    test_mremap();
    test_mmap_and_mremap();
    test_mmap_and_mremap_fixed();
    test_mmap_and_mremap_auto_merge_anon();
    test_mmap_and_mremap_auto_merge_file(&mut m);
    test_mremap_may_fail_after_unmap(&mut m);
    test_mremap_fails_before_unmap();
    test_mremap_dontunmap();
    test_mremap_dontunmap_trim();
    test_mremap_dontunmap_file_backed(&mut m);
    exit_group(0)
}
