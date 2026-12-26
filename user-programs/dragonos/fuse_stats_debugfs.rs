//! DragonOS, `fuse_stats_debugfs.cc`: the FUSE statistics that debugfs shows.
//! `fuse/stats` has the negotiated limits, the queues and the counters of the
//! FUSE connection, and a read of it in pieces of 7 bytes gives the same text
//! as a read of it in pieces of 64. `fuse/stats_mode` takes `off`, `light` and
//! `detailed`, and gives the text back. One FUSE request, which the program
//! answers itself, makes the request counters increase.
//! From `fuse_stats_debugfs.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const POLL: usize = 7;
const LSEEK: usize = 8;
const GETPID: usize = 39;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;

const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_RDWR: usize = 2;
const SEEK_SET: usize = 0;
const POLLIN: u16 = 1;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_mode` at offset 24.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;
const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;

/// The FUSE protocol, as the test's own header has it.
const FUSE_INIT: u32 = 26;
const FUSE_INIT_EXT: u32 = 1 << 30;
const FUSE_MAX_PAGES: u32 = 1 << 22;
const FUSE_IN_HEADER: usize = 40;
const FUSE_INIT_IN: usize = 64;
const FUSE_OUT_HEADER: usize = 16;
const FUSE_INIT_OUT: usize = 64;
const FUSE_BUF: usize = 64 * 1024;

/// `char buf[64]` of `read_fd_with_chunk`.
const CHUNK_BUF: usize = 64;

/// The statistics are about 60 KiB; each text of the test has this much room.
const STATS_CAP: usize = 0x2_0000;

/// A `std::string` of the test: bytes in user memory.
#[derive(Clone, Copy)]
struct Text {
    at: UPtr<u8>,
    len: usize,
}

impl Text {
    fn is_empty(self) -> bool {
        self.len == 0
    }
}

/// The first place where `needle` lies in `text`, as `find` finds it.
fn find(text: Text, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    // The text stays in user memory: a window of it is brought here, with
    // enough overlap for a needle that begins at the end of the window.
    const WINDOW: usize = 1024;
    assert!(needle.len() < WINDOW);
    let mut window = [0u8; WINDOW];
    let mut base = 0;
    while base < text.len {
        let n = (text.len - base).min(WINDOW);
        text.at.at(base).get(&mut window[..n]);
        let mut i = 0;
        while i + needle.len() <= n {
            if window[i] == needle[0] && &window[i..i + needle.len()] == needle {
                return Some(base + i);
            }
            i += 1;
        }
        if n < WINDOW {
            break;
        }
        base += WINDOW - needle.len();
    }
    None
}

/// Whether the two texts have the same bytes.
fn same(a: Text, b: Text) -> bool {
    if a.len != b.len {
        return false;
    }
    const WINDOW: usize = 1024;
    let (mut wa, mut wb) = ([0u8; WINDOW], [0u8; WINDOW]);
    let mut base = 0;
    while base < a.len {
        let n = (a.len - base).min(WINDOW);
        a.at.at(base).get(&mut wa[..n]);
        b.at.at(base).get(&mut wb[..n]);
        if wa[..n] != wb[..n] {
            return false;
        }
        base += n;
    }
    true
}

/// Whether `text` has the bytes `want`.
fn same_bytes(text: Text, want: &[u8]) -> bool {
    text.len == want.len() && (0..want.len()).all(|i| text.at.at(i).load() == want[i])
}

/// `parse_counter`: the number that follows `field` and a space, or -1.
fn parse_counter(stats: Text, field: &str) -> i64 {
    let name = field.as_bytes();
    assert!(name.len() + 1 <= 64);
    let mut needle = [0u8; 64];
    needle[..name.len()].copy_from_slice(name);
    needle[name.len()] = b' ';
    let Some(mut pos) = find(stats, &needle[..name.len() + 1]) else {
        return -1;
    };
    pos += name.len() + 1;
    // What `strtoll` reads: white space, a sign, digits.
    while pos < stats.len
        && matches!(
            stats.at.at(pos).load(),
            b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c
        )
    {
        pos += 1;
    }
    let mut negative = false;
    if pos < stats.len && matches!(stats.at.at(pos).load(), b'+' | b'-') {
        negative = stats.at.at(pos).load() == b'-';
        pos += 1;
    }
    let mut value = 0i64;
    let mut digits = 0;
    while pos < stats.len && stats.at.at(pos).load().is_ascii_digit() {
        value = value * 10 + i64::from(stats.at.at(pos).load() - b'0');
        digits += 1;
        pos += 1;
    }
    if digits == 0 {
        return -1;
    }
    if negative {
        -value
    } else {
        value
    }
}

/// `expect_field`: the statistics have this field.
fn expect_field(stats: Text, field: &str) {
    assert!(
        find(stats, field.as_bytes()).is_some(),
        "missing field {field}"
    );
}

/// `expect_counter_increased`: the counter is there before and after, and grew.
fn expect_counter_increased(before: Text, after: Text, field: &str) {
    let old_value = parse_counter(before, field);
    let new_value = parse_counter(after, field);
    assert!(old_value >= 0, "missing or invalid before counter {field}");
    assert!(new_value >= 0, "missing or invalid after counter {field}");
    assert!(new_value > old_value, "{field} did not increase");
}

/// `read_fd_with_chunk`: the rest of `fd`, in pieces of `chunk` bytes.
fn read_fd_with_chunk(m: &mut User, fd: usize, out: UPtr<u8>, cap: usize, chunk: usize) -> usize {
    let buf = m.room::<u8>(CHUNK_BUF);
    let chunk = chunk.min(CHUNK_BUF);
    let mut piece = [0u8; CHUNK_BUF];
    let mut len = 0;
    loop {
        let n = syscall(READ, &[fd, buf.0, chunk]);
        if n == 0 {
            break;
        }
        assert!(n > 0, "read failed: errno={}", -n);
        assert!(
            len + n as usize <= cap,
            "the text does not fit in its buffer"
        );
        buf.get(&mut piece[..n as usize]);
        out.at(len).put(&piece[..n as usize]);
        len += n as usize;
    }
    len
}

/// `read_all_with_chunk`: the file at `path`, read in pieces of `chunk` bytes.
fn read_all_with_chunk(
    m: &mut User,
    path: usize,
    out: UPtr<u8>,
    cap: usize,
    chunk: usize,
) -> usize {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    assert!(fd >= 0, "open failed: errno={}", -fd);
    let len = read_fd_with_chunk(m, fd as usize, out, cap, chunk);
    assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
    len
}

/// `write_control`: the `len` bytes at `value` to the file at `path`.
fn write_control_at(path: usize, value: UPtr<u8>, len: usize) {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_WRONLY, 0]);
    assert!(fd >= 0, "open failed: errno={}", -fd);
    assert_eq!(syscall(WRITE, &[fd as usize, value.0, len]), len as isize);
    assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
}

/// The same, with the value as a literal of the test.
fn write_control(m: &mut User, path: usize, value: &[u8]) {
    let at = m.bytes(value);
    write_control_at(path, at, value.len());
}

/// `ensure_dir`: whether `path` is a directory, made one if it is missing.
fn ensure_dir(m: &mut User, path: usize) -> isize {
    let st = m.room::<u8>(STAT_SIZE);
    if syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, st.0, 0]) == 0 {
        let mode = st.field::<u32>(ST_MODE).load();
        return if mode & S_IFMT == S_IFDIR { 0 } else { -1 };
    }
    syscall(MKDIR, &[path, 0o755])
}

/// A path of the test, in user memory and ended by a 0.
fn path(m: &mut User, text: core::fmt::Arguments) -> UPtr<u8> {
    let at = m.room::<u8>(256);
    let len = put_text(at, text);
    at.at(len).store(0);
    at
}

/// `fuseg_do_init_handshake_basic`: the request that a new FUSE mount sends,
/// FUSE_INIT, answered with the limits that the test chooses.
fn do_init_handshake_basic(m: &mut User, fd: usize) -> isize {
    // `fuseg_wait_readable(fd, 1000)`.
    let pfd = m.room::<u8>(8);
    pfd.put(&[0; 8]);
    pfd.field::<i32>(0).store(fd as i32);
    pfd.field::<u16>(4).store(POLLIN);
    let ready = syscall(POLL, &[pfd.0, 1, 1000]);
    if ready < 0 {
        return -1;
    }
    if ready == 0 {
        return -1;
    }
    if pfd.field::<u16>(6).load() & POLLIN == 0 {
        return -1;
    }

    let buf = m.room::<u8>(FUSE_BUF);
    let n = syscall(READ, &[fd, buf.0, FUSE_BUF]);
    if n < (FUSE_IN_HEADER + FUSE_INIT_IN) as isize {
        return -1;
    }
    let opcode = buf.field::<u32>(4).load();
    let len = buf.field::<u32>(0).load();
    if opcode != FUSE_INIT || len != n as u32 {
        return -1;
    }
    let init_in = buf.at(FUSE_IN_HEADER);
    let major = init_in.field::<u32>(0).load();
    let minor = init_in.field::<u32>(4).load();
    let flags = init_in.field::<u32>(12).load();
    let flags2 = init_in.field::<u32>(16).load();
    if major != 7 || minor == 0 || (flags == 0 && flags2 == 0) {
        return -1;
    }

    let reply = m.room::<u8>(FUSE_OUT_HEADER + FUSE_INIT_OUT);
    reply.put(&[0; FUSE_OUT_HEADER + FUSE_INIT_OUT]);
    reply
        .field::<u32>(0)
        .store((FUSE_OUT_HEADER + FUSE_INIT_OUT) as u32);
    reply.field::<u64>(8).store(buf.field::<u64>(8).load());
    let init_out = reply.at(FUSE_OUT_HEADER);
    init_out.field::<u32>(0).store(7);
    init_out.field::<u32>(4).store(39);
    init_out
        .field::<u32>(12)
        .store(FUSE_INIT_EXT | FUSE_MAX_PAGES);
    init_out.field::<u32>(20).store(1024 * 1024);
    init_out.field::<u16>(28).store(256);

    if syscall(WRITE, &[fd, reply.0, FUSE_OUT_HEADER + FUSE_INIT_OUT])
        != (FUSE_OUT_HEADER + FUSE_INIT_OUT) as isize
    {
        return -1;
    }
    0
}

/// `drive_minimal_fuse_request`: a FUSE mount, one request answered, unmounted.
fn drive_minimal_fuse_request(m: &mut User) {
    let pid = syscall(GETPID, &[]) as usize;
    let mp = path(m, format_args!("/tmp/fuse_stats_mount_{pid}"));
    assert_eq!(ensure_dir(m, mp.0), 0);

    let dev_fuse = m.str("/dev/fuse");
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, dev_fuse, O_RDWR, 0]);
    assert!(fd >= 0, "open(/dev/fuse): errno={}", -fd);

    let opts = m.room::<u8>(256);
    let len = put_text(
        opts,
        format_args!("fd={fd},rootmode=040755,user_id=0,group_id=0"),
    );
    opts.at(len).store(0);
    let none = m.str("none");
    let fuse = m.str("fuse");
    assert_eq!(syscall(MOUNT, &[none, mp.0, fuse, 0, opts.0]), 0);

    assert_eq!(do_init_handshake_basic(m, fd as usize), 0);

    assert_eq!(syscall(UMOUNT2, &[mp.0, 0]), 0);
    assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
    assert_eq!(syscall(RMDIR, &[mp.0]), 0);
}

/// `FuseStatsDebugFs.StatsFileExistsAndSupportsOffsetReads`.
fn stats_file_exists_and_supports_offset_reads(m: &mut User) {
    let pid = syscall(GETPID, &[]) as usize;
    let root = path(m, format_args!("/tmp/fuse_stats_debugfs_{pid}"));
    let stats_path = path(m, format_args!("/tmp/fuse_stats_debugfs_{pid}/fuse/stats"));
    let stats_mode_path = path(
        m,
        format_args!("/tmp/fuse_stats_debugfs_{pid}/fuse/stats_mode"),
    );

    let tmp = m.str("/tmp");
    assert_eq!(ensure_dir(m, tmp), 0);
    assert_eq!(syscall(MKDIR, &[root.0, 0o755]), 0);

    let none = m.str("none");
    let debugfs = m.str("debugfs");
    let mounted = syscall(MOUNT, &[none, root.0, debugfs, 0, 0]);
    if mounted != 0 {
        // The test removes the directory before it reports the failure.
        syscall(RMDIR, &[root.0]);
        assert_eq!(mounted, 0, "mount debugfs failed: errno={}", -mounted);
    }

    let mode_at = m.room::<u8>(256);
    let temp = m.room::<u8>(256);
    let whole_at = m.room::<u8>(STATS_CAP);
    let small_at = m.room::<u8>(STATS_CAP);
    let before_at = m.room::<u8>(STATS_CAP);
    let after_at = m.room::<u8>(STATS_CAP);

    let original_mode = Text {
        at: mode_at,
        len: read_all_with_chunk(m, stats_mode_path.0, mode_at, 256, 64),
    };
    write_control(m, stats_mode_path.0, b"off\n");
    let len = read_all_with_chunk(m, stats_mode_path.0, temp, 256, 64);
    assert!(
        same_bytes(Text { at: temp, len }, b"off\n"),
        "stats_mode is not off"
    );
    write_control(m, stats_mode_path.0, b"light\n");
    let len = read_all_with_chunk(m, stats_mode_path.0, temp, 256, 64);
    assert!(
        same_bytes(Text { at: temp, len }, b"light\n"),
        "stats_mode is not light"
    );
    write_control(m, stats_mode_path.0, b"detailed\n");
    let len = read_all_with_chunk(m, stats_mode_path.0, temp, 256, 64);
    assert!(
        same_bytes(Text { at: temp, len }, b"detailed\n"),
        "stats_mode is not detailed"
    );

    let stats_fd = syscall(OPENAT, &[AT_FDCWD as usize, stats_path.0, O_RDONLY, 0]);
    assert!(stats_fd >= 0, "errno={}", -stats_fd);
    let whole = Text {
        at: whole_at,
        len: read_fd_with_chunk(m, stats_fd as usize, whole_at, STATS_CAP, 64),
    };
    assert_eq!(syscall(LSEEK, &[stats_fd as usize, 0, SEEK_SET]), 0);
    let small = Text {
        at: small_at,
        len: read_fd_with_chunk(m, stats_fd as usize, small_at, STATS_CAP, 7),
    };
    assert_eq!(syscall(CLOSE, &[stats_fd as usize]), 0);
    write_control(m, stats_mode_path.0, b"off\n");
    let before_fuse = Text {
        at: before_at,
        len: read_all_with_chunk(m, stats_path.0, before_at, STATS_CAP, 64),
    };
    drive_minimal_fuse_request(m);
    let after_fuse = Text {
        at: after_at,
        len: read_all_with_chunk(m, stats_path.0, after_at, STATS_CAP, 64),
    };

    write_control_at(stats_mode_path.0, original_mode.at, original_mode.len);
    let len = read_all_with_chunk(m, stats_mode_path.0, temp, 256, 64);
    assert!(
        same(Text { at: temp, len }, original_mode),
        "stats_mode is not what it was"
    );
    assert_eq!(syscall(UMOUNT2, &[root.0, 0]), 0);
    assert_eq!(syscall(RMDIR, &[root.0]), 0);

    assert!(!whole.is_empty());
    assert!(
        same(whole, small),
        "the read in pieces of 7 is not the whole"
    );

    expect_field(whole, "[fuse]\n");
    expect_field(whole, "always_on aggregate_transport,quiescence_owner\n");
    expect_field(whole, "light direct_read_dma,read_size_buckets\n");
    expect_field(whole, "init_epoch ");
    expect_field(whole, "negotiated_max_read_bytes ");
    expect_field(whole, "negotiated_max_write_bytes ");
    expect_field(whole, "negotiated_max_pages ");
    expect_field(whole, "negotiated_max_readahead_bytes ");
    expect_field(whole, "negotiated_async_read ");
    expect_field(whole, "negotiated_writeback_cache ");
    expect_field(whole, "effective_read_payload_limit_bytes ");
    expect_field(whole, "effective_write_payload_limit_bytes ");
    expect_field(whole, "request_queue_current ");
    expect_field(whole, "dispatch_current ");
    expect_field(whole, "processing_current ");
    expect_field(whole, "read_reservation_current ");
    expect_field(whole, "invalidation_launder_batches_total ");
    expect_field(whole, "invalidation_launder_pages_total ");
    expect_field(whole, "mmap_writeback_admission_retries_total ");
    expect_field(whole, "requests_queued_total ");
    expect_field(whole, "requests_dequeued_total ");
    expect_field(whole, "requests_replied_ok_total ");
    expect_field(whole, "requests_replied_err_total ");
    expect_field(whole, "requests_aborted_total ");
    expect_field(whole, "requests_dropped_umount_total ");
    expect_field(whole, "read_buffer_too_small_total ");
    expect_field(whole, "reply_payload_transfer_count_total ");
    expect_field(whole, "reply_payload_transfer_bytes_total ");
    expect_field(whole, "reply_payload_copy_count_total ");
    expect_field(whole, "dev_fuse_input_copy_count_total ");
    expect_field(whole, "dev_fuse_input_copy_bytes_total ");
    expect_field(whole, "virtiofs_compat_copy_count_total ");
    expect_field(whole, "virtiofs_compat_copy_bytes_total ");

    expect_counter_increased(before_fuse, after_fuse, "requests_queued_total");
    assert_eq!(parse_counter(after_fuse, "request_queue_current"), 0);
    assert_eq!(parse_counter(after_fuse, "dispatch_current"), 0);
    assert_eq!(parse_counter(after_fuse, "processing_current"), 0);
    assert_eq!(parse_counter(after_fuse, "read_reservation_current"), 0);
    let negotiated_max_write = parse_counter(after_fuse, "negotiated_max_write_bytes");
    let negotiated_max_pages = parse_counter(after_fuse, "negotiated_max_pages");
    assert!(negotiated_max_write >= 4096);
    assert!(negotiated_max_pages >= 1);
    assert!(negotiated_max_write <= 1024 * 1024);
    assert_eq!(parse_counter(after_fuse, "negotiated_writeback_cache"), 0);
    let expected_write_pages = 64i64
        .min(negotiated_max_pages)
        .min(negotiated_max_write / 4096);
    assert_eq!(
        expected_write_pages * 4096,
        parse_counter(after_fuse, "effective_write_payload_limit_bytes")
    );

    expect_field(whole, "[virtiofs]\n");
    expect_field(whole, "device_queue_depth_max ");
    expect_field(whole, "hiprio_vring_size_configured ");
    expect_field(whole, "request_queue_count_configured ");
    expect_field(whole, "request_vring_size_min_configured ");
    expect_field(whole, "request_vring_size_max_configured ");
    expect_field(whole, "sg_limit_pages_configured ");
    expect_field(whole, "inflight_current ");
    expect_field(whole, "inflight_peak ");
    expect_field(whole, "hiprio_inflight_current ");
    expect_field(whole, "hiprio_inflight_peak ");
    expect_field(whole, "request_inflight_current ");
    expect_field(whole, "request_inflight_peak ");
    expect_field(whole, "queue_full_blocked_current ");
    expect_field(whole, "reply_retained_current ");
    expect_field(whole, "reply_retained_peak ");
    expect_field(whole, "reply_retained_capacity_bytes_current ");
    expect_field(whole, "reply_retained_capacity_bytes_peak ");
    expect_field(whole, "reply_credit_blocked_total ");
    expect_field(whole, "reply_credit_blocked_wake_total ");
    expect_field(whole, "bridge_loop_iterations_total ");
    expect_field(whole, "bridge_idle_sleeps_total ");
    expect_field(whole, "virtqueue_full_total ");
    expect_field(whole, "virtqueue_not_ready_total ");
    expect_field(whole, "bridge_request_clone_bytes ");
    expect_field(whole, "response_buffer_alloc_bytes ");
    expect_field(whole, "response_buffer_reuse_count ");
    expect_field(whole, "response_buffer_zero_bytes ");
    expect_field(whole, "response_pool_dropped_count ");
    expect_field(whole, "bytes_submitted_total ");
    expect_field(whole, "bytes_completed_total ");
    expect_field(whole, "bridge_waits_total ");
    expect_field(whole, "bridge_wait_exit_request_pending_total ");
    expect_field(whole, "bridge_wait_exit_completion_total ");
    expect_field(whole, "bridge_wait_exit_teardown_total ");
    expect_field(whole, "bridge_wait_exit_disconnect_total ");
    expect_field(whole, "bridge_wait_exit_spurious_total ");
    expect_field(whole, "bridge_wake_request_total ");
    expect_field(whole, "bridge_wake_completion_total ");
    expect_field(whole, "bridge_wake_reply_released_total ");
    expect_field(whole, "bridge_wake_teardown_total ");
    expect_field(whole, "bridge_wake_disconnect_total ");
    expect_field(whole, "bridge_irq_no_active_conn_total ");
    expect_field(whole, "bridge_irq_stale_session_total ");
    expect_field(whole, "bridge_irq_weak_upgrade_failed_total ");
    expect_field(whole, "bridge_queue_full_blocked_total ");
    expect_field(whole, "bridge_queue_full_retry_total ");
    expect_field(whole, "bridge_queue_full_retry_after_completion_total ");
    expect_field(whole, "bridge_queue_full_retry_success_total ");
    expect_field(whole, "hiprio_queue_full_total ");
    expect_field(whole, "request_queue_full_total ");
    expect_field(whole, "[virtiofs_opcode]\n");
    expect_field(whole, "opcode_1_requests_total ");
    expect_field(whole, "opcode_15_request_bridge_copy_bytes ");
    expect_field(whole, "opcode_16_response_buffer_alloc_count ");
    expect_field(whole, "opcode_16_response_buffer_zero_bytes ");
    expect_field(whole, "opcode_63_reply_payload_copy_bytes ");
    expect_field(whole, "opcode_63_reply_payload_transfer_count ");
    expect_field(whole, "opcode_63_reply_payload_transfer_bytes ");

    assert!(parse_counter(whole, "device_queue_depth_max") >= 0);
    assert!(parse_counter(whole, "hiprio_vring_size_configured") >= 0);
    assert!(parse_counter(whole, "request_queue_count_configured") >= 0);
    assert!(parse_counter(whole, "request_vring_size_min_configured") >= 0);
    assert!(parse_counter(whole, "request_vring_size_max_configured") >= 0);
    assert!(parse_counter(whole, "sg_limit_pages_configured") >= 0);
    assert!(parse_counter(whole, "inflight_current") >= 0);
    assert!(parse_counter(whole, "inflight_peak") >= 0);

    expect_counter_increased(whole, after_fuse, "requests_queued_total");
    expect_counter_increased(whole, after_fuse, "requests_dequeued_total");
    expect_counter_increased(whole, after_fuse, "requests_replied_ok_total");
    expect_counter_increased(whole, after_fuse, "bytes_reply_payload_cloned_total");
    expect_counter_increased(whole, after_fuse, "dev_fuse_input_copy_count_total");
    expect_counter_increased(whole, after_fuse, "dev_fuse_input_copy_bytes_total");
    assert_eq!(
        parse_counter(whole, "reply_payload_transfer_count_total"),
        parse_counter(after_fuse, "reply_payload_transfer_count_total")
    );
    assert_eq!(
        parse_counter(whole, "virtiofs_compat_copy_count_total"),
        parse_counter(after_fuse, "virtiofs_compat_copy_count_total")
    );
}

pub fn main() {
    let mut m = User::new(0x10_0000);
    stats_file_exists_and_supports_offset_reads(&mut m);
    exit_group(0)
}
