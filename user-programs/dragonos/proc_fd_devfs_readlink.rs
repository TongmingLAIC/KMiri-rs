//! DragonOS, `proc_fd_devfs_readlink.cc`: what `/proc/self/fd/<n>` says about
//! a descriptor of one of the builtin character devices of `/dev`, and the
//! identity of the entries of `/proc/self/fd` and `/proc/self/fdinfo`.
//! `/dev/null`, `/dev/zero`, `/dev/full`, `/dev/random` and `/dev/urandom`
//! resolve, through `/proc/self/fd/<n>`, to the path they were opened with,
//! and are character devices 1:3, 1:5, 1:7, 1:8 and 1:9; `/dev/full` reads
//! zeros and fails a write with `ENOSPC`. The inode that a descriptor has in
//! `/proc/self/fd` and in `/proc/self/fdinfo` stays the same over repeated
//! enumerations of both directories; the entry goes away when the descriptor
//! is closed, and is there again, for the file that a `dup2` puts in the slot,
//! not necessarily with the same inode; a name with a leading zero or a plus
//! is not an entry of either directory.
//! From `proc_fd_devfs_readlink.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const LSEEK: usize = 8;
const DUP2: usize = 33;
const FCNTL: usize = 72;
const READLINK: usize = 89;
const GETDENTS64: usize = 217;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;
const READLINKAT: usize = 267;

// Errors.
const ENOENT: isize = 2;
const EINVAL: isize = 22;
const ENOSPC: isize = 28;

// The flags of the calls (`fcntl.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_NONBLOCK: usize = 0x800;
const O_DIRECTORY: usize = 0x1_0000;
const O_NOFOLLOW: usize = 0x2_0000;
const O_CLOEXEC: usize = 0x8_0000;
const O_PATH: usize = 0x20_0000;
const F_DUPFD_CLOEXEC: usize = 1030;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;
const SEEK_SET: usize = 0;

// What `S_ISCHR` looks at, and what it wants.
const S_IFMT: u32 = 0o170_000;
const S_IFCHR: u32 = 0o020_000;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_dev` at 0, `st_ino`
/// at 8, `st_mode` at 24 and `st_rdev` at 40.
const STAT_SIZE: usize = 144;
const ST_DEV: usize = 0;
const ST_INO: usize = 8;
const ST_MODE: usize = 24;
const ST_RDEV: usize = 40;

/// The buffer that `opendir` reads a directory with, and the one that
/// `ReadCurrentFdInfo` reads `fdinfo` with.
const DIRENT_BUFFER: usize = 32768;
const FDINFO_BUFFER: usize = 512;

/// A name of a directory entry: `.`, `..`, or the number of a descriptor.
const NAME_MAX: usize = 16;
/// `/proc/self/fd` has `.` and `..` and a name per descriptor; 32 is more
/// than any run of the test has.
const ENTRIES_MAX: usize = 32;

/// `/proc/self/fd/` and the number of a descriptor.
const PROC_PATH_MAX: usize = 32;

/// `major` and `minor` of `sys/sysmacros.h`.
fn major(dev: u64) -> u64 {
    ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfffu64)
}

fn minor(dev: u64) -> u64 {
    (dev & 0xff) | ((dev >> 12) & !0xffu64)
}

/// `ProcCacheFd`: a descriptor that its scope closes.
struct ProcCacheFd {
    fd: isize,
}

impl ProcCacheFd {
    fn new(fd: isize) -> Self {
        ProcCacheFd { fd }
    }

    /// `get`.
    fn get(&self) -> isize {
        self.fd
    }

    /// `Close`: the descriptor is closed and forgotten.
    fn close(&mut self) -> isize {
        let fd = self.fd;
        self.fd = -1;
        syscall(CLOSE, &[fd as usize])
    }
}

impl Drop for ProcCacheFd {
    fn drop(&mut self) {
        if self.fd >= 0 {
            syscall(CLOSE, &[self.fd as usize]);
        }
    }
}

/// `std::map<std::string, ino_t>`: the inode of each name of a directory.
struct Entries {
    names: [[u8; NAME_MAX]; ENTRIES_MAX],
    lens: [usize; ENTRIES_MAX],
    inodes: [u64; ENTRIES_MAX],
    len: usize,
}

impl Entries {
    fn new() -> Self {
        Entries {
            names: [[0; NAME_MAX]; ENTRIES_MAX],
            lens: [0; ENTRIES_MAX],
            inodes: [0; ENTRIES_MAX],
            len: 0,
        }
    }

    /// `entries->clear()`.
    fn clear(&mut self) {
        self.len = 0;
    }

    /// Where `name` is, if it is there.
    fn position(&self, name: &[u8]) -> Option<usize> {
        for i in 0..self.len {
            if self.lens[i] == name.len() && &self.names[i][..name.len()] == name {
                return Some(i);
            }
        }
        None
    }

    /// `(*entries)[name] = ino`: a name that is there again is overwritten.
    fn set(&mut self, name: &[u8], ino: u64) {
        assert!(name.len() <= NAME_MAX, "a name longer than NAME_MAX");
        if let Some(i) = self.position(name) {
            self.inodes[i] = ino;
            return;
        }
        assert!(self.len < ENTRIES_MAX, "more entries than ENTRIES_MAX");
        self.names[self.len][..name.len()].copy_from_slice(name);
        self.lens[self.len] = name.len();
        self.inodes[self.len] = ino;
        self.len += 1;
    }

    /// `entries->count(name)`.
    fn count(&self, name: &[u8]) -> usize {
        if self.position(name).is_some() {
            1
        } else {
            0
        }
    }

    /// `entries->at(name)`.
    #[track_caller]
    fn at(&self, name: &[u8]) -> u64 {
        match self.position(name) {
            Some(i) => self.inodes[i],
            None => panic!("no entry for {:?}", name),
        }
    }
}

/// `std::to_string(n)`: `n` in decimal, at the start of `out`; returns how
/// many digits it wrote.
fn put_decimal(out: &mut [u8], n: usize) -> usize {
    let mut digits = [0u8; 20];
    let mut len = 0;
    let mut value = n;
    loop {
        digits[len] = b'0' + (value % 10) as u8;
        value /= 10;
        len += 1;
        if value == 0 {
            break;
        }
    }
    digits[..len].reverse();
    out[..len].copy_from_slice(&digits[..len]);
    len
}

/// `directory + "/" + name`, as a C string in user memory.
fn join(m: &mut User, directory: &str, name: &[u8]) -> usize {
    let path = m.room::<u8>(directory.len() + name.len() + 2);
    path.put(directory.as_bytes());
    path.at(directory.len()).store(b'/');
    path.at(directory.len() + 1).put(name);
    path.at(directory.len() + 1 + name.len()).store(0);
    path.0
}

/// `/proc/self/fd/<fd>`, as a C string in user memory.
fn proc_fd_path(m: &mut User, fd: usize) -> usize {
    let path = m.room::<u8>(PROC_PATH_MAX);
    let len = put_text(path, format_args!("/proc/self/fd/{fd}"));
    path.at(len).store(0);
    path.0
}

/// `ReadFdLink`: `/proc/self/fd/<fd>` read into `target`, which has `size`
/// bytes; returns what `readlink` returned.
fn read_fd_link(m: &mut User, fd: usize, target: UPtr<u8>, size: usize) -> isize {
    let path = proc_fd_path(m, fd);
    syscall(READLINK, &[path, target.0, size])
}

/// `ReadCurrentFdInfo`: `lseek` to the start, then `read` until it returns
/// nothing. `Err` is what the call that failed returned, which is `-errno`.
fn read_current_fd_info(fd: usize, buffer: UPtr<u8>) -> Result<(), isize> {
    let seeked = syscall(LSEEK, &[fd, 0, SEEK_SET]);
    if seeked != 0 {
        return Err(seeked);
    }
    loop {
        let n = syscall(READ, &[fd, buffer.0, FDINFO_BUFFER]);
        if n <= 0 {
            return if n == 0 { Ok(()) } else { Err(n) };
        }
    }
}

/// `readdir` over one batch of `getdents64`: the name and the inode of every
/// record.
fn read_records(buffer: UPtr<u8>, count: usize, entries: &mut Entries) {
    let mut offset = 0;
    while offset + 20 <= count {
        let reclen = buffer.field::<u16>(offset + 16).load() as usize;
        assert!(
            reclen >= 20 && reclen <= count - offset,
            "malformed directory record"
        );
        let name = buffer.at(offset + 19);
        let room = reclen - 19;
        let mut len = 0;
        while len < room && name.at(len).load() != 0 {
            len += 1;
        }
        assert!(len < room, "malformed directory record");
        assert!(len <= NAME_MAX, "a name longer than NAME_MAX");
        let mut key = [0u8; NAME_MAX];
        for i in 0..len {
            key[i] = name.at(i).load();
        }
        entries.set(&key[..len], buffer.field::<u64>(offset).load());
        offset += reclen;
    }
}

/// `ScanProcDirectory`: `opendir`, `readdir` to the end of the directory and
/// `closedir`, with the names and the inodes that it read in `entries`. `Err`
/// is what the call that failed returned, which is `-errno`.
fn scan_proc_directory(
    m: &mut User,
    directory: &str,
    entries: &mut Entries,
    buffer: UPtr<u8>,
) -> Result<(), isize> {
    let dir = syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str(directory),
            O_RDONLY | O_NONBLOCK | O_CLOEXEC | O_DIRECTORY,
            0,
        ],
    );
    if dir < 0 {
        return Err(dir);
    }
    let dir = dir as usize;
    let st = m.room::<u8>(STAT_SIZE);
    let stated = syscall(FSTAT, &[dir, st.0]);
    if stated < 0 {
        syscall(CLOSE, &[dir]);
        return Err(stated);
    }
    entries.clear();
    loop {
        let n = syscall(GETDENTS64, &[dir, buffer.0, DIRENT_BUFFER]);
        if n < 0 {
            let error = n;
            syscall(CLOSE, &[dir]);
            return Err(error);
        }
        if n == 0 {
            break;
        }
        read_records(buffer, n as usize, entries);
    }
    let closed = syscall(CLOSE, &[dir]);
    if closed < 0 {
        return Err(closed);
    }
    Ok(())
}

/// `ExpectProcFdTarget`: the symlink of the descriptor names the path that it
/// was opened with, down to its first byte, and a zero-sized `readlink` of it
/// is `EINVAL`.
fn expect_proc_fd_target(m: &mut User, path: &str) {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, m.str(path), O_RDONLY, 0]);
    assert!(fd >= 0, "open({path}) failed: errno={}", -fd);
    let fd = fd as usize;

    let target = m.room::<u8>(128);
    let len = read_fd_link(m, fd, target, 128);
    assert_eq!(
        len as usize,
        path.len(),
        "readlink of fd {fd} failed: {}",
        -len
    );
    assert!(target.holds(path.as_bytes()));

    let first = m.room::<u8>(1);
    let len = read_fd_link(m, fd, first, 1);
    assert_eq!(len, 1, "readlink of fd {fd} failed: {}", -len);
    assert_eq!(first.load(), path.as_bytes()[0]);

    let proc_path = proc_fd_path(m, fd);
    let dummy = m.room::<u8>(1);
    assert_eq!(syscall(READLINK, &[proc_path, dummy.0, 0]), -EINVAL);

    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `ExpectCharDeviceNumber`: the node is a character device with the major and
/// the minor number that Linux gives it.
fn expect_char_device_number(m: &mut User, path: &str, major_num: u64, minor_num: u64) {
    let st = m.room::<u8>(STAT_SIZE);
    let result = syscall(NEWFSTATAT, &[AT_FDCWD as usize, m.str(path), st.0, 0]);
    assert_eq!(result, 0, "stat({path}) failed: errno={}", -result);
    assert_eq!(
        st.field::<u32>(ST_MODE).load() & S_IFMT,
        S_IFCHR,
        "{path} is not a character device"
    );
    let rdev = st.field::<u64>(ST_RDEV).load();
    assert_eq!(major(rdev), major_num, "{path} major mismatch");
    assert_eq!(minor(rdev), minor_num, "{path} minor mismatch");
}

/// `ExpectReadZeros`: the node gives zeros, and all of them.
fn expect_read_zeros(m: &mut User, path: &str) {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, m.str(path), O_RDONLY, 0]);
    assert!(fd >= 0, "open({path}) failed: errno={}", -fd);
    let fd = fd as usize;

    let buffer = m.room::<[u8; 16]>(1);
    buffer.store([0xff; 16]);
    let n = syscall(READ, &[fd, buffer.0, 16]);
    assert_eq!(n, 16, "read({path}) failed: errno={}", -n);
    for byte in buffer.load() {
        assert_eq!(byte, 0);
    }

    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `ProcFdDevfsReadlink.BuiltinCharacterDevicesResolveToDevPaths`.
fn builtin_character_devices_resolve_to_dev_paths(m: &mut User) {
    expect_proc_fd_target(m, "/dev/null");
    expect_proc_fd_target(m, "/dev/zero");
    expect_proc_fd_target(m, "/dev/full");
    expect_proc_fd_target(m, "/dev/random");
    expect_proc_fd_target(m, "/dev/urandom");
}

/// `ProcFdDevfsReadlink.BuiltinCharacterDevicesExposeLinuxDeviceNumbers`.
fn builtin_character_devices_expose_linux_device_numbers(m: &mut User) {
    expect_char_device_number(m, "/dev/null", 1, 3);
    expect_char_device_number(m, "/dev/zero", 1, 5);
    expect_char_device_number(m, "/dev/full", 1, 7);
    expect_char_device_number(m, "/dev/random", 1, 8);
    expect_char_device_number(m, "/dev/urandom", 1, 9);
}

/// `ProcFdDevfsReadlink.FullDeviceMatchesLinuxReadWriteSemantics`.
fn full_device_matches_linux_read_write_semantics(m: &mut User) {
    expect_read_zeros(m, "/dev/full");

    let fd = syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/dev/full"), O_WRONLY, 0],
    );
    assert!(fd >= 0, "open(/dev/full) failed: errno={}", -fd);
    let fd = fd as usize;

    let data = m.bytes(b"x\0");
    let written = syscall(WRITE, &[fd, data.0, 2]);
    assert_eq!(
        written, -ENOSPC,
        "write(/dev/full) failed with errno={}",
        -written
    );

    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `ProcFdCache.LiveSlotIdentitySurvivesRepeatedEnumeration`.
fn live_slot_identity_survives_repeated_enumeration(m: &mut User, dirent: UPtr<u8>) {
    let original = ProcCacheFd::new(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/dev/null"),
            O_RDONLY | O_CLOEXEC,
            0,
        ],
    ));
    assert!(original.get() >= 0);
    let watched = ProcCacheFd::new(syscall(
        FCNTL,
        &[original.get() as usize, F_DUPFD_CLOEXEC, 32],
    ));
    assert!(watched.get() >= 32, "fcntl failed: {}", -watched.get());
    let mut digits = [0u8; NAME_MAX];
    let name_len = put_decimal(&mut digits, watched.get() as usize);
    let name = &digits[..name_len];

    for directory in ["/proc/self/fd", "/proc/self/fdinfo"] {
        let path = join(m, directory, name);
        // Pin the observed inode: identity comparisons must not depend on
        // whether the kernel reclaims an otherwise unreferenced proc inode.
        let pin = ProcCacheFd::new(syscall(
            OPENAT,
            &[AT_FDCWD as usize, path, O_PATH | O_NOFOLLOW | O_CLOEXEC, 0],
        ));
        assert!(pin.get() >= 0, "open({directory}) failed: {}", -pin.get());
        let before = m.room::<u8>(STAT_SIZE);
        assert_eq!(syscall(FSTAT, &[pin.get() as usize, before.0]), 0);
        for _ in 0..4 {
            let mut entries = Entries::new();
            let scanned = scan_proc_directory(m, directory, &mut entries, dirent);
            assert!(
                scanned.is_ok(),
                "ScanProcDirectory({directory}) failed: errno={}",
                -scanned.unwrap_err()
            );
            assert_eq!(entries.count(name), 1);
            assert_eq!(before.field::<u64>(ST_INO).load(), entries.at(name));
            let after = m.room::<u8>(STAT_SIZE);
            assert_eq!(
                syscall(
                    NEWFSTATAT,
                    &[AT_FDCWD as usize, path, after.0, AT_SYMLINK_NOFOLLOW]
                ),
                0
            );
            assert_eq!(
                before.field::<u64>(ST_DEV).load(),
                after.field::<u64>(ST_DEV).load()
            );
            assert_eq!(
                before.field::<u64>(ST_INO).load(),
                after.field::<u64>(ST_INO).load()
            );
        }
    }
}

/// `ProcFdCache.ClosedSlotDisappearsAndReusedSlotResolvesCurrentFile`.
fn closed_slot_disappears_and_reused_slot_resolves_current_file(m: &mut User, dirent: UPtr<u8>) {
    let mut original = ProcCacheFd::new(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/dev/null"),
            O_RDONLY | O_CLOEXEC,
            0,
        ],
    ));
    let replacement = ProcCacheFd::new(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/dev/zero"),
            O_RDONLY | O_CLOEXEC,
            0,
        ],
    ));
    assert!(original.get() >= 0);
    assert!(replacement.get() >= 0);
    let mut watched = ProcCacheFd::new(syscall(
        FCNTL,
        &[original.get() as usize, F_DUPFD_CLOEXEC, 32],
    ));
    assert!(watched.get() >= 32, "fcntl failed: {}", -watched.get());
    let slot = watched.get();
    let mut digits = [0u8; NAME_MAX];
    let name_len = put_decimal(&mut digits, slot as usize);
    let name = &digits[..name_len];
    let link = join(m, "/proc/self/fd", name);
    let info = join(m, "/proc/self/fdinfo", name);
    let link_pin = ProcCacheFd::new(syscall(
        OPENAT,
        &[AT_FDCWD as usize, link, O_PATH | O_NOFOLLOW | O_CLOEXEC, 0],
    ));
    let info_pin = ProcCacheFd::new(syscall(
        OPENAT,
        &[AT_FDCWD as usize, info, O_RDONLY | O_CLOEXEC, 0],
    ));
    assert!(link_pin.get() >= 0);
    assert!(info_pin.get() >= 0);
    let fdinfo = m.room::<u8>(FDINFO_BUFFER);
    let read = read_current_fd_info(info_pin.get() as usize, fdinfo);
    assert!(
        read.is_ok(),
        "ReadCurrentFdInfo failed: errno={}",
        -read.unwrap_err()
    );

    let target = m.room::<u8>(128);
    let len = read_fd_link(m, slot as usize, target, 128);
    assert_eq!(
        len as usize,
        b"/dev/null".len(),
        "readlink failed: {}",
        -len
    );
    assert!(target.holds(b"/dev/null"));
    for directory in ["/proc/self/fd", "/proc/self/fdinfo"] {
        let mut entries = Entries::new();
        let scanned = scan_proc_directory(m, directory, &mut entries, dirent);
        assert!(
            scanned.is_ok(),
            "ScanProcDirectory({directory}) failed: errno={}",
            -scanned.unwrap_err()
        );
        assert_eq!(entries.count(name), 1);
    }
    // Leave a lower descriptor free for every temporary directory stream.
    assert!(original.get() < slot);
    assert_eq!(original.close(), 0);
    assert_eq!(watched.close(), 0);
    for directory in ["/proc/self/fd", "/proc/self/fdinfo"] {
        let mut entries = Entries::new();
        let scanned = scan_proc_directory(m, directory, &mut entries, dirent);
        assert!(
            scanned.is_ok(),
            "ScanProcDirectory({directory}) failed: errno={}",
            -scanned.unwrap_err()
        );
        assert_eq!(entries.count(name), 0);
    }

    let buffer = m.room::<u8>(128);
    let empty = m.str("");
    assert_eq!(
        syscall(READLINKAT, &[link_pin.get() as usize, empty, buffer.0, 128]),
        -ENOENT
    );
    let read = read_current_fd_info(info_pin.get() as usize, fdinfo);
    assert!(
        read.is_err(),
        "ReadCurrentFdInfo succeeded after the descriptor was closed"
    );
    assert_eq!(read, Err(-ENOENT));

    let reused_fd = syscall(DUP2, &[replacement.get() as usize, slot as usize]);
    // `ProcCacheFd reused(reused_fd)`: its scope is what closes it.
    let _reused = ProcCacheFd::new(reused_fd);
    assert_eq!(slot, reused_fd);
    let len = read_fd_link(m, slot as usize, target, 128);
    assert_eq!(
        len as usize,
        b"/dev/zero".len(),
        "readlink failed: {}",
        -len
    );
    assert!(target.holds(b"/dev/zero"));
    let len = syscall(READLINKAT, &[link_pin.get() as usize, empty, buffer.0, 128]);
    assert!(len >= 0, "readlinkat failed: errno={}", -len);
    assert_eq!(len as usize, b"/dev/zero".len());
    assert!(buffer.holds(b"/dev/zero"));
    let read = read_current_fd_info(info_pin.get() as usize, fdinfo);
    assert!(
        read.is_ok(),
        "ReadCurrentFdInfo failed: errno={}",
        -read.unwrap_err()
    );
    let new_info = ProcCacheFd::new(syscall(
        OPENAT,
        &[AT_FDCWD as usize, info, O_RDONLY | O_CLOEXEC, 0],
    ));
    assert!(new_info.get() >= 0);
    let read = read_current_fd_info(new_info.get() as usize, fdinfo);
    assert!(
        read.is_ok(),
        "ReadCurrentFdInfo failed: errno={}",
        -read.unwrap_err()
    );
    for directory in ["/proc/self/fd", "/proc/self/fdinfo"] {
        let mut entries = Entries::new();
        let scanned = scan_proc_directory(m, directory, &mut entries, dirent);
        assert!(
            scanned.is_ok(),
            "ScanProcDirectory({directory}) failed: errno={}",
            -scanned.unwrap_err()
        );
        assert_eq!(entries.count(name), 1);
    }
    // `~ProcCacheFd`, in reverse order: `new_info`, `reused`, `info_pin`,
    // `link_pin` and `replacement`; `watched` and `original` are closed.
}

/// `ProcFdCache.EnumerationDoesNotExposeNoncanonicalLookupNames`.
fn enumeration_does_not_expose_noncanonical_lookup_names(m: &mut User, dirent: UPtr<u8>) {
    let watched = ProcCacheFd::new(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/dev/null"),
            O_RDONLY | O_CLOEXEC,
            0,
        ],
    ));
    assert!(watched.get() >= 0);
    let mut digits = [0u8; NAME_MAX];
    let name_len = put_decimal(&mut digits, watched.get() as usize);
    let name = &digits[..name_len];

    for directory in ["/proc/self/fd", "/proc/self/fdinfo"] {
        for prefix in [b'0', b'+'] {
            let mut alias = [0u8; NAME_MAX + 1];
            alias[0] = prefix;
            alias[1..1 + name_len].copy_from_slice(name);
            let alias = &alias[..1 + name_len];
            // Linux rejects these lookups. Even a filesystem accepting one
            // must not expose cached lookup aliases as extra directory entries.
            let path = join(m, directory, alias);
            let lookup = ProcCacheFd::new(syscall(
                OPENAT,
                &[AT_FDCWD as usize, path, O_PATH | O_NOFOLLOW | O_CLOEXEC, 0],
            ));
            if lookup.get() < 0 {
                assert_eq!(lookup.get(), -ENOENT);
            }
            let mut entries = Entries::new();
            let scanned = scan_proc_directory(m, directory, &mut entries, dirent);
            assert!(
                scanned.is_ok(),
                "ScanProcDirectory({directory}) failed: errno={}",
                -scanned.unwrap_err()
            );
            assert_eq!(entries.count(name), 1);
            assert_eq!(entries.count(alias), 0);
        }
    }
}

pub fn main() {
    let mut m = User::new(0x2_0000);
    let dirent = m.room::<u8>(DIRENT_BUFFER);
    builtin_character_devices_resolve_to_dev_paths(&mut m);
    builtin_character_devices_expose_linux_device_numbers(&mut m);
    full_device_matches_linux_read_write_semantics(&mut m);
    live_slot_identity_survives_repeated_enumeration(&mut m, dirent);
    closed_slot_disappears_and_reused_slot_resolves_current_file(&mut m, dirent);
    enumeration_does_not_expose_noncanonical_lookup_names(&mut m, dirent);
    exit_group(0)
}
