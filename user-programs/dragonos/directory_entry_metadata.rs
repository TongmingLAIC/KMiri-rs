//! DragonOS, `directory_entry_metadata.cc`: the metadata that `getdents64`
//! reports for a directory whose child is overmounted, and how the small
//! batches of `/proc/self/fd` treat a descriptor that is closed and one that
//! is used again. The entry of a child that a `ramfs` is mounted on keeps the
//! inode and the type of the child, not of the root of the mount; a descriptor
//! that was opened before the overmount keeps reading the children that were
//! there, with the types they had; and a slot of `/proc/self/fd` that has no
//! descriptor when the batch reaches it is not reported, while a slot that got
//! a new descriptor is, with the inode of its symlink.
//! From `directory_entry_metadata.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const DUP2: usize = 33;
const FCNTL: usize = 72;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const SYMLINK: usize = 88;
const READLINK: usize = 89;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const GETDENTS64: usize = 217;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;
const UNSHARE: usize = 272;

// The flags of the calls (`fcntl.h`, `sched.h`, `sys/mount.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_DIRECTORY: usize = 0x10000;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;
const F_DUPFD_CLOEXEC: usize = 1030;
const SEEK_SET: usize = 0;
const CLONE_NEWNS: usize = 0x2_0000;
const MS_PRIVATE: usize = 1 << 18;
const MS_REC: usize = 1 << 14;
const MNT_DETACH: usize = 2;

// Errors.
const EPERM: isize = 1;

// What `d_type` is (`dirent.h`).
const DT_DIR: u8 = 4;
const DT_LNK: u8 = 10;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_ino` at offset 8.
const STAT_SIZE: usize = 144;
const ST_INO: usize = 8;

/// `ReadBatch`'s `char buffer[256]`.
const DIRENT_BUFFER: usize = 256;

/// A name of a directory entry, and the entries that a `ReadRest` gathers:
/// `.` and `..`, the names of the fixture, and the numbers of `/proc/self/fd`,
/// all shorter than this.
const NAME_MAX: usize = 16;
const ENTRIES_MAX: usize = 32;

/// One entry of a directory, as `getdents64` reports it.
#[derive(Clone, Copy)]
struct Entry {
    ino: u64,
    d_type: u8,
}

/// `std::map<std::string, Entry>`: one entry per name.
struct Entries {
    names: [[u8; NAME_MAX]; ENTRIES_MAX],
    lens: [usize; ENTRIES_MAX],
    entries: [Entry; ENTRIES_MAX],
    len: usize,
}

impl Entries {
    fn new() -> Self {
        Entries {
            names: [[0; NAME_MAX]; ENTRIES_MAX],
            lens: [0; ENTRIES_MAX],
            entries: [Entry { ino: 0, d_type: 0 }; ENTRIES_MAX],
            len: 0,
        }
    }

    /// `entries->emplace(name, entry).second`: false if `name` is there.
    fn insert(&mut self, name: &[u8], entry: Entry) -> bool {
        if self.find(name).is_some() {
            return false;
        }
        if self.len == ENTRIES_MAX || name.len() > NAME_MAX {
            return false;
        }
        self.names[self.len][..name.len()].copy_from_slice(name);
        self.lens[self.len] = name.len();
        self.entries[self.len] = entry;
        self.len += 1;
        true
    }

    fn find(&self, name: &[u8]) -> Option<Entry> {
        for i in 0..self.len {
            if self.lens[i] == name.len() && &self.names[i][..name.len()] == name {
                return Some(self.entries[i]);
            }
        }
        None
    }

    /// `map::at`.
    #[track_caller]
    fn at(&self, name: &[u8]) -> Entry {
        match self.find(name) {
            Some(entry) => entry,
            None => panic!("no entry for {:?}", name),
        }
    }

    /// `map::count`.
    fn count(&self, name: &[u8]) -> usize {
        if self.find(name).is_some() {
            1
        } else {
            0
        }
    }

    /// `map::empty`.
    fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// `ReadBatch`: one `getdents64` of at most `size` bytes, whose records go
/// into `entries`; `eof` says whether it read nothing. A record that does not
/// parse, or a name that is already there, makes it fail.
fn read_batch(
    fd: usize,
    buffer: UPtr<u8>,
    entries: &mut Entries,
    eof: &mut bool,
    size: usize,
) -> bool {
    let count = syscall(GETDENTS64, &[fd, buffer.0, size]);
    if count < 0 {
        return false;
    }
    let count = count as usize;
    *eof = count == 0;
    let mut offset = 0;
    while offset < count {
        if count - offset < 20 {
            return false;
        }
        let ino = buffer.field::<u64>(offset).load();
        let reclen = buffer.field::<u16>(offset + 16).load() as usize;
        if reclen < 20 || reclen > count - offset {
            return false;
        }
        let name = buffer.at(offset + 19);
        let room = reclen - 19;
        let mut len = 0;
        while len < room && name.at(len).load() != 0 {
            len += 1;
        }
        if len == room || len > NAME_MAX {
            return false;
        }
        let mut key = [0u8; NAME_MAX];
        for i in 0..len {
            key[i] = name.at(i).load();
        }
        let entry = Entry {
            ino,
            d_type: buffer.at(offset + 18).load(),
        };
        if !entries.insert(&key[..len], entry) {
            return false;
        }
        offset += reclen;
    }
    true
}

/// `ReadRest`: `ReadBatch` until one reads nothing, as `readdir` does.
fn read_rest(fd: usize, buffer: UPtr<u8>, entries: &mut Entries, size: usize) -> bool {
    for _ in 0..4096 {
        let mut eof = false;
        if !read_batch(fd, buffer, entries, &mut eof, size) {
            return false;
        }
        if eof {
            return true;
        }
    }
    false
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
    for i in 0..len {
        out[i] = digits[len - 1 - i];
    }
    len
}

/// The fixture of `DirectoryEntryMetadata`: a private mount namespace, in
/// which a `ramfs` stands on a directory of `/tmp`; `TearDown` takes it down.
struct Fixture {
    base: UPtr<u8>,
    mounted: bool,
}

impl Fixture {
    /// `SetUp`.
    /// `None` where the C test skips: without `CAP_SYS_ADMIN`.
    fn new(m: &mut User, path: &str) -> Option<Self> {
        let result = syscall(UNSHARE, &[CLONE_NEWNS]);
        if result == -EPERM {
            skip("there is no CAP_SYS_ADMIN for a mount namespace");
            return None;
        }
        assert_eq!(result, 0, "unshare failed: errno={}", -result);
        let slash = m.str("/");
        let result = syscall(MOUNT, &[0, slash, 0, MS_PRIVATE | MS_REC, 0]);
        assert_eq!(result, 0, "mount(/, private) failed: errno={}", -result);
        // `mkdtemp`: one `mkdir` of the fixed name `AAAAAA`.
        let base = m.str(path);
        let result = syscall(MKDIR, &[base, 0o700]);
        assert_eq!(result, 0, "mkdtemp failed: errno={}", -result);
        let base = UPtr::<u8>::new(base);
        let none = m.str("none");
        let ramfs = m.str("ramfs");
        let result = syscall(MOUNT, &[none, base.0, ramfs, 0, 0]);
        assert_eq!(result, 0, "mount(base, ramfs) failed: errno={}", -result);
        Some(Fixture {
            base,
            mounted: true,
        })
    }
}

impl Drop for Fixture {
    /// `TearDown`.
    fn drop(&mut self) {
        if self.mounted {
            while syscall(UMOUNT2, &[self.base.0, MNT_DETACH]) == 0 {}
        }
        syscall(RMDIR, &[self.base.0]);
    }
}

/// `DirectoryEntryMetadata.MountedChildReportsUnderlyingInode`.
fn mounted_child_reports_underlying_inode(m: &mut User) {
    let Some(fixture) = Fixture::new(m, "/tmp/dirent-metadata-AAAAAA") else {
        return;
    };
    let child = m.str("/tmp/dirent-metadata-AAAAAA/child");
    assert_eq!(syscall(MKDIR, &[child, 0o700]), 0);
    let lower = m.room::<u8>(STAT_SIZE);
    assert_eq!(
        syscall(NEWFSTATAT, &[AT_FDCWD as usize, child, lower.0, 0]),
        0
    );
    let none = m.str("none");
    let ramfs = m.str("ramfs");
    assert_eq!(syscall(MOUNT, &[none, child, ramfs, 0, 0]), 0);
    let upper = m.room::<u8>(STAT_SIZE);
    assert_eq!(
        syscall(NEWFSTATAT, &[AT_FDCWD as usize, child, upper.0, 0]),
        0
    );
    let lower_ino = lower.field::<u64>(ST_INO).load();
    let upper_ino = upper.field::<u64>(ST_INO).load();
    assert_ne!(lower_ino, upper_ino, "fixture needs distinct inode numbers");
    let dir = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, fixture.base.0, O_RDONLY | O_DIRECTORY, 0],
    ));
    let mut entries = Entries::new();
    let buffer = m.room::<u8>(DIRENT_BUFFER);
    assert!(read_rest(dir, buffer, &mut entries, 256));
    assert_eq!(entries.count(b"child"), 1);
    let entry = entries.at(b"child");
    assert_eq!(lower_ino, entry.ino);
    assert_ne!(upper_ino, entry.ino);
    assert_eq!(entry.d_type, DT_DIR);
    // `~Fd`, then `~DirectoryEntryMetadata`.
    syscall(CLOSE, &[dir]);
}

/// `DirectoryEntryMetadata.RetainedDirectoryUsesItsOriginalChildrenAfterOvermount`.
fn retained_directory_uses_its_original_children_after_overmount(m: &mut User) {
    let Some(fixture) = Fixture::new(m, "/tmp/dirent-metadata-BBBBBB") else {
        return;
    };
    let item = m.str("/tmp/dirent-metadata-BBBBBB/item");
    let target = m.str("target");
    assert_eq!(syscall(SYMLINK, &[target, item]), 0);
    let lower = m.room::<u8>(STAT_SIZE);
    assert_eq!(
        syscall(
            NEWFSTATAT,
            &[AT_FDCWD as usize, item, lower.0, AT_SYMLINK_NOFOLLOW]
        ),
        0
    );
    let lower_ino = lower.field::<u64>(ST_INO).load();
    let retained = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, fixture.base.0, O_RDONLY | O_DIRECTORY, 0],
    ));
    let none = m.str("none");
    let ramfs = m.str("ramfs");
    assert_eq!(syscall(MOUNT, &[none, fixture.base.0, ramfs, 0, 0]), 0);
    assert_eq!(syscall(MKDIR, &[item, 0o700]), 0);
    let mut entries = Entries::new();
    let buffer = m.room::<u8>(DIRENT_BUFFER);
    assert!(read_rest(retained, buffer, &mut entries, 256));
    assert_eq!(entries.count(b"item"), 1);
    let entry = entries.at(b"item");
    assert_eq!(lower_ino, entry.ino);
    assert_eq!(entry.d_type, DT_LNK);
    // Remove the top mount; `TearDown` retires the original ramfs.
    assert_eq!(syscall(UMOUNT2, &[fixture.base.0, MNT_DETACH]), 0);
    // `~Fd`, then `~DirectoryEntryMetadata`.
    syscall(CLOSE, &[retained]);
}

/// `DirectoryEntryMetadataProc.SmallBatchesValidateClosedAndReusedSlots`.
fn small_batches_validate_closed_and_reused_slots(m: &mut User) {
    let buffer = m.room::<u8>(DIRENT_BUFFER);
    let source = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/dev/null"), O_RDONLY, 0],
    ));
    let dir = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/proc/self/fd"),
            O_RDONLY | O_DIRECTORY,
            0,
        ],
    ));
    let watched = syscall(FCNTL, &[source, F_DUPFD_CLOEXEC, 200]);
    assert!(watched >= 200, "fcntl failed: {}", -watched);
    let watched = watched as usize;
    let mut digits = [0u8; NAME_MAX];
    let name_len = put_decimal(&mut digits, watched);
    let name = &digits[..name_len];

    let mut first = Entries::new();
    let mut eof = false;
    assert!(read_batch(dir, buffer, &mut first, &mut eof, 24));
    assert!(!eof);
    // The mutation must precede this slot's emission.
    assert_eq!(first.count(name), 0);
    assert_eq!(syscall(CLOSE, &[watched]), 0);
    assert!(read_rest(dir, buffer, &mut first, 24));
    assert_eq!(first.count(name), 0);

    let mut at_eof = Entries::new();
    assert!(read_batch(dir, buffer, &mut at_eof, &mut eof, 24));
    assert!(eof);
    assert!(at_eof.is_empty());

    assert_eq!(syscall(DUP2, &[source, watched]), watched as isize);
    assert_eq!(syscall(LSEEK, &[dir, 0, SEEK_SET]), 0);
    let mut second = Entries::new();
    assert!(read_batch(dir, buffer, &mut second, &mut eof, 24));
    assert!(!eof);
    assert_eq!(second.count(name), 0);
    let replacement = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/dev/zero"), O_RDONLY, 0],
    ));
    assert_eq!(syscall(DUP2, &[replacement, watched]), watched as isize);
    let link = m.room::<u8>(32);
    let link_len = put_text(link, format_args!("/proc/self/fd/{watched}"));
    link.at(link_len).store(0);
    let link_stat = m.room::<u8>(STAT_SIZE);
    assert_eq!(
        syscall(
            NEWFSTATAT,
            &[AT_FDCWD as usize, link.0, link_stat.0, AT_SYMLINK_NOFOLLOW]
        ),
        0
    );
    assert!(read_rest(dir, buffer, &mut second, 24));
    assert_eq!(second.count(name), 1);
    let entry = second.at(name);
    assert_eq!(link_stat.field::<u64>(ST_INO).load(), entry.ino);
    assert_eq!(entry.d_type, DT_LNK);
    let target = m.room::<u8>(128);
    let n = syscall(READLINK, &[link.0, target.0, 128]);
    assert!(n >= 0, "readlink failed: {}", -n);
    assert_eq!(n as usize, b"/dev/zero".len());
    assert!(target.holds(b"/dev/zero"));
    assert_eq!(syscall(LSEEK, &[dir, 0, SEEK_SET]), 0);
    let mut third = Entries::new();
    assert!(read_rest(dir, buffer, &mut third, 24));
    assert_eq!(third.count(name), 1);
    assert_eq!(entry.ino, third.at(name).ino);
    // The destructors of the test, in reverse order: `~replacement`,
    // `~restored`, `~dir` and `~source`.
    syscall(CLOSE, &[replacement]);
    syscall(CLOSE, &[watched]);
    syscall(CLOSE, &[dir]);
    syscall(CLOSE, &[source]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    mounted_child_reports_underlying_inode(&mut m);
    retained_directory_uses_its_original_children_after_overmount(&mut m);
    small_batches_validate_closed_and_reused_slots(&mut m);
    exit_group(0)
}
