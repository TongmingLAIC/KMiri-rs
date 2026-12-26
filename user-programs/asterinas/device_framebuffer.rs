//! Asterinas, `device/framebuffer.c`: the framebuffer device. The setup opens
//! `/dev/fb0` and reads its fixed and variable screen information; the tests
//! write a color map and read it back, reject an invalid one with `EINVAL`,
//! write past the end of the framebuffer and get `ENOSPC` without changing the
//! last byte, reject a private device mapping with `EINVAL`, and map the device
//! shared, protect it, remap it and let a child write through the mapping.
//! From `framebuffer.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const IOCTL: usize = 16;
const MREMAP: usize = 25;
const WAIT4: usize = 61;
const OPENAT: usize = 257;

// The errors of the test.
const ENOENT: isize = 2;
const ENXIO: isize = 6;
const ENODEV: isize = 19;
const EINVAL: isize = 22;
const ENOSPC: isize = 28;

// The flags of `open`, `mmap` and `lseek`.
const O_RDWR: usize = 2;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_SHARED: usize = 1;
const MAP_PRIVATE: usize = 2;
const MREMAP_MAYMOVE: usize = 1;
const SEEK_SET: usize = 0;
const AT_FDCWD: isize = -100;
const STDERR: usize = 2;

// `struct fb_fix_screeninfo`: `smem_len` lies at this offset.
const FIX_SCREENINFO_SIZE: usize = 80;
const FIX_SMEM_LEN: usize = 24;
// `struct fb_var_screeninfo`: `xres` is its first field.
const VAR_SCREENINFO_SIZE: usize = 160;
const VAR_XRES: usize = 0;
// `struct fb_cmap`.
const CMAP_SIZE: usize = 40;
const CMAP_START: usize = 0;
const CMAP_LEN_OFF: usize = 4;
const CMAP_RED: usize = 8;
const CMAP_GREEN: usize = 16;
const CMAP_BLUE: usize = 24;
const CMAP_TRANSP: usize = 32;

// The ioctls of the framebuffer.
const FBIOGET_VSCREENINFO: usize = 0x4600;
const FBIOGET_FSCREENINFO: usize = 0x4602;
const FBIOGETCMAP: usize = 0x4604;
const FBIOPUTCMAP: usize = 0x4605;

const PAGE_SIZE: usize = 4096;
const CMAP_LEN: usize = 4;
const SIGSEGV: i32 = 11;

/// `WIFEXITED(status)`.
fn wifexited(status: i32) -> bool {
    status & 0x7f == 0
}

/// `WEXITSTATUS(status)`.
fn wexitstatus(status: i32) -> i32 {
    (status >> 8) & 0xff
}

/// `WIFSIGNALED(status)`.
fn wifsignaled(status: i32) -> bool {
    !matches!(status & 0x7f, 0 | 0x7f)
}

/// `WTERMSIG(status)`.
fn wtermsig(status: i32) -> i32 {
    status & 0x7f
}

/// `memcmp(mapped, bytes, len) == 0`.
fn same_bytes(mapped: usize, bytes: &[u8], len: usize) -> bool {
    (0..len).all(|i| UPtr::<u8>::new(mapped + i).load() == bytes[i])
}

/// `struct fb_cmap` in user memory, pointing at the three arrays and with no
/// transparency array.
fn fb_cmap(
    m: &mut User,
    start: u32,
    len: u32,
    red: UPtr<[u16; CMAP_LEN]>,
    green: UPtr<[u16; CMAP_LEN]>,
    blue: UPtr<[u16; CMAP_LEN]>,
) -> UPtr<u8> {
    let cmap = m.room::<u8>(CMAP_SIZE);
    cmap.field::<u32>(CMAP_START).store(start);
    cmap.field::<u32>(CMAP_LEN_OFF).store(len);
    cmap.field::<usize>(CMAP_RED).store(red.0);
    cmap.field::<usize>(CMAP_GREEN).store(green.0);
    cmap.field::<usize>(CMAP_BLUE).store(blue.0);
    cmap.field::<usize>(CMAP_TRANSP).store(0);
    cmap
}

/// The message of `setup_open_framebuffer` when the device is absent: the C
/// writes it to stderr with `fprintf`.
fn skip(m: &mut User, errno: isize) {
    let reason = match -errno {
        ENOENT => "No such file or directory",
        ENODEV => "No such device",
        ENXIO => "No such device or address",
        _ => unreachable!(),
    };
    let line = m.room::<u8>(128);
    let len = put_text(
        line,
        format_args!("framebuffer tests skipped: /dev/fb0 ({reason})\n"),
    );
    syscall(WRITE, &[STDERR, line.0, len]);
}

/// `setup_open_framebuffer`: open `/dev/fb0`, read its fixed and variable
/// screen information, and return the descriptor and `smem_len`. Without the
/// device the test is skipped, as the C does.
fn open_framebuffer(m: &mut User) -> (usize, usize) {
    let path = m.str("/dev/fb0");
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDWR, 0]);
    if fd == -ENOENT || fd == -ENODEV || fd == -ENXIO {
        skip(m, fd);
        kmiri_user::skip("no framebuffer behind /dev/fb0");
        exit_group(0);
    }
    let fd = ok(fd);

    let fix_info = m.room::<u8>(FIX_SCREENINFO_SIZE);
    assert_eq!(syscall(IOCTL, &[fd, FBIOGET_FSCREENINFO, fix_info.0]), 0);
    let smem_len = fix_info.field::<u32>(FIX_SMEM_LEN).load();
    assert_ne!(smem_len, 0);

    let var_info = m.room::<u8>(VAR_SCREENINFO_SIZE);
    assert_eq!(syscall(IOCTL, &[fd, FBIOGET_VSCREENINFO, var_info.0]), 0);
    assert_ne!(var_info.field::<u32>(VAR_XRES).load(), 0);

    (fd, smem_len as usize)
}

/// `test_color_map`: set the first four entries of the color map, read them
/// back, and reject a start index that is out of range.
fn color_map(m: &mut User, fd: usize) {
    let mut expected = [[0u16; CMAP_LEN]; 3];
    for i in 0..CMAP_LEN {
        expected[0][i] = 0x0100 + i as u16;
        expected[1][i] = 0x0200 + i as u16;
        expected[2][i] = 0x0300 + i as u16;
    }

    let red = m.value(expected[0]);
    let green = m.value(expected[1]);
    let blue = m.value(expected[2]);

    let set_cmap = fb_cmap(m, 0, CMAP_LEN as u32, red, green, blue);
    assert_eq!(syscall(IOCTL, &[fd, FBIOPUTCMAP, set_cmap.0]), 0);

    red.store([0; CMAP_LEN]);
    green.store([0; CMAP_LEN]);
    blue.store([0; CMAP_LEN]);

    let get_cmap = fb_cmap(m, 0, CMAP_LEN as u32, red, green, blue);
    assert_eq!(syscall(IOCTL, &[fd, FBIOGETCMAP, get_cmap.0]), 0);
    assert_eq!(red.load(), expected[0]);
    assert_eq!(green.load(), expected[1]);
    assert_eq!(blue.load(), expected[2]);

    let invalid_cmap = fb_cmap(m, 0x10000, 1, red, green, blue);
    assert_eq!(syscall(IOCTL, &[fd, FBIOPUTCMAP, invalid_cmap.0]), -EINVAL);
}

/// `test_write_enospc`: the last byte of the framebuffer can be read, a write
/// at its end fails with `ENOSPC`, and the last byte is unchanged.
fn write_enospc(m: &mut User, fd: usize, smem_len: usize) {
    let test_pattern = m.value(0xffu8);

    let original_byte = m.value(0u8);
    assert_eq!(
        syscall(LSEEK, &[fd, smem_len - 1, SEEK_SET]),
        (smem_len - 1) as isize
    );
    assert_eq!(syscall(READ, &[fd, original_byte.0, 1]), 1);

    assert_eq!(syscall(LSEEK, &[fd, smem_len, SEEK_SET]), smem_len as isize);
    assert_eq!(syscall(WRITE, &[fd, test_pattern.0, 1]), -ENOSPC);

    assert_eq!(
        syscall(LSEEK, &[fd, smem_len - 1, SEEK_SET]),
        (smem_len - 1) as isize
    );
    let check_byte = m.value(0u8);
    assert_eq!(syscall(READ, &[fd, check_byte.0, 1]), 1);
    assert_eq!(check_byte.load(), original_byte.load());
}

/// `test_mmap_with_map_private`: Asterinas does not support private device
/// mappings, so the mapping fails with `EINVAL`.
fn mmap_with_map_private(_m: &mut User, fd: usize) {
    assert_eq!(
        syscall(
            MMAP,
            &[0, PAGE_SIZE, PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, 0]
        ),
        -EINVAL
    );
}

/// `test_mmap_and_mprotect`: a read-only shared mapping kills a child that
/// writes to it with `SIGSEGV`; after `mprotect` lets it be written, a child's
/// write is what the parent reads.
fn mmap_and_mprotect(m: &mut User, fd: usize) {
    let mapped = ok(syscall(MMAP, &[0, PAGE_SIZE, PROT_READ, MAP_SHARED, fd, 0]));
    let byte = UPtr::<u8>::new(mapped).load();

    let pid = fork_tid(m.room(1), move || {
        UPtr::<u8>::new(mapped).store(byte ^ 0xee);
        0
    });
    assert!(pid >= 0);
    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[pid as usize, status.0, 0, 0]), pid);
    let status = status.load();
    assert!(wifsignaled(status));
    assert_eq!(wtermsig(status), SIGSEGV);
    assert_eq!(UPtr::<u8>::new(mapped).load(), byte);

    assert_eq!(
        syscall(MPROTECT, &[mapped, PAGE_SIZE, PROT_READ | PROT_WRITE]),
        0
    );

    let pid = fork_tid(m.room(1), move || {
        UPtr::<u8>::new(mapped).store(byte ^ 0xee);
        0
    });
    assert!(pid >= 0);
    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[pid as usize, status.0, 0, 0]), pid);
    let status = status.load();
    assert!(wifexited(status));
    assert_eq!(wexitstatus(status), 0);
    assert_eq!(UPtr::<u8>::new(mapped).load(), byte ^ 0xee);

    assert_eq!(syscall(MUNMAP, &[mapped, PAGE_SIZE]), 0);
}

/// `test_mmap_mremap_and_fork`: fill a shared mapping with a pattern, move it
/// with `mremap`, and let a child overwrite it with a second pattern that the
/// parent then reads.
fn mmap_mremap_and_fork(m: &mut User, fd: usize, smem_len: usize) {
    let mut pattern = [0u8; PAGE_SIZE];
    let mut fork_pattern = [0u8; PAGE_SIZE];
    let map_len = if smem_len > PAGE_SIZE {
        PAGE_SIZE
    } else {
        smem_len
    };
    for i in 0..map_len {
        pattern[i] = i as u8;
        fork_pattern[i] = 0xaa ^ (i as u8);
    }

    let mapped = ok(syscall(
        MMAP,
        &[0, map_len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0],
    ));
    for i in 0..map_len {
        UPtr::<u8>::new(mapped + i).store(pattern[i]);
    }
    assert!(same_bytes(mapped, &pattern, map_len));

    let remapped = ok(syscall(MREMAP, &[mapped, map_len, map_len, MREMAP_MAYMOVE]));
    let mapped = if remapped != mapped { remapped } else { mapped };
    assert!(same_bytes(mapped, &pattern, map_len));

    let pid = fork_tid(m.room(1), move || {
        assert!(same_bytes(mapped, &pattern, map_len));
        for i in 0..map_len {
            UPtr::<u8>::new(mapped + i).store(fork_pattern[i]);
        }
        0
    });
    assert!(pid >= 0);
    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[pid as usize, status.0, 0, 0]), pid);
    let status = status.load();
    assert!(wifexited(status));
    assert_eq!(wexitstatus(status), 0);
    assert!(same_bytes(mapped, &fork_pattern, map_len));

    assert_eq!(syscall(MUNMAP, &[mapped, map_len]), 0);
}

/// `setup_close_framebuffer`.
fn close_framebuffer(fd: usize) {
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);

    let (fd, smem_len) = open_framebuffer(&mut m);
    color_map(&mut m, fd);
    write_enospc(&mut m, fd, smem_len);
    mmap_with_map_private(&mut m, fd);
    mmap_and_mprotect(&mut m, fd);
    mmap_mremap_and_fork(&mut m, fd, smem_len);
    close_framebuffer(fd);

    exit_group(0)
}
