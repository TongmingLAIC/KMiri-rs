//! Asterinas, `device/hwrng.c`: `/dev/hwrng`, the hardware RNG. The setup opens
//! the device and reads from it; where the device is absent, or the read fails
//! as it does on a host that has the node but no RNG, it skips the test with
//! the message of the C. The tests check that the node is character device
//! 10:183 with mode `0600`; that eight children, each reading 256 bytes and
//! handing them to the parent through a pipe, get data that is neither all
//! zero, all `0xff` nor a repeating pattern, and no two of them the same; that
//! reads of 64, 1, 0 and 16384 bytes return what they should, also after a
//! 1-byte priming read and from a nonblocking descriptor; that a write through
//! a read-only descriptor fails with `EBADF`, and that on Asterinas a
//! write-only or read-write open succeeds and its write fails with `EBADF`;
//! that `poll` always reports `POLLIN | POLLOUT`; and that `lseek` is a no-op
//! that keeps the device readable. From `hwrng.c`.
#![forbid(unsafe_code)]

use core::mem::size_of;

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const POLL: usize = 7;
const LSEEK: usize = 8;
const WAIT4: usize = 61;
const PIPE2: usize = 293;
const OPENAT: usize = 257;

// Errors.
const ENOENT: isize = 2;
const EIO: isize = 5;
const ENXIO: isize = 6;
const EBADF: isize = 9;
const EAGAIN: isize = 11;
const ENODEV: isize = 19;

// The flags of `open`, `poll` and `lseek`.
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_RDWR: usize = 2;
const O_NONBLOCK: usize = 0x800;
const AT_FDCWD: isize = -100;
const POLLIN: u16 = 0x001;
const POLLOUT: u16 = 0x004;
const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;
const STDERR: usize = 2;

const EXIT_SUCCESS: usize = 0;
const EXIT_FAILURE: usize = 1;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at 24 and
/// `st_rdev` at 40.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;
const ST_RDEV: usize = 40;
const S_IFMT: u32 = 0o170_000;
const S_IFCHR: u32 = 0o020_000;

/// `struct pollfd`: `fd` at 0, `events` at 4, `revents` at 6.
const POLLFD_FD: usize = 0;
const POLLFD_EVENTS: usize = 4;
const POLLFD_REVENTS: usize = 6;

// The device and the sizes of the test.
const HWRNG_DEVICE: &str = "/dev/hwrng";
const HWRNG_MAJOR: u64 = 10;
const HWRNG_MINOR: u64 = 183;
const HWRNG_CONCURRENT_READERS: usize = 8;
const HWRNG_CONCURRENT_READ_SIZE: usize = 256;
const HWRNG_PRIME_READ_SIZE: usize = 1;
const HWRNG_SHORT_READ_SIZE: usize = 64;
const HWRNG_LARGE_READ_SIZE: usize = 16 * 1024;
const HWRNG_NONBLOCK_MAX_ATTEMPTS: usize = 128;
const HWRNG_SMOKE_READ_SIZE: usize = 4096;
const HWRNG_POLL_TIMEOUT_MS: usize = 1000;

/// `major` and `minor` of `sys/sysmacros.h`.
fn major(dev: u64) -> u64 {
    ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff)
}

fn minor(dev: u64) -> u64 {
    (dev & 0xff) | ((dev >> 12) & !0xff)
}

/// `WIFEXITED(status)`.
fn wifexited(status: i32) -> bool {
    status & 0x7f == 0
}

/// `WEXITSTATUS(status)`.
fn wexitstatus(status: i32) -> i32 {
    (status >> 8) & 0xff
}

/// The errors that the messages of the test name.
fn strerror(errno: isize) -> &'static str {
    match -errno {
        ENOENT => "No such file or directory",
        EIO => "Input/output error",
        ENXIO => "No such device or address",
        EBADF => "Bad file descriptor",
        ENODEV => "No such device",
        _ => "Unknown error",
    }
}

/// `fprintf(stderr, ..)`: the text in one `write(2, ..)`.
fn stderr_text(m: &mut User, text: impl core::fmt::Display) {
    let line = m.room::<u8>(128);
    let len = put_text(line, text);
    syscall(WRITE, &[STDERR, line.0, len]);
}

/// `open(HWRNG_DEVICE, flags)`, which must not fail (`TEST_SUCC`).
fn open_hwrng(m: &mut User, flags: usize) -> usize {
    ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str(HWRNG_DEVICE), flags, 0],
    ))
}

/// `exit_if_hwrng_is_unavailable`: the setup of the test. Without the device,
/// or when the read fails as it does on a host that has the node but no RNG,
/// the test is skipped with the message of the C; any other failure is fatal.
fn check_hwrng_availability(m: &mut User) {
    let path = m.str(HWRNG_DEVICE);
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    if fd < 0 {
        if fd == -ENOENT || fd == -ENODEV || fd == -ENXIO {
            stderr_text(
                m,
                format_args!("hwrng tests skipped: {HWRNG_DEVICE} ({})\n", strerror(fd)),
            );
            skip("no random number generator behind /dev/hwrng");
            exit_group(EXIT_SUCCESS);
        }
        stderr_text(
            m,
            format_args!(
                "fatal error: exit_if_hwrng_is_unavailable: \
                 open('{HWRNG_DEVICE}') failed: {}\n",
                strerror(fd)
            ),
        );
        exit_group(EXIT_FAILURE);
    }
    let fd = fd as usize;

    let buf = m.room::<u8>(HWRNG_SHORT_READ_SIZE);
    let read = syscall(READ, &[fd, buf.0, HWRNG_SHORT_READ_SIZE]);
    if read < 0 {
        let saved_errno = read;
        if saved_errno == -ENODEV || saved_errno == -EIO || saved_errno == -ENXIO {
            stderr_text(
                m,
                format_args!(
                    "hwrng tests skipped: read('{HWRNG_DEVICE}'): {}\n",
                    strerror(saved_errno)
                ),
            );
            assert_eq!(syscall(CLOSE, &[fd]), 0);
            skip("no random number generator behind /dev/hwrng");
            exit_group(EXIT_SUCCESS);
        }
        stderr_text(
            m,
            format_args!(
                "fatal error: exit_if_hwrng_is_unavailable: \
                 read('{HWRNG_DEVICE}') failed: {}\n",
                strerror(saved_errno)
            ),
        );
        assert_eq!(syscall(CLOSE, &[fd]), 0);
        exit_group(EXIT_FAILURE);
    }

    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_hwrng_has_correct_char_dev_id`.
fn has_correct_char_dev_id(m: &mut User) {
    let st = m.room::<u8>(STAT_SIZE);
    let fd = open_hwrng(m, O_RDONLY);
    let rc = syscall(FSTAT, &[fd, st.0]);
    assert_eq!(rc, 0, "fstat failed: errno={}", -rc);
    let mode = st.field::<u32>(ST_MODE).load();
    let rdev = st.field::<u64>(ST_RDEV).load();
    assert!(mode & S_IFMT == S_IFCHR && major(rdev) == HWRNG_MAJOR && minor(rdev) == HWRNG_MINOR);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_hwrng_has_linux_compatible_mode`.
fn has_linux_compatible_mode(m: &mut User) {
    let st = m.room::<u8>(STAT_SIZE);
    let fd = open_hwrng(m, O_RDONLY);
    let rc = syscall(FSTAT, &[fd, st.0]);
    assert_eq!(rc, 0, "fstat failed: errno={}", -rc);
    assert_eq!(st.field::<u32>(ST_MODE).load() & 0o777, 0o600);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `run_concurrent_reader`: the child reads `HWRNG_CONCURRENT_READ_SIZE`
/// bytes and hands them to its parent through `pipe_fd`.
fn run_concurrent_reader(pipe_fd: usize, buf: UPtr<u8>, path: usize) -> usize {
    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]));
    assert_eq!(
        syscall(READ, &[fd, buf.0, HWRNG_CONCURRENT_READ_SIZE]),
        HWRNG_CONCURRENT_READ_SIZE as isize
    );
    assert_eq!(
        syscall(WRITE, &[pipe_fd, buf.0, HWRNG_CONCURRENT_READ_SIZE]),
        HWRNG_CONCURRENT_READ_SIZE as isize
    );
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(syscall(CLOSE, &[pipe_fd]), 0);
    EXIT_SUCCESS
}

/// `test_hwrng_concurrent_readers_get_distinct_data`: eight children read at
/// the same time, each through a pipe of its own; for each child in turn, the
/// parent reads its buffer, waits for it and checks the buffer.
fn concurrent_readers_get_distinct_data(m: &mut User) {
    let path = m.str(HWRNG_DEVICE);
    let bufs = m.room::<u8>(HWRNG_CONCURRENT_READERS * HWRNG_CONCURRENT_READ_SIZE);
    let mut pids = [0isize; HWRNG_CONCURRENT_READERS];
    let mut read_ends = [0usize; HWRNG_CONCURRENT_READERS];

    for i in 0..HWRNG_CONCURRENT_READERS {
        let fds = m.room::<[i32; 2]>(1);
        assert_eq!(syscall(PIPE2, &[fds.0, 0]), 0);
        let [read_end, write_end] = fds.load();
        let (read_end, write_end) = (read_end as usize, write_end as usize);
        let child_buf = m.room::<u8>(HWRNG_CONCURRENT_READ_SIZE);
        let pid = fork_tid(m.room(1), move || {
            assert_eq!(syscall(CLOSE, &[read_end]), 0);
            run_concurrent_reader(write_end, child_buf, path)
        });
        assert!(pid >= 0);
        pids[i] = pid;
        assert_eq!(syscall(CLOSE, &[write_end]), 0);
        read_ends[i] = read_end;
    }

    for i in 0..HWRNG_CONCURRENT_READERS {
        let buf = bufs.at(i * HWRNG_CONCURRENT_READ_SIZE);
        assert_eq!(
            syscall(READ, &[read_ends[i], buf.0, HWRNG_CONCURRENT_READ_SIZE]),
            HWRNG_CONCURRENT_READ_SIZE as isize
        );
        assert_eq!(syscall(CLOSE, &[read_ends[i]]), 0);

        let status = m.value(0i32);
        assert_eq!(syscall(WAIT4, &[pids[i] as usize, status.0, 0, 0]), pids[i]);
        let status = status.load();
        assert!(wifexited(status));
        assert_eq!(wexitstatus(status), EXIT_SUCCESS as i32);

        assert!(!is_all_zero(buf, HWRNG_CONCURRENT_READ_SIZE));
        assert!(!is_all_ff(buf, HWRNG_CONCURRENT_READ_SIZE));
        assert!(!is_repeating_u32_pattern(buf, HWRNG_CONCURRENT_READ_SIZE));
    }

    assert!(!has_duplicate_buffer(bufs, HWRNG_CONCURRENT_READERS));
}

/// `test_hwrng_short_read`.
fn short_read(m: &mut User) {
    let buf = m.room::<u8>(HWRNG_SHORT_READ_SIZE);
    let fd = open_hwrng(m, O_RDONLY);
    assert_eq!(
        syscall(READ, &[fd, buf.0, HWRNG_SHORT_READ_SIZE]),
        HWRNG_SHORT_READ_SIZE as isize
    );
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_hwrng_read_with_zero_count`.
fn read_with_zero_count(m: &mut User) {
    let buf = m.room::<u8>(1);
    let fd = open_hwrng(m, O_RDONLY);
    assert_eq!(syscall(READ, &[fd, buf.0, 0]), 0);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_hwrng_large_read`: a large blocking read spans internal refills and
/// still completes fully.
fn large_read(m: &mut User) {
    let buf = m.room::<u8>(HWRNG_LARGE_READ_SIZE);
    let fd = open_hwrng(m, O_RDONLY);
    assert_eq!(
        syscall(READ, &[fd, buf.0, HWRNG_LARGE_READ_SIZE]),
        HWRNG_LARGE_READ_SIZE as isize
    );
    assert!(!is_all_zero(buf, HWRNG_LARGE_READ_SIZE));
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_hwrng_write_on_ro_ebadf`.
fn write_on_ro_ebadf(m: &mut User) {
    let buf = m.room::<u8>(16);
    let fd = open_hwrng(m, O_RDONLY);
    assert_eq!(syscall(WRITE, &[fd, buf.0, 16]), -EBADF);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_hwrng_write_on_wo_einval`: Asterinas does not pass the access mode to
/// `Device::open`, so the write-only open succeeds and the write fails with
/// `EBADF`; the `EINVAL` of the `#else` branch is what Linux does, and the test
/// does not compile it for Asterinas.
fn write_on_wo_einval(m: &mut User) {
    let buf = m.room::<u8>(16);
    let fd = open_hwrng(m, O_WRONLY);
    assert_eq!(syscall(WRITE, &[fd, buf.0, 16]), -EBADF);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_hwrng_write_on_rw_einval`: the same as the write-only case.
fn write_on_rw_einval(m: &mut User) {
    let buf = m.room::<u8>(16);
    let fd = open_hwrng(m, O_RDWR);
    assert_eq!(syscall(WRITE, &[fd, buf.0, 16]), -EBADF);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_hwrng_poll_reports_in_and_out`: the device is always ready to read
/// and to write.
fn poll_reports_in_and_out(m: &mut User) {
    let buf = m.room::<u8>(HWRNG_SHORT_READ_SIZE);
    let pfd = m.room::<u8>(8);
    let fd = open_hwrng(m, O_RDONLY);
    pfd.field::<i32>(POLLFD_FD).store(fd as i32);
    pfd.field::<u16>(POLLFD_EVENTS).store(POLLIN | POLLOUT);
    pfd.field::<u16>(POLLFD_REVENTS).store(0);
    assert_eq!(syscall(POLL, &[pfd.0, 1, HWRNG_POLL_TIMEOUT_MS]), 1);
    assert_eq!(pfd.field::<u16>(POLLFD_REVENTS).load(), POLLIN | POLLOUT);
    assert_eq!(
        syscall(READ, &[fd, buf.0, HWRNG_SHORT_READ_SIZE]),
        HWRNG_SHORT_READ_SIZE as isize
    );
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_hwrng_lseek_is_noop_and_preserves_readability`: `/dev/hwrng` uses
/// `noop_llseek`, so `lseek` succeeds without moving anything.
fn lseek_is_noop_and_preserves_readability(m: &mut User) {
    let buf = m.room::<u8>(HWRNG_SHORT_READ_SIZE);
    let fd = open_hwrng(m, O_RDONLY);
    assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_SET]), 0);
    assert_eq!(syscall(LSEEK, &[fd, 123, SEEK_CUR]), 0);
    assert_eq!(
        syscall(READ, &[fd, buf.0, HWRNG_SHORT_READ_SIZE]),
        HWRNG_SHORT_READ_SIZE as isize
    );
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_hwrng_nonblock_eagain_or_immediate_data`: a nonblocking read either
/// returns data at once or `EAGAIN`; draining the cache first makes the
/// `EAGAIN` likely, but not certain.
fn nonblock_eagain_or_immediate_data(m: &mut User) {
    let drain_buf = m.room::<u8>(HWRNG_LARGE_READ_SIZE);
    let nonblock_buf = m.room::<u8>(HWRNG_LARGE_READ_SIZE);
    let mut saw_eagain = false;
    let mut saw_immediate_data = false;

    for _ in 0..HWRNG_NONBLOCK_MAX_ATTEMPTS {
        let fd = open_hwrng(m, O_RDONLY);
        assert_eq!(
            syscall(READ, &[fd, drain_buf.0, HWRNG_LARGE_READ_SIZE]),
            HWRNG_LARGE_READ_SIZE as isize
        );
        assert_eq!(syscall(CLOSE, &[fd]), 0);

        let fd = open_hwrng(m, O_RDONLY | O_NONBLOCK);
        let nonblock_ret = syscall(READ, &[fd, nonblock_buf.0, HWRNG_LARGE_READ_SIZE]);
        if nonblock_ret == -EAGAIN {
            saw_eagain = true;
            assert_eq!(syscall(CLOSE, &[fd]), 0);
            break;
        }

        assert!(nonblock_ret > 0);
        saw_immediate_data = true;

        assert_eq!(syscall(CLOSE, &[fd]), 0);
    }

    assert!(saw_eagain || saw_immediate_data);
}

/// `test_hwrng_nonblock_succeeds_after_cache_prime`.
fn nonblock_succeeds_after_cache_prime(m: &mut User) {
    let prime_buf = m.room::<u8>(HWRNG_PRIME_READ_SIZE);
    let buf = m.room::<u8>(HWRNG_SHORT_READ_SIZE);

    let fd = open_hwrng(m, O_RDONLY);
    assert_eq!(
        syscall(READ, &[fd, prime_buf.0, HWRNG_PRIME_READ_SIZE]),
        HWRNG_PRIME_READ_SIZE as isize
    );
    assert_eq!(syscall(CLOSE, &[fd]), 0);

    let fd = open_hwrng(m, O_RDONLY | O_NONBLOCK);
    assert_eq!(
        syscall(READ, &[fd, buf.0, HWRNG_SHORT_READ_SIZE]),
        HWRNG_SHORT_READ_SIZE as isize
    );
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_hwrng_small_read_boundaries`: reads of 1, 3 and 7 bytes, until
/// `HWRNG_LARGE_READ_SIZE` bytes have been read.
fn small_read_boundaries(m: &mut User) {
    const SIZES: [usize; 3] = [1, 3, 7];
    let buf = m.room::<u8>(7);
    let mut total_read = 0;
    let fd = open_hwrng(m, O_RDONLY);

    while total_read < HWRNG_LARGE_READ_SIZE {
        for &size in SIZES.iter() {
            buf.put(&[0u8; 7]);
            assert_eq!(syscall(READ, &[fd, buf.0, size]), size as isize);
            total_read += size;
        }
    }
    assert!(total_read >= HWRNG_LARGE_READ_SIZE);

    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_hwrng_smoke_basic_content_checks`: a smoke test for obvious DMA or
/// cache-handling bugs, not a statistical randomness test.
fn smoke_basic_content_checks(m: &mut User) {
    let buf = m.room::<u8>(HWRNG_SMOKE_READ_SIZE);
    let fd = open_hwrng(m, O_RDONLY);
    assert_eq!(
        syscall(READ, &[fd, buf.0, HWRNG_SMOKE_READ_SIZE]),
        HWRNG_SMOKE_READ_SIZE as isize
    );
    assert!(!is_all_zero(buf, HWRNG_SMOKE_READ_SIZE));
    assert!(!is_all_ff(buf, HWRNG_SMOKE_READ_SIZE));
    assert!(!is_repeating_u32_pattern(buf, HWRNG_SMOKE_READ_SIZE));

    let set_bits = count_set_bits(buf, HWRNG_SMOKE_READ_SIZE);
    assert!(
        set_bits >= HWRNG_SMOKE_READ_SIZE * 8 * 40 / 100
            && set_bits <= HWRNG_SMOKE_READ_SIZE * 8 * 60 / 100
    );

    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `is_all_zero`.
fn is_all_zero(buf: UPtr<u8>, len: usize) -> bool {
    for i in 0..len {
        if buf.at(i).load() != 0 {
            return false;
        }
    }
    true
}

/// `is_all_ff`.
fn is_all_ff(buf: UPtr<u8>, len: usize) -> bool {
    for i in 0..len {
        if buf.at(i).load() != u8::MAX {
            return false;
        }
    }
    true
}

/// `is_repeating_u32_pattern`.
fn is_repeating_u32_pattern(buf: UPtr<u8>, len: usize) -> bool {
    if len < size_of::<u32>() || len % size_of::<u32>() != 0 {
        return false;
    }

    for i in size_of::<u32>()..len {
        if buf.at(i).load() != buf.at(i % size_of::<u32>()).load() {
            return false;
        }
    }

    true
}

/// `has_duplicate_buffer`: whether two of the `buf_count` buffers of
/// `HWRNG_CONCURRENT_READ_SIZE` bytes at `bufs` are equal (`memcmp`).
fn has_duplicate_buffer(bufs: UPtr<u8>, buf_count: usize) -> bool {
    for i in 0..buf_count {
        for j in i + 1..buf_count {
            let first = bufs.at(i * HWRNG_CONCURRENT_READ_SIZE);
            let second = bufs.at(j * HWRNG_CONCURRENT_READ_SIZE);
            if (0..HWRNG_CONCURRENT_READ_SIZE).all(|k| first.at(k).load() == second.at(k).load()) {
                return true;
            }
        }
    }
    false
}

/// `count_set_bits`.
fn count_set_bits(buf: UPtr<u8>, len: usize) -> usize {
    let mut total = 0;
    for i in 0..len {
        total += buf.at(i).load().count_ones() as usize;
    }
    total
}

pub fn main() {
    let mut m = User::new(0x20000);

    check_hwrng_availability(&mut m);
    has_correct_char_dev_id(&mut m);
    has_linux_compatible_mode(&mut m);
    concurrent_readers_get_distinct_data(&mut m);
    short_read(&mut m);
    read_with_zero_count(&mut m);
    large_read(&mut m);
    write_on_ro_ebadf(&mut m);
    write_on_wo_einval(&mut m);
    write_on_rw_einval(&mut m);
    poll_reports_in_and_out(&mut m);
    lseek_is_noop_and_preserves_readability(&mut m);
    nonblock_eagain_or_immediate_data(&mut m);
    nonblock_succeeds_after_cache_prime(&mut m);
    small_read_boundaries(&mut m);
    smoke_basic_content_checks(&mut m);

    exit_group(0)
}
