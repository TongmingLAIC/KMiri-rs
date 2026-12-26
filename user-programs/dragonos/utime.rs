//! DragonOS, `utime.cc`: `utime` sets a file's access and modification seconds
//! and clears its nanoseconds; a null `times` means the current time; a final
//! symlink is followed to its target while the link's own mtime and ctime are
//! left alone; a bad `times` pointer fails with `EFAULT` and leaves the file as
//! it was, whether the pointer is `1`, an unreadable page or one that crosses
//! into an unreadable page, while an unaligned one works; a null, a missing and
//! an empty path fail with `EFAULT` and `ENOENT`; and a tmpfs accepts negative
//! seconds.
//! From `utime.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const SYMLINK: usize = 88;
const UTIME: usize = 132;
const STATFS: usize = 137;
const CLOCK_GETTIME: usize = 228;
const UTIMENSAT: usize = 280;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;

// `open`, `mmap`, `mprotect` and `utimensat`.
const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 2;
const MAP_ANONYMOUS: usize = 0x20;
const CLOCK_REALTIME: usize = 0;

// The errors of the test.
const EFAULT: isize = 14;
const ENOENT: isize = 2;

/// `struct utimbuf`: `actime`, then `modtime`, two `time_t`s.
const UTIMEBUF_SIZE: usize = 16;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_atim` at 72,
/// `st_mtim` at 88 and `st_ctim` at 104.
const STAT_SIZE: usize = 144;
const ST_ATIME: usize = 72;
const ST_ATIME_NSEC: usize = 80;
const ST_MTIME: usize = 88;
const ST_MTIME_NSEC: usize = 96;
const ST_CTIME: usize = 104;
const ST_CTIME_NSEC: usize = 112;

/// `struct statfs` of the x86-64 ABI: 120 bytes, with `f_type` first.
const STATFS_SIZE: usize = 120;
const F_TYPE: usize = 0;

/// `TMPFS_MAGIC`.
const TMPFS_MAGIC: i64 = 0x0102_1994;

/// `sysconf(_SC_PAGESIZE)`: the auxiliary vector, not a system call; the page
/// size of the ABI.
const PAGE_SIZE: usize = 0x1000;

/// The directory of `SetUp`: `mkdtemp("/tmp/dunitest_utime_XXXXXX")`, with the
/// fixed name `AAAAAA`.
const DIR: &str = "/tmp/dunitest_utime_AAAAAA";

/// The candidates of `TmpfsAcceptsNegativeSeconds`, and the file that it makes
/// in each of them, with the fixed name `AAAAAA`.
const TMPFS_CANDIDATES: [&str; 2] = ["/tmp", "/dev/shm"];
const NEGATIVE_FILES: [&str; 2] = [
    "/tmp/dunitest_utime_negative_AAAAAA",
    "/dev/shm/dunitest_utime_negative_AAAAAA",
];

/// The fixture of `UtimeTest`: the directory of `SetUp`, and `file` and `link`
/// in it.
struct Fixture {
    dir: UPtr<u8>,
    file: UPtr<u8>,
    link: UPtr<u8>,
}

/// `Path(name)`: `dir_ + "/" + name`, as a C string in user memory.
fn path(m: &mut User, name: &str) -> UPtr<u8> {
    let len = DIR.len() + 1 + name.len();
    let at = m.room::<u8>(len + 1);
    at.put(DIR.as_bytes());
    at.at(DIR.len()).put(b"/");
    at.at(DIR.len() + 1).put(name.as_bytes());
    at.at(len).store(0);
    at
}

/// `SetTimes(path, times)`: the `utime` system call.
fn set_times(path: usize, times: usize) -> isize {
    syscall(UTIME, &[path, times])
}

/// `utimensat(AT_FDCWD, path, times, flags)`.
fn utimensat(path: usize, times: usize, flags: usize) -> isize {
    syscall(UTIMENSAT, &[AT_FDCWD as usize, path, times, flags])
}

/// `stat(path, st)`: the `newfstatat` that the C library makes.
fn stat(path: usize, st: UPtr<u8>) -> isize {
    syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, st.0, 0])
}

/// `lstat(path, st)`: the same with `AT_SYMLINK_NOFOLLOW`.
fn lstat(path: usize, st: UPtr<u8>) -> isize {
    syscall(
        NEWFSTATAT,
        &[AT_FDCWD as usize, path, st.0, AT_SYMLINK_NOFOLLOW],
    )
}

/// `clock_gettime(CLOCK_REALTIME, spec)`.
fn clock_gettime(spec: UPtr<[i64; 2]>) -> isize {
    syscall(CLOCK_GETTIME, &[CLOCK_REALTIME, spec.0])
}

/// `memcpy(at, &times, sizeof(times))`, at an address that need not be aligned
/// for `struct utimbuf`.
fn put_utimbuf(at: UPtr<u8>, times: [i64; 2]) {
    let mut bytes = [0u8; UTIMEBUF_SIZE];
    bytes[..8].copy_from_slice(&times[0].to_ne_bytes());
    bytes[8..].copy_from_slice(&times[1].to_ne_bytes());
    at.put(&bytes);
}

/// `SetUp`: `mkdtemp` makes the directory, and `open` makes `file` in it.
fn setup(m: &mut User) -> Fixture {
    let dir = m.str(DIR);
    let made = syscall(MKDIR, &[dir, 0o700]);
    assert_eq!(made, 0, "mkdtemp failed: errno={}", -made);
    let file = path(m, "file");
    let fd = syscall(
        OPENAT,
        &[AT_FDCWD as usize, file.0, O_RDWR | O_CREAT | O_EXCL, 0o600],
    );
    assert!(fd >= 0, "open failed: errno={}", -fd);
    assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
    Fixture {
        dir: UPtr::new(dir),
        file,
        link: path(m, "link"),
    }
}

/// `TearDown`: remove `link` and `file`, then the directory.
fn teardown(f: &Fixture) {
    syscall(UNLINK, &[f.link.0]);
    syscall(UNLINK, &[f.file.0]);
    syscall(RMDIR, &[f.dir.0]);
}

/// `UtimeTest.ExplicitSecondsClearNanoseconds`.
fn explicit_seconds_clear_nanoseconds(m: &mut User) {
    let f = setup(m);
    let initial = m.value([
        [1_600_000_000i64, 123_456_789],
        [1_600_000_001, 987_654_321],
    ]);
    assert_eq!(utimensat(f.file.0, initial.0, 0), 0);
    let times = m.value([1_700_000_010i64, 1_700_000_020]);
    assert_eq!(set_times(f.file.0, times.0), 0);
    let st = m.room::<u8>(STAT_SIZE);
    assert_eq!(stat(f.file.0, st), 0);
    let [actime, modtime] = times.load();
    assert_eq!(st.field::<i64>(ST_ATIME).load(), actime);
    assert_eq!(st.field::<i64>(ST_ATIME_NSEC).load(), 0);
    assert_eq!(st.field::<i64>(ST_MTIME).load(), modtime);
    assert_eq!(st.field::<i64>(ST_MTIME_NSEC).load(), 0);
    teardown(&f);
}

/// `UtimeTest.NullTimesUseCurrentTime`.
fn null_times_use_current_time(m: &mut User) {
    let f = setup(m);
    let old = m.value([100i64, 200]);
    assert_eq!(set_times(f.file.0, old.0), 0);
    let before = m.value([0i64; 2]);
    assert_eq!(clock_gettime(before), 0);
    assert_eq!(set_times(f.file.0, 0), 0);
    let after = m.value([0i64; 2]);
    assert_eq!(clock_gettime(after), 0);
    let st = m.room::<u8>(STAT_SIZE);
    assert_eq!(stat(f.file.0, st), 0);
    let [before_sec, _] = before.load();
    let [after_sec, _] = after.load();
    let atime = st.field::<i64>(ST_ATIME).load();
    let mtime = st.field::<i64>(ST_MTIME).load();
    assert!(atime >= before_sec);
    assert!(atime <= after_sec);
    assert!(mtime >= before_sec);
    assert!(mtime <= after_sec);
    assert_eq!(atime, mtime);
    assert_eq!(
        st.field::<i64>(ST_ATIME_NSEC).load(),
        st.field::<i64>(ST_MTIME_NSEC).load()
    );
    teardown(&f);
}

/// `UtimeTest.FinalSymlinkUpdatesTarget`.
fn final_symlink_updates_target(m: &mut User) {
    let f = setup(m);
    let target = m.str("file");
    assert_eq!(syscall(SYMLINK, &[target, f.link.0]), 0);
    let link_times = m.value([[2_100_000_000i64, 123], [2_100_000_001, 456]]);
    assert_eq!(utimensat(f.link.0, link_times.0, AT_SYMLINK_NOFOLLOW), 0);
    let before = m.room::<u8>(STAT_SIZE);
    assert_eq!(lstat(f.link.0, before), 0);
    let times = m.value([1_700_000_030i64, 1_700_000_040]);
    assert_eq!(set_times(f.link.0, times.0), 0);
    let after = m.room::<u8>(STAT_SIZE);
    assert_eq!(lstat(f.link.0, after), 0);
    // Following the link may update its atime; the mtime that was set on the
    // link and its ctime must stay.
    assert_eq!(
        before.field::<i64>(ST_CTIME).load(),
        after.field::<i64>(ST_CTIME).load()
    );
    assert_eq!(
        before.field::<i64>(ST_CTIME_NSEC).load(),
        after.field::<i64>(ST_CTIME_NSEC).load()
    );
    assert_eq!(
        before.field::<i64>(ST_MTIME).load(),
        after.field::<i64>(ST_MTIME).load()
    );
    assert_eq!(
        before.field::<i64>(ST_MTIME_NSEC).load(),
        after.field::<i64>(ST_MTIME_NSEC).load()
    );
    let target_st = m.room::<u8>(STAT_SIZE);
    assert_eq!(stat(f.file.0, target_st), 0);
    let [actime, modtime] = times.load();
    assert_eq!(target_st.field::<i64>(ST_ATIME).load(), actime);
    assert_eq!(target_st.field::<i64>(ST_ATIME_NSEC).load(), 0);
    assert_eq!(target_st.field::<i64>(ST_MTIME).load(), modtime);
    assert_eq!(target_st.field::<i64>(ST_MTIME_NSEC).load(), 0);
    teardown(&f);
}

/// `UtimeTest.InvalidTimesPointerFailsWithoutMutation`.
fn invalid_times_pointer_fails_without_mutation(m: &mut User) {
    let f = setup(m);
    let times = m.value([1_700_000_050i64, 1_700_000_060]);
    assert_eq!(set_times(f.file.0, times.0), 0);
    assert_eq!(set_times(f.file.0, 1), -EFAULT);
    let st = m.room::<u8>(STAT_SIZE);
    assert_eq!(stat(f.file.0, st), 0);
    let [actime, modtime] = times.load();
    assert_eq!(st.field::<i64>(ST_ATIME).load(), actime);
    assert_eq!(st.field::<i64>(ST_MTIME).load(), modtime);
    teardown(&f);
}

/// `UtimeTest.UnalignedTimesPointerWorks`.
fn unaligned_times_pointer_works(m: &mut User) {
    let f = setup(m);
    let times = [1_700_000_090i64, 1_700_000_100];
    // `alignas(struct utimbuf) unsigned char storage[sizeof(times) + 1]`, with
    // `times` at `storage + 1`.
    let storage = m.room::<u8>(UTIMEBUF_SIZE + 1);
    put_utimbuf(storage.at(1), times);
    assert_eq!(set_times(f.file.0, storage.0 + 1), 0);
    let st = m.room::<u8>(STAT_SIZE);
    assert_eq!(stat(f.file.0, st), 0);
    assert_eq!(st.field::<i64>(ST_ATIME).load(), times[0]);
    assert_eq!(st.field::<i64>(ST_MTIME).load(), times[1]);
    teardown(&f);
}

/// `UtimeTest.UnreadableAndCrossPageTimesFailWithoutMutation`.
fn unreadable_and_cross_page_times_fail_without_mutation(m: &mut User) {
    let f = setup(m);
    let times = [1_700_000_110i64, 1_700_000_120];
    let times_ptr = m.value(times);
    assert_eq!(set_times(f.file.0, times_ptr.0), 0);
    assert!(PAGE_SIZE > core::mem::size_of::<[i64; 2]>());
    let mapping = ok(syscall(
        MMAP,
        &[
            0,
            2 * PAGE_SIZE,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    let second_page = mapping + PAGE_SIZE;
    let crossing = second_page - UTIMEBUF_SIZE / 2;
    put_utimbuf(UPtr::new(crossing), times);
    let protected = syscall(MPROTECT, &[second_page, PAGE_SIZE, PROT_NONE]);
    assert_eq!(protected, 0);
    if protected == 0 {
        assert_eq!(set_times(f.file.0, second_page), -EFAULT);
        assert_eq!(set_times(f.file.0, crossing), -EFAULT);
    }
    assert_eq!(syscall(MUNMAP, &[mapping, 2 * PAGE_SIZE]), 0);
    let st = m.room::<u8>(STAT_SIZE);
    assert_eq!(stat(f.file.0, st), 0);
    assert_eq!(st.field::<i64>(ST_ATIME).load(), times[0]);
    assert_eq!(st.field::<i64>(ST_MTIME).load(), times[1]);
    teardown(&f);
}

/// `UtimeTest.NullMissingAndEmptyPaths`.
fn null_missing_and_empty_paths(m: &mut User) {
    let f = setup(m);
    let times = m.value([1_700_000_070i64, 1_700_000_080]);
    assert_eq!(set_times(0, times.0), -EFAULT);
    let missing = path(m, "missing");
    assert_eq!(set_times(missing.0, times.0), -ENOENT);
    let empty = m.str("");
    assert_eq!(set_times(empty, times.0), -ENOENT);
    teardown(&f);
}

/// `UtimeTest.TmpfsAcceptsNegativeSeconds`.
fn tmpfs_accepts_negative_seconds(m: &mut User) {
    let f = setup(m);
    let mut base = None;
    for (i, candidate) in TMPFS_CANDIDATES.iter().enumerate() {
        let path = m.str(candidate);
        let fs = m.room::<u8>(STATFS_SIZE);
        if syscall(STATFS, &[path, fs.0]) == 0 && fs.field::<i64>(F_TYPE).load() == TMPFS_MAGIC {
            base = Some(i);
            break;
        }
    }
    // `GTEST_SKIP` when no tmpfs is writable: the rest of the test does not run.
    if let Some(i) = base {
        let path = m.str(NEGATIVE_FILES[i]);
        let fd = syscall(
            OPENAT,
            &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_EXCL, 0o600],
        );
        assert!(fd >= 0, "mkstemp failed: errno={}", -fd);
        assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
        let times = [-10i64, -20];
        let times_ptr = m.value(times);
        let result = set_times(path, times_ptr.0);
        let st = m.room::<u8>(STAT_SIZE);
        let stat_result = stat(path, st);
        assert_eq!(syscall(UNLINK, &[path]), 0);
        assert_eq!(result, 0, "errno={}", -result);
        assert_eq!(stat_result, 0);
        assert_eq!(st.field::<i64>(ST_ATIME).load(), times[0]);
        assert_eq!(st.field::<i64>(ST_ATIME_NSEC).load(), 0);
        assert_eq!(st.field::<i64>(ST_MTIME).load(), times[1]);
        assert_eq!(st.field::<i64>(ST_MTIME_NSEC).load(), 0);
    } else {
        skip("there is no writable tmpfs test directory");
    }
    teardown(&f);
}

pub fn main() {
    let mut m = User::new(0x8000);
    explicit_seconds_clear_nanoseconds(&mut m);
    null_times_use_current_time(&mut m);
    final_symlink_updates_target(&mut m);
    invalid_times_pointer_fails_without_mutation(&mut m);
    unaligned_times_pointer_works(&mut m);
    unreadable_and_cross_page_times_fail_without_mutation(&mut m);
    null_missing_and_empty_paths(&mut m);
    tmpfs_accepts_negative_seconds(&mut m);
    exit_group(0)
}
