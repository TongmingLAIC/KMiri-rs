//! Asterinas, `memory/mmap/mmap_vmrss.c`: `VmRSS`, `RssAnon` and `RssFile` of
//! `/proc/[pid]/status` follow the pages that are touched and unmapped, of an
//! anonymous mapping and of a private file mapping. The values are exact: the
//! kernel does not count pages late. From `mmap_vmrss.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const MMAP: usize = 9;
const MUNMAP: usize = 11;
const GETPID: usize = 39;
const FTRUNCATE: usize = 77;
const UNLINK: usize = 87;
const OPENAT: usize = 257;

// `open` and `mmap`.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_RDWR: usize = 0o2;
const O_CREAT: usize = 0o100;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 0x02;
const MAP_ANONYMOUS: usize = 0x20;

// `struct stat`: its size, and where `st_blksize` is.
const SIZEOF_STAT: usize = 144;
const ST_BLKSIZE: usize = 56;

/// `BUFSIZ`, the largest buffer of a stream.
const BUFSIZ: usize = 8192;
/// The size of the line that `fgets` fills.
const LINE_SIZE: usize = 256;

const PAGE_SIZE: usize = 4096;
const NUM_PAGES: usize = 1024;
const TOTAL_SIZE: usize = PAGE_SIZE * NUM_PAGES;
/// The size of all the pages, in kB.
const TOTAL_KB: i64 = (NUM_PAGES * (PAGE_SIZE / 1024)) as i64;

/// `rss_type`: the field of the status file.
const ANON: &[u8] = b"RssAnon:";
const FILE: &[u8] = b"RssFile:";
const TOTAL: &[u8] = b"VmRSS:";

/// The user memory of `get_vm_rss_kb`: the path, the `struct stat` and the
/// buffer of the stream.
#[derive(Clone, Copy)]
struct Stream {
    path: UPtr<u8>,
    statbuf: UPtr<u8>,
    buffer: UPtr<u8>,
}

/// `sscanf(text, "%ld", ..)`, for a number that is not negative.
fn scan_number(text: &[u8]) -> Option<i64> {
    let mut digits = text
        .iter()
        .skip_while(|&&c| c == b' ' || c == b'\t')
        .take_while(|c| c.is_ascii_digit())
        .peekable();
    digits.peek()?;
    Some(digits.fold(0, |n, &c| n * 10 + i64::from(c - b'0')))
}

/// `get_vm_rss_kb`: the value of `field` in `/proc/[pid]/status`, read line by
/// line through a stream.
fn get_vm_rss_kb(s: Stream, field: &[u8]) -> i64 {
    let pid = syscall(GETPID, &[]);
    let len = put_text(s.path, format_args!("/proc/{pid}/status"));
    s.path.at(len).store(0);

    let f = syscall(OPENAT, &[AT_FDCWD as usize, s.path.0, O_RDONLY, 0]);
    assert!(f >= 0, "fopen /proc/[pid]/status: errno={}", -f);
    let f = f as usize;

    // The stream reads in blocks of the size that `fstat` gives.
    let blksize = if syscall(FSTAT, &[f, s.statbuf.0]) == 0 {
        s.statbuf.field::<i64>(ST_BLKSIZE).load()
    } else {
        0
    };
    let block = if blksize > 0 && (blksize as usize) < BUFSIZ {
        blksize as usize
    } else {
        BUFSIZ
    };

    let mut rss_kb = None;
    let mut line = [0u8; LINE_SIZE];
    let mut len = 0;
    let (mut next, mut end) = (0, 0);
    loop {
        if next == end {
            let n = syscall(READ, &[f, s.buffer.0, block]);
            if n <= 0 {
                break;
            }
            (next, end) = (0, n as usize);
        }
        let c = s.buffer.at(next).load();
        next += 1;
        line[len] = c;
        len += 1;
        if c == b'\n' || len == LINE_SIZE - 1 {
            if let Some(value) = line[..len].strip_prefix(field) {
                rss_kb = scan_number(value);
                break;
            }
            len = 0;
        }
    }

    syscall(CLOSE, &[f]);

    rss_kb.expect("Failed to parse VmRSS")
}

/// Stores 42 at the start of every page from `mem`.
fn write_pages(mem: UPtr<u8>) {
    for i in 0..NUM_PAGES {
        mem.at(i * PAGE_SIZE).store(42);
    }
}

/// `test_rss_anon`: touching anonymous pages adds them to `RssAnon` and
/// `VmRSS`, and `munmap` takes them off again.
fn test_rss_anon(s: Stream) {
    let mem = ok(syscall(
        MMAP,
        &[
            0,
            TOTAL_SIZE,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));

    // The first reading may fault in pages of the program.
    get_vm_rss_kb(s, ANON);

    let rss_anon_before = get_vm_rss_kb(s, ANON);
    let rss_file_before = get_vm_rss_kb(s, FILE);
    let rss_before = get_vm_rss_kb(s, TOTAL);

    // Trigger page faults.
    write_pages(UPtr::new(mem));

    assert_eq!(get_vm_rss_kb(s, ANON), rss_anon_before + TOTAL_KB);
    assert_eq!(get_vm_rss_kb(s, FILE), rss_file_before);
    assert_eq!(get_vm_rss_kb(s, TOTAL), rss_before + TOTAL_KB);

    assert_eq!(syscall(MUNMAP, &[mem, TOTAL_SIZE]), 0);

    assert_eq!(get_vm_rss_kb(s, ANON), rss_anon_before);
    assert_eq!(get_vm_rss_kb(s, FILE), rss_file_before);
    assert_eq!(get_vm_rss_kb(s, TOTAL), rss_before);
}

/// `test_rss_file`: reading a private file mapping adds its pages to `RssFile`,
/// where they stay when they are then written, and `munmap` takes them off.
fn test_rss_file(m: &mut User, s: Stream) {
    let filename = m.str("rss_test_file");
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, filename, O_CREAT | O_RDWR, 0o600],
    ));

    assert_eq!(syscall(FTRUNCATE, &[fd, TOTAL_SIZE]), 0);

    // The first reading may fault in pages of the program.
    get_vm_rss_kb(s, ANON);

    let rss_anon_before = get_vm_rss_kb(s, ANON);
    let rss_file_before = get_vm_rss_kb(s, FILE);
    let rss_before = get_vm_rss_kb(s, TOTAL);

    let mem = UPtr::<u8>::new(ok(syscall(
        MMAP,
        &[0, TOTAL_SIZE, PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, 0],
    )));

    // Trigger page faults.
    for i in 0..NUM_PAGES {
        mem.at(i * PAGE_SIZE).load();
    }

    assert_eq!(get_vm_rss_kb(s, ANON), rss_anon_before);
    assert_eq!(get_vm_rss_kb(s, FILE), rss_file_before + TOTAL_KB);
    assert_eq!(get_vm_rss_kb(s, TOTAL), rss_before + TOTAL_KB);

    // Trigger COW.
    write_pages(mem);

    // Linux re-classifies a page from `File` to `Anon` in RSS when a COW on a
    // file-backed mapping happens. Asterinas does not.
    assert_eq!(get_vm_rss_kb(s, ANON), rss_anon_before);
    assert_eq!(get_vm_rss_kb(s, FILE), rss_file_before + TOTAL_KB);

    assert_eq!(get_vm_rss_kb(s, TOTAL), rss_before + TOTAL_KB);

    assert_eq!(syscall(MUNMAP, &[mem.0, TOTAL_SIZE]), 0);

    assert_eq!(get_vm_rss_kb(s, ANON), rss_anon_before);
    assert_eq!(get_vm_rss_kb(s, FILE), rss_file_before);
    assert_eq!(get_vm_rss_kb(s, TOTAL), rss_before);

    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(syscall(UNLINK, &[filename]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let s = Stream {
        path: m.room(64),
        statbuf: m.room(SIZEOF_STAT),
        buffer: m.room(BUFSIZ),
    };
    test_rss_anon(s);
    test_rss_file(&mut m, s);
    exit_group(0)
}
