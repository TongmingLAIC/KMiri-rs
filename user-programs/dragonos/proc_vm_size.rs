//! DragonOS, `process/proc_vm_size.cc`: `VmSize` of `/proc/<pid>/status`
//! against `stat` field 23 and `statm` field 1; mappings that are never touched,
//! `mprotect` splits and a partial `munmap`; a `MAP_FIXED` replacement and one
//! that must fail; the data limit with `brk`; what a fork keeps; a thread's view
//! of the same address space; a snapshot at EOF that refreshes after a rewind;
//! `VmPeak` across growth, `mremap` and `MADV_DONTFORK`; the `stat` and `statm`
//! of a thread whose leader has exited; and the three files of a process that
//! execs and exits.
//! From `process/proc_vm_size.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const POLL: usize = 7;
const LSEEK: usize = 8;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const BRK: usize = 12;
const MREMAP: usize = 25;
const MADVISE: usize = 28;
const CLOCK_NANOSLEEP: usize = 230;
const EXECVE: usize = 59;
const EXIT: usize = 60;
const WAIT4: usize = 61;
const KILL: usize = 62;
const GETTID: usize = 186;
const WAITID: usize = 247;
const OPENAT: usize = 257;
const PIPE2: usize = 293;
const PRLIMIT64: usize = 302;

const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_EXEC: usize = 4;
const MAP_PRIVATE: usize = 2;
const MAP_FIXED: usize = 0x10;
const MAP_ANONYMOUS: usize = 0x20;
const MREMAP_MAYMOVE: usize = 1;
const MREMAP_FIXED: usize = 2;
const MREMAP_DONTUNMAP: usize = 4;
const MADV_DONTFORK: usize = 10;
const RLIMIT_DATA: usize = 2;
const RLIMIT_AS: usize = 9;
const POLLIN: usize = 1;
const SEEK_SET: usize = 0;
const SIGKILL: usize = 9;
const P_PID: usize = 1;
const WEXITED: usize = 4;
const WNOWAIT: usize = 0x100_0000;
const CLD_EXITED: i32 = 1;

/// `siginfo_t` of a child that exited: its size, `si_code` and `si_status`.
const SIGINFO_SIZE: usize = 128;
const SI_CODE: usize = 8;
const SI_STATUS: usize = 24;

/// The flags of a process in `/proc/<pid>/stat`.
const PF_EXITING: u64 = 0x4;
const PF_FORKNOEXEC: u64 = 0x40;

const EINTR: isize = 4;
const EINVAL: isize = 22;
const ENOMEM: isize = 12;

const PAGE: usize = 0x1000;
const CAP: usize = 16384;
const PATH_CAP: usize = 128;

/// The fixed buffers of the program: what the C program has on its stack.
#[derive(Clone, Copy)]
struct Buffers {
    /// `data[16384]` of the file readers.
    data: UPtr<u8>,
    /// `text[16384]` of the thread.
    text: UPtr<u8>,
    /// `path[80]` and `path[100]`.
    path: UPtr<u8>,
    /// The thread's own `path[100]`.
    task_path: UPtr<u8>,
}

#[derive(Clone, Copy)]
struct VmSnapshot {
    size: usize,
    peak: usize,
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// `while (*field == ' ') ++field;`
fn skip_spaces(p: UPtr<u8>, at: &mut usize) {
    while *at < CAP && p.at(*at).load() == b' ' {
        *at += 1;
    }
}

/// The whitespace that `sscanf` skips.
fn skip_ws(p: UPtr<u8>, at: &mut usize) {
    while *at < CAP && is_space(p.at(*at).load()) {
        *at += 1;
    }
}

/// `strchr(&p[from], byte)`.
fn find_byte(p: UPtr<u8>, from: usize, byte: u8) -> Option<usize> {
    let mut i = from;
    while i < CAP {
        let c = p.at(i).load();
        if c == byte {
            return Some(i);
        }
        if c == 0 {
            return None;
        }
        i += 1;
    }
    None
}

/// `strrchr(p, byte)`.
fn find_last_byte(p: UPtr<u8>, byte: u8) -> Option<usize> {
    let mut last = None;
    let mut i = 0;
    while i < CAP {
        let c = p.at(i).load();
        if c == 0 {
            break;
        }
        if c == byte {
            last = Some(i);
        }
        i += 1;
    }
    last
}

/// `strstr(&p[from], needle)`.
fn find_substring(p: UPtr<u8>, from: usize, needle: &[u8]) -> Option<usize> {
    let mut i = from;
    while i < CAP && p.at(i).load() != 0 {
        if i + needle.len() <= CAP && p.at(i).holds(needle) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// `strtoull(&p[at], &end, 10)`: the value and where it ended.
fn parse_u64(p: UPtr<u8>, at: usize) -> (Option<u64>, usize) {
    let mut i = at;
    while i < CAP && is_space(p.at(i).load()) {
        i += 1;
    }
    let start = i;
    let mut value = 0u64;
    while i < CAP && p.at(i).load().is_ascii_digit() {
        value = value
            .saturating_mul(10)
            .saturating_add((p.at(i).load() - b'0') as u64);
        i += 1;
    }
    if i == start {
        (None, at)
    } else {
        (Some(value), i)
    }
}

/// `ParseVmField`.
fn parse_vm_field(p: UPtr<u8>, key: &[u8]) -> Option<usize> {
    let mut line = 0;
    while line < CAP && p.at(line).load() != 0 {
        if line + key.len() <= CAP && p.at(line).holds(key) {
            let mut value = line + key.len();
            while value < CAP && (p.at(value).load() == b' ' || p.at(value).load() == b'\t') {
                value += 1;
            }
            let (kb, end) = parse_u64(p, value);
            let kb = kb?;
            if kb > (usize::MAX / 1024) as u64 {
                return None;
            }
            let mut after = end;
            while after < CAP && (p.at(after).load() == b' ' || p.at(after).load() == b'\t') {
                after += 1;
            }
            if after + 2 >= CAP {
                return None;
            }
            if p.at(after).load() != b'k' || p.at(after + 1).load() != b'B' {
                return None;
            }
            let terminator = p.at(after + 2).load();
            if terminator != b'\n' && terminator != 0 {
                return None;
            }
            return Some(kb as usize * 1024);
        }
        line = find_byte(p, line, b'\n')? + 1;
    }
    None
}

fn parse_vm_size(p: UPtr<u8>) -> Option<usize> {
    parse_vm_field(p, b"VmSize:")
}

/// `ParseStatFlags`: field 9 of `/proc/<pid>/stat`.
fn parse_stat_flags(p: UPtr<u8>) -> Option<u64> {
    let mut at = find_last_byte(p, b')')? + 1;
    // Field 3 is a character, fields 4-8 are signed numbers.
    skip_ws(p, &mut at);
    if p.at(at).load() == 0 {
        return None;
    }
    at += 1;
    for _ in 4..9 {
        skip_ws(p, &mut at);
        if p.at(at).load() == b'-' {
            at += 1;
        }
        let (value, end) = parse_u64(p, at);
        value?;
        at = end;
    }
    parse_u64(p, at).0
}

/// `ParseStatSize`: field 23 of `/proc/<pid>/stat`.
fn parse_stat_size(p: UPtr<u8>) -> Option<usize> {
    let mut i = find_last_byte(p, b')')? + 1;
    for _ in 3..23 {
        skip_spaces(p, &mut i);
        while i < CAP && p.at(i).load() != 0 && p.at(i).load() != b' ' {
            i += 1;
        }
        if i >= CAP || p.at(i).load() == 0 {
            return None;
        }
    }
    parse_u64(p, i).0.map(|value| value as usize)
}

/// `ParseStatmSize`: field 1 of `/proc/<pid>/statm`, in pages.
fn parse_statm_size(p: UPtr<u8>) -> Option<usize> {
    let (pages, _) = parse_u64(p, 0);
    let pages = pages?;
    if pages > (usize::MAX / PAGE) as u64 {
        return None;
    }
    Some(pages as usize * PAGE)
}

/// The bytes and the terminating zero of a C string.
fn put_bytes(p: UPtr<u8>, bytes: &[u8]) {
    let mut i = 0;
    while i < bytes.len() {
        p.at(i).store(bytes[i]);
        i += 1;
    }
    p.at(i).store(0);
}

/// The decimal digits of `number`.
fn put_number(p: UPtr<u8>, at: &mut usize, number: usize) {
    let mut digits = [0u8; 20];
    let mut count = 0;
    let mut value = number;
    loop {
        digits[count] = b'0' + (value % 10) as u8;
        count += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    while count > 0 {
        count -= 1;
        p.at(*at).store(digits[count]);
        *at += 1;
    }
}

/// `snprintf(path, size, "<prefix><number><suffix>")`.
fn put_path_one(p: UPtr<u8>, prefix: &[u8], number: usize, suffix: &[u8]) {
    let mut i = 0;
    while i < prefix.len() {
        p.at(i).store(prefix[i]);
        i += 1;
    }
    put_number(p, &mut i, number);
    let mut j = 0;
    while j < suffix.len() {
        p.at(i).store(suffix[j]);
        i += 1;
        j += 1;
    }
    p.at(i).store(0);
}

/// `snprintf(path, size, "/proc/<pid>/task/<tid><file>")`.
fn put_task_path(p: UPtr<u8>, pid: usize, tid: usize, file: &[u8]) {
    let mut i = 0;
    while i < 6 {
        p.at(i).store(b"/proc/"[i]);
        i += 1;
    }
    put_number(p, &mut i, pid);
    let mut j = 0;
    while j < 6 {
        p.at(i).store(b"/task/"[j]);
        i += 1;
        j += 1;
    }
    put_number(p, &mut i, tid);
    let mut j = 0;
    while j < file.len() {
        p.at(i).store(file[j]);
        i += 1;
        j += 1;
    }
    p.at(i).store(0);
}

/// `ReadFd`: the whole file into `buffer`, zero-terminated.
fn read_fd(fd: usize, buffer: UPtr<u8>, capacity: usize) -> bool {
    let mut used = 0;
    while used + 1 < capacity {
        let count = syscall(READ, &[fd, buffer.at(used).0, capacity - used - 1]);
        if count == -EINTR {
            continue;
        }
        if count < 0 {
            return false;
        }
        if count == 0 {
            buffer.at(used).store(0);
            return true;
        }
        used += count as usize;
    }
    false
}

/// `ReadFile`.
fn read_file(path: UPtr<u8>, buffer: UPtr<u8>, capacity: usize) -> bool {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path.0, O_RDONLY, 0]);
    if fd < 0 {
        return false;
    }
    let read = read_fd(fd as usize, buffer, capacity);
    syscall(CLOSE, &[fd as usize]);
    read
}

/// `VmSize(&bytes, pid)`.
fn vm_size(b: Buffers, pid: usize) -> Option<usize> {
    if pid == 0 {
        put_bytes(b.path, b"/proc/self/status");
    } else {
        put_path_one(b.path, b"/proc/", pid, b"/status");
    }
    if !read_file(b.path, b.data, CAP) {
        return None;
    }
    parse_vm_size(b.data)
}

/// `Snapshot(&out, pid)`.
fn snapshot(b: Buffers, pid: usize) -> Option<VmSnapshot> {
    if pid == 0 {
        put_bytes(b.path, b"/proc/self/status");
    } else {
        put_path_one(b.path, b"/proc/", pid, b"/status");
    }
    if !read_file(b.path, b.data, CAP) {
        return None;
    }
    Some(VmSnapshot {
        size: parse_vm_size(b.data)?,
        peak: parse_vm_field(b.data, b"VmPeak:")?,
    })
}

/// A `PROT_NONE` anonymous mapping that unmaps itself.
struct Mapping {
    ptr: usize,
    size: usize,
}

impl Mapping {
    fn new(size: usize) -> Mapping {
        let ptr = ok(syscall(
            MMAP,
            &[
                0,
                size,
                PROT_NONE,
                MAP_PRIVATE | MAP_ANONYMOUS,
                usize::MAX,
                0,
            ],
        ));
        Mapping { ptr, size }
    }

    /// `UnmapTail`.
    fn unmap_tail(&mut self, retained: usize) -> isize {
        if retained >= self.size {
            return -EINVAL;
        }
        let rc = syscall(MUNMAP, &[self.ptr + retained, self.size - retained]);
        if rc == 0 {
            self.size = retained;
        }
        rc
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        syscall(MUNMAP, &[self.ptr, self.size]);
    }
}

/// `ExpectChildSuccess`.
fn expect_child_success(m: &mut User, pid: usize) {
    let status = m.room::<i32>(1);
    assert_eq!(syscall(WAIT4, &[pid, status.0, 0, 0]), pid as isize);
    let status = status.load();
    assert_eq!(status & 0x7f, 0);
    assert_eq!((status >> 8) & 0xff, 0);
}

/// `Transfer`: all of `length`, polling before each read.
fn transfer(fd: usize, data: UPtr<u8>, length: usize, writing: bool, event: UPtr<u8>) -> bool {
    let mut offset = 0;
    while offset < length {
        if !writing {
            event.field::<i32>(0).store(fd as i32);
            event.field::<u16>(4).store(POLLIN as u16);
            event.field::<u16>(6).store(0);
            let mut ready;
            loop {
                ready = syscall(POLL, &[event.0, 1, 5000]);
                if ready != -EINTR {
                    break;
                }
            }
            if ready <= 0 {
                return false;
            }
        }
        let n = if writing {
            syscall(WRITE, &[fd, data.at(offset).0, length - offset])
        } else {
            syscall(READ, &[fd, data.at(offset).0, length - offset])
        };
        if n == -EINTR {
            continue;
        }
        if n <= 0 {
            return false;
        }
        offset += n as usize;
    }
    true
}

/// `ProcVmSize.MatchesStatAndStatm`.
fn matches_stat_and_statm(b: Buffers) {
    let size = vm_size(b, 0);
    assert!(size.is_some(), "VmSize failed");
    let size = size.unwrap();
    assert!(size > 0);

    put_bytes(b.path, b"/proc/self/statm");
    assert!(read_file(b.path, b.data, CAP));
    let (pages, _) = parse_u64(b.data, 0);
    assert!(pages.is_some(), "statm has no size");
    assert_eq!(size, pages.unwrap() as usize * PAGE);

    put_bytes(b.path, b"/proc/self/stat");
    assert!(read_file(b.path, b.data, CAP));
    let paren = find_last_byte(b.data, b')');
    assert!(paren.is_some(), "stat has no comm");
    let mut field = paren.unwrap() + 1;
    for _ in 3..23 {
        while field < CAP && b.data.at(field).load() == b' ' {
            field += 1;
        }
        while field < CAP && b.data.at(field).load() != 0 && b.data.at(field).load() != b' ' {
            field += 1;
        }
        assert_ne!(b.data.at(field).load(), 0);
    }
    let (value, _) = parse_u64(b.data, field);
    assert!(value.is_some(), "stat has no vsize");
    assert_eq!(size, value.unwrap() as usize);
}

/// The `expect_text` of `StatmTextCountsMainElfCodeSpan`: the seven fields of
/// `/proc/self/statm`. The equality with the executable's page span is left out:
/// a Rust program linked into the kernel has no auxiliary vector and no ELF
/// program headers to count. Returns the field that the C compares with it, the
/// size of the code.
fn expect_statm_text(b: Buffers) -> u64 {
    put_bytes(b.path, b"/proc/self/statm");
    assert!(read_file(b.path, b.data, 256));
    let mut at = 0;
    let mut fields = [0; 7];
    for field in &mut fields {
        let (value, end) = parse_u64(b.data, at);
        assert!(value.is_some(), "sscanf read fewer than seven fields");
        *field = value.unwrap();
        at = end;
    }
    skip_ws(b.data, &mut at);
    assert_eq!(b.data.at(at).load(), 0, "the %c of sscanf must not match");
    fields[3]
}

/// `ProcVmSize.StatmTextCountsMainElfCodeSpan`.
fn statm_text_counts_main_elf_code_span(b: Buffers) {
    assert!(PAGE > 0);
    let text = expect_statm_text(b);
    assert!(text > 0);
    let extra_code = Mapping::new(PAGE);
    assert_eq!(
        syscall(MPROTECT, &[extra_code.ptr, PAGE, PROT_READ | PROT_EXEC]),
        0
    );
    // The executable is the same, whatever else is executable.
    assert_eq!(expect_statm_text(b), text);
}

/// `ProcVmSize.UntouchedMappingsSplitsAndPartialUnmap`.
fn untouched_mappings_splits_and_partial_unmap(b: Buffers) {
    let before = vm_size(b, 0);
    assert!(before.is_some());
    let before = before.unwrap();
    let mapping = Mapping::new(3 * PAGE - 1);
    let after = vm_size(b, 0);
    assert!(after.is_some());
    assert_eq!(after.unwrap(), before + 3 * PAGE);
    let middle = mapping.ptr + PAGE;
    assert_eq!(syscall(MPROTECT, &[middle, PAGE, PROT_READ]), 0);
    let after = vm_size(b, 0);
    assert!(after.is_some());
    assert_eq!(after.unwrap(), before + 3 * PAGE);
    assert_eq!(syscall(MUNMAP, &[middle, PAGE]), 0);
    let after = vm_size(b, 0);
    assert!(after.is_some());
    assert_eq!(after.unwrap(), before + 2 * PAGE);
}

/// `ProcVmSize.FixedReplacementAndFailedMappingDoNotGrow`.
fn fixed_replacement_and_failed_mapping_do_not_grow(b: Buffers) {
    let mapping = Mapping::new(3 * PAGE);
    let before = vm_size(b, 0);
    assert!(before.is_some());
    let before = before.unwrap();
    let middle = mapping.ptr + PAGE;
    assert_eq!(
        syscall(
            MMAP,
            &[
                middle,
                PAGE,
                PROT_READ,
                MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED,
                usize::MAX,
                0
            ]
        ),
        middle as isize
    );
    let after = vm_size(b, 0);
    assert!(after.is_some());
    assert_eq!(after.unwrap(), before);
    assert_eq!(
        syscall(
            MMAP,
            &[
                middle + 1,
                PAGE,
                PROT_NONE,
                MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED,
                usize::MAX,
                0
            ]
        ),
        -EINVAL
    );
    let after = vm_size(b, 0);
    assert!(after.is_some());
    assert_eq!(after.unwrap(), before);
}

/// `ProcVmSize.RawBrkHonorsDataLimitAndTracksGrowthAndShrink`.
fn raw_brk_honors_data_limit_and_tracks_growth_and_shrink(m: &mut User, b: Buffers) {
    let original = m.room::<[u64; 2]>(1);
    let blocked = m.room::<[u64; 2]>(1);
    let child = fork_tid(m.room(1), move || {
        let old = syscall(BRK, &[0]) as usize;
        let grown = (old + PAGE - 1) / PAGE * PAGE + 4 * PAGE;
        let before = vm_size(b, 0);
        let before = match before {
            Some(value) => value,
            None => exit_group(1),
        };
        if syscall(PRLIMIT64, &[0, RLIMIT_DATA, 0, original.0]) != 0 {
            exit_group(6);
        }
        let [_, max] = original.load();
        blocked.store([0, max]);
        if syscall(PRLIMIT64, &[0, RLIMIT_DATA, blocked.0, 0]) != 0 {
            exit_group(7);
        }
        if syscall(BRK, &[grown]) as usize != old {
            exit_group(8);
        }
        if vm_size(b, 0) != Some(before) {
            exit_group(9);
        }
        if syscall(PRLIMIT64, &[0, RLIMIT_DATA, original.0, 0]) != 0 {
            exit_group(10);
        }
        if syscall(BRK, &[grown]) as usize != grown {
            exit_group(2);
        }
        if vm_size(b, 0) != Some(before + 4 * PAGE) {
            exit_group(3);
        }
        if syscall(BRK, &[old]) as usize != old {
            exit_group(4);
        }
        if vm_size(b, 0) != Some(before) {
            exit_group(5);
        }
        0
    });
    assert!(child >= 0);
    expect_child_success(m, child as usize);
}

/// `ProcVmSize.ForkKeepsIndependentAccounting`.
fn fork_keeps_independent_accounting(m: &mut User, b: Buffers) {
    let mapping = Mapping::new(4 * PAGE);
    let ptr = mapping.ptr;
    let size = mapping.size;
    let parent = vm_size(b, 0);
    assert!(parent.is_some());
    let parent = parent.unwrap();
    let child = fork_tid(m.room(1), move || {
        let before = vm_size(b, 0);
        if before != Some(parent) {
            exit_group(1);
        }
        if syscall(MUNMAP, &[ptr, size]) != 0 {
            exit_group(2);
        }
        if vm_size(b, 0) != Some(parent - 4 * PAGE) {
            exit_group(3);
        }
        0
    });
    assert!(child >= 0);
    expect_child_success(m, child as usize);
    let after = vm_size(b, 0);
    assert!(after.is_some());
    assert_eq!(after.unwrap(), parent);
}

/// `ProcVmSize.ThreadSharesAddressSpaceView`.
fn thread_shares_address_space_view(m: &mut User, b: Buffers) {
    let result = m.value(0u32);
    let thread = spawn(move || {
        let tid = syscall(GETTID, &[]) as usize;
        put_path_one(b.task_path, b"/proc/self/task/", tid, b"/status");
        let mut ok = read_file(b.task_path, b.text, CAP);
        let thread_size = if ok { parse_vm_size(b.text) } else { None };
        ok = thread_size.is_some();
        let process_size = if ok { vm_size(b, 0) } else { None };
        ok = ok && process_size == thread_size;
        result.store(ok as u32);
    });
    thread.join();
    assert_eq!(result.load(), 1);
}

/// `ProcVmSize.SnapshotStaysAtEofAndRewindRefreshes`.
fn snapshot_stays_at_eof_and_rewind_refreshes(b: Buffers) {
    put_bytes(b.path, b"/proc/self/status");
    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, b.path.0, O_RDONLY, 0]));
    // The buffer still holds the text that the thread read.
    b.data.store(0);
    assert!(read_fd(fd, b.data, CAP));
    let before = parse_vm_size(b.data);
    assert!(before.is_some());
    let before = before.unwrap();
    {
        let _mapping = Mapping::new(3 * PAGE);
        assert_eq!(syscall(READ, &[fd, b.data.0, 1]), 0);
        assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_SET]), 0);
        assert!(read_fd(fd, b.data, CAP));
        let after = parse_vm_size(b.data);
        assert!(after.is_some());
        assert_eq!(after.unwrap(), before + 3 * PAGE);
    }
    syscall(CLOSE, &[fd]);
}

/// `ProcVmSize.PeakRetainsGrowthWithoutCountingSplitsOrReplacement`.
fn peak_retains_growth_without_counting_splits_or_replacement(m: &mut User, b: Buffers) {
    let child = fork_tid(m.room(1), move || {
        let before = match snapshot(b, 0) {
            Some(value) => value,
            None => exit_group(1),
        };
        if before.peak < before.size {
            exit_group(1);
        }
        let span = before.peak - before.size + 16 * PAGE;
        let mapping = Mapping::new(span);
        let grown = match snapshot(b, 0) {
            Some(value) => value,
            None => exit_group(2),
        };
        if grown.size != before.size + span || grown.peak != grown.size {
            exit_group(3);
        }
        let middle = mapping.ptr + PAGE;
        if syscall(MPROTECT, &[middle, PAGE, PROT_READ]) != 0 {
            exit_group(4);
        }
        let changed = match snapshot(b, 0) {
            Some(value) => value,
            None => exit_group(4),
        };
        if changed.size != grown.size || changed.peak != grown.peak {
            exit_group(5);
        }
        if syscall(
            MMAP,
            &[
                middle,
                PAGE,
                PROT_NONE,
                MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED,
                usize::MAX,
                0,
            ],
        ) != middle as isize
        {
            exit_group(6);
        }
        let changed = match snapshot(b, 0) {
            Some(value) => value,
            None => exit_group(7),
        };
        if changed.peak != grown.peak {
            exit_group(7);
        }
        if syscall(MUNMAP, &[mapping.ptr, span]) != 0 {
            exit_group(8);
        }
        let shrunk = match snapshot(b, 0) {
            Some(value) => value,
            None => exit_group(8),
        };
        if shrunk.size != before.size || shrunk.peak != grown.peak {
            exit_group(9);
        }
        exit_group(0)
    });
    assert!(child >= 0);
    expect_child_success(m, child as usize);
}

/// `ProcVmSize.MremapPeakCountsCommittedGrowthOnly`.
fn mremap_peak_counts_committed_growth_only(m: &mut User, b: Buffers) {
    let span = 8 * PAGE;
    let mut source = Mapping::new(4 * span);
    let destination = source.ptr + 2 * span;
    assert_eq!(source.unmap_tail(span), 0);
    let source_ptr = source.ptr;
    let limit = m.room::<[u64; 2]>(1);
    for mode in 0..4usize {
        let child = fork_tid(m.room(1), move || {
            let before = match snapshot(b, 0) {
                Some(value) => value,
                None => exit_group(1),
            };
            if before.peak != before.size {
                exit_group(1);
            }
            let new_span = if mode == 0 { span } else { 2 * span };
            let mut flags = MREMAP_MAYMOVE | MREMAP_FIXED;
            if mode == 3 {
                flags |= MREMAP_DONTUNMAP;
            }
            if mode == 2 {
                if syscall(PRLIMIT64, &[0, RLIMIT_AS, 0, limit.0]) != 0 {
                    exit_group(2);
                }
                let [_, max] = limit.load();
                limit.store([before.size as u64, max]);
                if syscall(PRLIMIT64, &[0, RLIMIT_AS, limit.0, 0]) != 0 {
                    exit_group(3);
                }
            }
            let final_span = if mode == 3 { span } else { new_span };
            let result = syscall(MREMAP, &[source_ptr, span, final_span, flags, destination]);
            if mode == 2 {
                if result != -ENOMEM {
                    exit_group(4);
                }
            } else if result != destination as isize {
                exit_group(5);
            }
            let after = match snapshot(b, 0) {
                Some(value) => value,
                None => exit_group(6),
            };
            let growth = if mode == 1 || mode == 3 { span } else { 0 };
            if after.size != before.size + growth || after.peak != after.size {
                exit_group(7);
            }
            exit_group(0)
        });
        assert!(child >= 0);
        expect_child_success(m, child as usize);
    }
}

/// `ProcVmSize.ForkPeakStartsAtCopiedMappingsExcludingDontFork`.
fn fork_peak_starts_at_copied_mappings_excluding_dontfork(m: &mut User, b: Buffers) {
    let span = 8 * PAGE;
    let omitted = Mapping::new(span);
    let _copied = Mapping::new(span);
    assert_eq!(syscall(MADVISE, &[omitted.ptr, span, MADV_DONTFORK]), 0);
    let parent = snapshot(b, 0);
    assert!(parent.is_some());
    let parent = parent.unwrap();
    let child = fork_tid(m.room(1), move || {
        let snap = match snapshot(b, 0) {
            Some(value) => value,
            None => exit_group(1),
        };
        if snap.size != parent.size - span || snap.peak != snap.size {
            exit_group(2);
        }
        exit_group(0)
    });
    assert!(child >= 0);
    expect_child_success(m, child as usize);
}

/// `ProcVmSize.StatAndStatmSnapshotsRefreshAfterRewind`.
fn stat_and_statm_snapshots_refresh_after_rewind(b: Buffers) {
    for i in 0..2 {
        let path = if i == 0 {
            "/proc/self/stat"
        } else {
            "/proc/self/statm"
        };
        put_bytes(b.path, path.as_bytes());
        let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, b.path.0, O_RDONLY, 0]));
        assert!(read_fd(fd, b.data, CAP));
        let before = if i == 1 {
            parse_statm_size(b.data)
        } else {
            parse_stat_size(b.data)
        };
        assert!(before.is_some());
        let before = before.unwrap();
        {
            let _mapping = Mapping::new(3 * PAGE);
            assert_eq!(syscall(READ, &[fd, b.data.0, 1]), 0);
            assert_eq!(syscall(LSEEK, &[fd, 0, SEEK_SET]), 0);
            assert!(read_fd(fd, b.data, CAP));
            let after = if i == 1 {
                parse_statm_size(b.data)
            } else {
                parse_stat_size(b.data)
            };
            assert!(after.is_some());
            assert_eq!(after.unwrap(), before + 3 * PAGE);
        }
        syscall(CLOSE, &[fd]);
    }
}

/// `ProcVmSize.LiveThreadStatmSurvivesLeaderExit`.
fn live_thread_statm_survives_leader_exit(m: &mut User, b: Buffers) {
    let report = m.room::<i32>(2);
    assert_eq!(syscall(PIPE2, &[report.0, 0]), 0);
    let release = m.room::<i32>(2);
    assert_eq!(syscall(PIPE2, &[release.0, 0]), 0);
    let report0 = report.at(0).load();
    let report1 = report.at(1).load();
    let release0 = release.at(0).load();
    let release1 = release.at(1).load();

    let parent_event = m.room::<u8>(8);
    let parent_tid = m.value(0u32);
    let parent_go = m.value(0u8);
    let worker_tid = m.value(0u32);
    let worker_go = m.value(0u8);
    let worker_event = m.room::<u8>(8);
    let sleep_spec = m.value([0i64, 10_000_000i64]);

    let child = fork_tid(m.room(1), move || {
        syscall(CLOSE, &[report0 as usize]);
        syscall(CLOSE, &[release1 as usize]);
        spawn(move || {
            let tid = syscall(GETTID, &[]) as u32;
            worker_tid.store(tid);
            let ok = transfer(
                report1 as usize,
                worker_tid.field::<u8>(0),
                4,
                true,
                worker_event,
            ) && transfer(release0 as usize, worker_go, 1, false, worker_event);
            if ok {
                exit_group(0)
            } else {
                exit_group(20)
            }
        });
        syscall(EXIT, &[0]);
        unreachable!()
    });
    assert!(child >= 0);
    let child = child as usize;

    assert!(transfer(
        report0 as usize,
        parent_tid.field::<u8>(0),
        4,
        false,
        parent_event
    ));

    put_path_one(b.path, b"/proc/", child, b"/status");
    let mut exited = false;
    for _ in 0..500 {
        if exited {
            break;
        }
        if read_file(b.path, b.data, CAP) {
            if let Some(state) = find_substring(b.data, 0, b"\nState:") {
                exited = find_substring(b.data, state, b"Exited").is_some()
                    || find_substring(b.data, state, b"Z (zombie)").is_some();
            }
        }
        if !exited {
            syscall(CLOCK_NANOSLEEP, &[0, 0, sleep_spec.0, 0]);
        }
    }
    assert!(exited);

    let tid = parent_tid.load() as usize;
    put_task_path(b.path, child, tid, b"/statm");
    assert!(read_file(b.path, b.data, CAP));
    let size = parse_statm_size(b.data);
    assert!(size.is_some());
    let thread_size = size.unwrap();
    assert!(thread_size > 0);

    put_path_one(b.path, b"/proc/", tid, b"/statm");
    assert!(read_file(b.path, b.data, CAP));
    let size = parse_statm_size(b.data);
    assert!(size.is_some());
    assert_eq!(size.unwrap(), thread_size);

    put_task_path(b.path, child, tid, b"/stat");
    assert!(read_file(b.path, b.data, CAP));
    let size = parse_stat_size(b.data);
    assert!(size.is_some());
    assert_eq!(size.unwrap(), thread_size);

    put_path_one(b.path, b"/proc/", child, b"/statm");
    assert!(read_file(b.path, b.data, CAP));
    let size = parse_statm_size(b.data);
    assert!(size.is_some());
    assert_eq!(size.unwrap(), 0);

    parent_go.store(1);
    assert!(transfer(
        release1 as usize,
        parent_go,
        1,
        true,
        parent_event
    ));
    expect_child_success(m, child);
    syscall(CLOSE, &[release1 as usize]);
    syscall(CLOSE, &[release0 as usize]);
    syscall(CLOSE, &[report1 as usize]);
    syscall(CLOSE, &[report0 as usize]);
}

/// `ProcVmSize.StatusTracksExecAndOmitsMemoryAfterExit`. The C execs its own
/// binary, which runs `ExecHelper` then; here that is a program of its own,
/// proc_vm_size_exec.rs.
fn status_tracks_exec_and_omits_memory_after_exit(m: &mut User, b: Buffers) {
    let report = m.room::<i32>(2);
    assert_eq!(syscall(PIPE2, &[report.0, 0]), 0);
    let control = m.room::<i32>(2);
    assert_eq!(syscall(PIPE2, &[control.0, 0]), 0);
    let [report_read, report_write] = [0, 1].map(|i| report.at(i).load() as usize);
    let [control_read, control_write] = [0, 1].map(|i| control.at(i).load() as usize);

    let event = m.room::<u8>(8);
    let go = m.value(1u8);
    let tid = m.room(1);
    let memory = *m;
    let child = fork_tid(tid, move || {
        let mut m = memory;
        syscall(CLOSE, &[report_read]);
        syscall(CLOSE, &[control_write]);
        let _old_mapping = Mapping::new(64 << 20);
        assert!(transfer(report_write, go, 1, true, event));
        assert!(transfer(control_read, go, 1, false, event));

        let path = m.str("/bin/proc_vm_size_exec");
        let option = m.str("--proc-vm-size-exec");
        let report_arg = m.room::<u8>(32);
        put_path_one(report_arg, b"", report_write, b"");
        let control_arg = m.room::<u8>(32);
        put_path_one(control_arg, b"", control_read, b"");
        let argv = m.value([path, option, report_arg.0, control_arg.0, 0]);
        let search = m.str("PATH=/bin:/usr/bin");
        let home = m.str("HOME=/root");
        let envp = m.value([search, home, 0]);
        let result = syscall(EXECVE, &[path, argv.0, envp.0]);
        panic!("execve: {}", -result)
    });
    assert!(child >= 0);
    let child = child as usize;

    assert!(transfer(report_read, go, 1, false, event));
    put_path_one(b.path, b"/proc/", child, b"/status");
    let status = ok(syscall(OPENAT, &[AT_FDCWD as usize, b.path.0, O_RDONLY, 0]));
    let old_snapshot = snapshot(b, child);
    assert!(old_snapshot.is_some());
    let old_snapshot = old_snapshot.unwrap();
    put_path_one(b.path, b"/proc/", child, b"/stat");
    assert!(read_file(b.path, b.data, CAP));
    let flags = parse_stat_flags(b.data);
    assert!(flags.is_some());
    assert_eq!(flags.unwrap() & (PF_FORKNOEXEC | PF_EXITING), PF_FORKNOEXEC);
    let stat_fd = syscall(OPENAT, &[AT_FDCWD as usize, b.path.0, O_RDONLY, 0]);
    put_path_one(b.path, b"/proc/", child, b"/statm");
    let statm_fd = syscall(OPENAT, &[AT_FDCWD as usize, b.path.0, O_RDONLY, 0]);
    let stat_fd = ok(stat_fd);
    let statm_fd = ok(statm_fd);
    assert!(transfer(control_write, go, 1, true, event));

    // The files that were opened before the exec show the new address space.
    let expected = m.room::<[usize; 2]>(1);
    assert!(transfer(report_read, expected.field(0), 16, false, event));
    let [expected_size, expected_peak] = expected.load();
    assert!(read_fd(status, b.data, CAP));
    let observed = parse_vm_size(b.data);
    assert!(observed.is_some());
    assert_eq!(observed.unwrap(), expected_size);
    let peak = parse_vm_field(b.data, b"VmPeak:");
    assert!(peak.is_some());
    let peak = peak.unwrap();
    assert_eq!(peak, expected_peak);
    assert!(peak >= expected_size);
    assert!(peak < old_snapshot.peak);
    assert!(read_fd(stat_fd, b.data, CAP));
    let flags = parse_stat_flags(b.data);
    assert!(flags.is_some());
    assert_eq!(flags.unwrap() & (PF_FORKNOEXEC | PF_EXITING), 0);
    let observed = parse_stat_size(b.data);
    assert!(observed.is_some());
    assert_eq!(observed.unwrap(), expected_size);
    assert!(read_fd(statm_fd, b.data, CAP));
    let observed = parse_statm_size(b.data);
    assert!(observed.is_some());
    assert_eq!(observed.unwrap(), expected_size);
    assert!(transfer(control_write, go, 1, true, event));

    // The process has exited, and nobody has waited for it: it has no memory.
    let info = m.room::<u8>(SIGINFO_SIZE);
    assert_eq!(
        syscall(WAITID, &[P_PID, child, info.0, WEXITED | WNOWAIT, 0]),
        0
    );
    assert_eq!(info.field::<i32>(SI_CODE).load(), CLD_EXITED);
    assert_eq!(info.field::<i32>(SI_STATUS).load(), 0);
    put_path_one(b.path, b"/proc/", child, b"/status");
    assert!(read_file(b.path, b.data, CAP));
    assert!(parse_vm_size(b.data).is_none());
    put_path_one(b.path, b"/proc/", child, b"/stat");
    assert!(read_file(b.path, b.data, CAP));
    let flags = parse_stat_flags(b.data);
    assert!(flags.is_some());
    assert_eq!(flags.unwrap() & (PF_FORKNOEXEC | PF_EXITING), PF_EXITING);
    let observed = parse_stat_size(b.data);
    assert!(observed.is_some());
    assert_eq!(observed.unwrap(), 0);
    put_path_one(b.path, b"/proc/", child, b"/statm");
    assert!(read_file(b.path, b.data, CAP));
    assert!(b.data.holds(b"0 0 0 0 0 0 0\n\0"));

    syscall(CLOSE, &[statm_fd]);
    syscall(CLOSE, &[stat_fd]);
    syscall(CLOSE, &[status]);
    syscall(KILL, &[child, SIGKILL]);
    while syscall(WAIT4, &[child, 0, 0, 0]) == -EINTR {}
    syscall(CLOSE, &[control_write]);
    syscall(CLOSE, &[control_read]);
    syscall(CLOSE, &[report_write]);
    syscall(CLOSE, &[report_read]);
}

pub fn main() {
    let mut m = User::new(0x10000);
    let b = Buffers {
        data: m.room::<u8>(CAP),
        text: m.room::<u8>(CAP),
        path: m.room::<u8>(PATH_CAP),
        task_path: m.room::<u8>(PATH_CAP),
    };

    matches_stat_and_statm(b);
    statm_text_counts_main_elf_code_span(b);
    untouched_mappings_splits_and_partial_unmap(b);
    fixed_replacement_and_failed_mapping_do_not_grow(b);
    raw_brk_honors_data_limit_and_tracks_growth_and_shrink(&mut m, b);
    fork_keeps_independent_accounting(&mut m, b);
    thread_shares_address_space_view(&mut m, b);
    snapshot_stays_at_eof_and_rewind_refreshes(b);
    peak_retains_growth_without_counting_splits_or_replacement(&mut m, b);
    mremap_peak_counts_committed_growth_only(&mut m, b);
    fork_peak_starts_at_copied_mappings_excluding_dontfork(&mut m, b);
    stat_and_statm_snapshots_refresh_after_rewind(b);
    live_thread_statm_survives_leader_exit(&mut m, b);
    status_tracks_exec_and_omits_memory_after_exit(&mut m, b);
    exit_group(0)
}
