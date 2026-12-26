//! DragonOS, `xattr_syscall.cc`: the extended attribute calls, by path, by
//! descriptor and without following a symlink, on an ext4 file system on a loop
//! device: the permissions that they need, a read-only mount, the errors of
//! their arguments and in which order, the sizes of values and lists, names of
//! arbitrary bytes, and user buffers that fault, are copy-on-write or are
//! protected.
//! From `xattr_syscall.cc` and `loop_ext4_test_support.h`.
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
const MINCORE: usize = 27;
const GETPID: usize = 39;
const WAIT4: usize = 61;
const FTRUNCATE: usize = 77;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const UNLINK: usize = 87;
const SYMLINK: usize = 88;
const CHMOD: usize = 90;
const FCHMOD: usize = 91;
const SETRESUID: usize = 117;
const SETRESGID: usize = 119;
const STATFS: usize = 137;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const SETXATTR: usize = 188;
const LSETXATTR: usize = 189;
const FSETXATTR: usize = 190;
const GETXATTR: usize = 191;
const LGETXATTR: usize = 192;
const FGETXATTR: usize = 193;
const LISTXATTR: usize = 194;
const LLISTXATTR: usize = 195;
const FLISTXATTR: usize = 196;
const REMOVEXATTR: usize = 197;
const LREMOVEXATTR: usize = 198;
const FREMOVEXATTR: usize = 199;
const OPENAT: usize = 257;

// Errors.
const EPERM: isize = 1;
const ENOENT: isize = 2;
const E2BIG: isize = 7;
const EBADF: isize = 9;
const EACCES: isize = 13;
const EFAULT: isize = 14;
const EEXIST: isize = 17;
const EINVAL: isize = 22;
const ENOSPC: isize = 28;
const EROFS: isize = 30;
const ERANGE: isize = 34;
const ENODATA: isize = 61;

// The arguments of the calls.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_PATH: usize = 0x20_0000;
const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 2;
const MAP_FIXED: usize = 0x10;
const MAP_ANONYMOUS: usize = 0x20;
const MS_RDONLY: usize = 1;
const XATTR_CREATE: usize = 1;
const XATTR_REPLACE: usize = 2;
const LOOP_SET_FD: usize = 0x4c00;
const LOOP_CLR_FD: usize = 0x4c01;
const LOOP_CTL_GET_FREE: usize = 0x4c82;

/// `f_type`, the first field of `struct statfs` (120 bytes), of ext4.
const EXT4_SUPER_MAGIC: i64 = 0xef53;
const STATFS_SIZE: usize = 120;

const PAGE_SIZE: usize = 0x1000;
/// What one last-level page table maps.
const LEAF_SPAN: usize = 2 * 1024 * 1024;

/// `kName`, `kValue` (with its NUL, as `sizeof` counts it) and `kMax`.
const NAME: &[u8] = b"user.syscall_buffer\0";
const VALUE: &[u8] = b"original attribute bytes\0";
const MAX: usize = 65536;

/// The byte with which the outputs are filled before a call.
const FILL: u8 = 0xa7;

/// `Access`: by path, by descriptor, or by path without following a symlink.
#[derive(Clone, Copy)]
enum Access {
    Path,
    Fd,
    NoFollow,
}

const ACCESS: [Access; 3] = [Access::Path, Access::Fd, Access::NoFollow];

/// The image of an empty ext4 file system with blocks of 4 KiB. The C test finds
/// it three levels above its own program (`FixturePath`).
const FIXTURE: &str = "/fixtures/ext4_inode_identity.img";
const FIXTURE_SIZE: usize = 8 << 20;

/// `bytes` as a C string.
#[track_caller]
fn c_string(m: &mut User, bytes: &[u8]) -> usize {
    let at = m.room::<u8>(bytes.len() + 1);
    at.put(bytes);
    at.at(bytes.len()).store(0);
    at.0
}

/// The formatted text as a C string.
#[track_caller]
fn formatted(m: &mut User, text: core::fmt::Arguments) -> usize {
    let at = m.room::<u8>(128);
    let len = put_text(at, text);
    at.at(len).store(0);
    at.0
}

/// `memset`.
fn fill(at: usize, byte: u8, len: usize) {
    let chunk = [byte; 256];
    for offset in (0..len).step_by(chunk.len()) {
        UPtr::<u8>::new(at + offset).put(&chunk[..chunk.len().min(len - offset)]);
    }
}

/// `std::all_of(.., byte == expected)`.
fn all_are(at: usize, expected: u8, len: usize) -> bool {
    let mut chunk = [0; 256];
    (0..len).step_by(chunk.len()).all(|offset| {
        let part = &mut chunk[..256.min(len - offset)];
        UPtr::<u8>::new(at + offset).get(part);
        part.iter().all(|&byte| byte == expected)
    })
}

/// Whether the `len` bytes at `a` and at `b` are equal.
fn equal(a: UPtr<u8>, b: UPtr<u8>, len: usize) -> bool {
    (0..len).all(|i| a.at(i).load() == b.at(i).load())
}

/// Room for `len` bytes, all `byte`.
#[track_caller]
fn filled(m: &mut User, byte: u8, len: usize) -> UPtr<u8> {
    let at = m.room::<u8>(len);
    fill(at.0, byte, len);
    at
}

fn open(path: usize, flags: usize, mode: usize) -> isize {
    syscall(OPENAT, &[AT_FDCWD as usize, path, flags, mode])
}

fn close(fd: usize) -> isize {
    syscall(CLOSE, &[fd])
}

/// An anonymous private mapping of `len` bytes, readable and writable.
#[track_caller]
fn map_anonymous(len: usize) -> usize {
    ok(syscall(
        MMAP,
        &[
            0,
            len,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ))
}

fn mprotect(at: usize, len: usize, prot: usize) -> isize {
    syscall(MPROTECT, &[at, len, prot])
}

fn munmap(at: usize, len: usize) -> isize {
    syscall(MUNMAP, &[at, len])
}

/// `waitpid`, and `WIFEXITED` of the status; returns `WEXITSTATUS`.
#[track_caller]
fn wait_for_exit(m: &mut User, child: isize) -> i32 {
    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
    let status = status.load();
    assert_eq!(status & 0x7f, 0);
    (status >> 8) & 0xff
}

/// `CopySparseFile`: copies the file at `source` to `destination`, and leaves a
/// hole where a whole block that was read is zero.
fn copy_sparse_file(mut m: User, source: usize, destination: usize) {
    let source = open(source, O_RDONLY, 0);
    assert!(source >= 0, "open of the fixture: {source}");
    let source = source as usize;
    let buffer = m.room::<u8>(MAX);
    let mut size = 0;
    loop {
        let count = syscall(READ, &[source, buffer.0, MAX]);
        assert!(count >= 0);
        if count == 0 {
            break;
        }
        let count = count as usize;
        if all_are(buffer.0, 0, count) {
            ok(syscall(LSEEK, &[destination, count, SEEK_CUR]));
        } else {
            let mut done = 0;
            while done < count {
                let written = syscall(WRITE, &[destination, buffer.0 + done, count - done]);
                assert!(written > 0);
                done += written as usize;
            }
        }
        size += count;
    }
    // build.sh leaves out the zeros at the end of the image.
    let size = size.max(FIXTURE_SIZE);
    assert_eq!(syscall(FTRUNCATE, &[destination, size]), 0);
    assert_eq!(close(source), 0);
    assert_eq!(syscall(LSEEK, &[destination, 0, SEEK_SET]), 0);
}

/// `LoopExt4`: an ext4 image in `/tmp`, on a loop device, and where it is
/// mounted.
#[derive(Clone, Copy)]
struct LoopExt4 {
    image: usize,
    mount_point: usize,
    loop_path: usize,
    loop_fd: usize,
    backing_fd: usize,
}

impl LoopExt4 {
    /// `SetUp`, with `getpid()` in the names.
    #[track_caller]
    fn set_up(m: &mut User) -> (Self, isize) {
        let pid = syscall(GETPID, &[]);
        let image = formatted(m, format_args!("/tmp/ext4_inode_identity_{pid}.img"));
        let pid = syscall(GETPID, &[]);
        let mount_point = formatted(m, format_args!("/tmp/ext4_inode_identity_{pid}_mnt"));
        assert_eq!(syscall(MKDIR, &[mount_point, 0o700]), 0);

        let backing_fd = open(image, O_CREAT | O_EXCL | O_RDWR, 0o600);
        assert!(backing_fd >= 0);
        let source = m.str(FIXTURE);
        copy_sparse_file(*m, source, backing_fd as usize);
        close(backing_fd as usize);

        let control = m.str("/dev/loop-control");
        let control = open(control, O_RDWR, 0);
        assert!(control >= 0);
        let minor = syscall(IOCTL, &[control as usize, LOOP_CTL_GET_FREE, 0]);
        close(control as usize);
        assert!(minor >= 0);

        let loop_path = formatted(m, format_args!("/dev/loop{minor}"));
        let loop_fd = open(loop_path, O_RDWR, 0);
        assert!(loop_fd >= 0);
        let backing_fd = open(image, O_RDWR, 0);
        assert!(backing_fd >= 0);
        let (loop_fd, backing_fd) = (loop_fd as usize, backing_fd as usize);
        assert_eq!(syscall(IOCTL, &[loop_fd, LOOP_SET_FD, backing_fd]), 0);
        let filesystem = LoopExt4 {
            image,
            mount_point,
            loop_path,
            loop_fd,
            backing_fd,
        };
        (filesystem, pid)
    }

    #[track_caller]
    fn mount(&self, m: &mut User, flags: usize) {
        let ext4 = m.str("ext4");
        assert_eq!(
            syscall(MOUNT, &[self.loop_path, self.mount_point, ext4, flags, 0]),
            0
        );
    }

    #[track_caller]
    fn unmount(&self) {
        assert_eq!(syscall(UMOUNT2, &[self.mount_point, 0]), 0);
    }

    /// The destructor, of a file system that is mounted.
    fn destroy(&self) {
        syscall(UMOUNT2, &[self.mount_point, 0]);
        syscall(IOCTL, &[self.loop_fd, LOOP_CLR_FD, 0]);
        close(self.loop_fd);
        close(self.backing_fd);
        syscall(RMDIR, &[self.mount_point]);
        syscall(UNLINK, &[self.image]);
    }
}

/// The fixture `XattrSyscall`: a file with the attribute `kName` = `kValue` on
/// the file system.
#[derive(Clone, Copy)]
struct Fixture {
    filesystem: LoopExt4,
    /// The process number in the names.
    pid: isize,
    fd: isize,
    path: usize,
    name: usize,
    value: usize,
}

impl Fixture {
    /// `SetUp`.
    #[track_caller]
    fn set_up(m: &mut User) -> Self {
        let (filesystem, pid) = LoopExt4::set_up(m);
        filesystem.mount(m, 0);
        let st = filled(m, 0, STATFS_SIZE);
        assert_eq!(syscall(STATFS, &[filesystem.mount_point, st.0]), 0);
        assert_eq!(st.field::<i64>(0).load(), EXT4_SUPER_MAGIC);
        // `mkstemp`, with `AAAAAA` for `XXXXXX`.
        let path = formatted(
            m,
            format_args!("/tmp/ext4_inode_identity_{pid}_mnt/dunitest_xattr_syscall_AAAAAA"),
        );
        let fd = open(path, O_RDWR | O_CREAT | O_EXCL, 0o600);
        assert!(fd >= 0);
        let fixture = Fixture {
            filesystem,
            pid,
            fd,
            path,
            name: c_string(m, &NAME[..NAME.len() - 1]),
            value: m.bytes(VALUE).0,
        };
        assert_eq!(
            fixture.set(Access::Path, fixture.value, VALUE.len(), 0, fixture.name),
            0
        );
        fixture
    }

    /// `TearDown` and the destructor of the file system.
    fn tear_down(&self) {
        if self.fd >= 0 {
            close(self.fd as usize);
        }
        syscall(UNLINK, &[self.path]);
        self.filesystem.destroy();
    }

    /// `path + suffix`.
    fn path_with(&self, m: &mut User, suffix: &str) -> usize {
        let pid = self.pid;
        formatted(
            m,
            format_args!(
                "/tmp/ext4_inode_identity_{pid}_mnt/dunitest_xattr_syscall_AAAAAA{suffix}"
            ),
        )
    }

    fn set(&self, mode: Access, value: usize, size: usize, flags: usize, name: usize) -> isize {
        match mode {
            Access::Fd => syscall(FSETXATTR, &[self.fd as usize, name, value, size, flags]),
            Access::NoFollow => syscall(LSETXATTR, &[self.path, name, value, size, flags]),
            Access::Path => syscall(SETXATTR, &[self.path, name, value, size, flags]),
        }
    }

    fn get(&self, mode: Access, value: usize, size: usize, name: usize) -> isize {
        match mode {
            Access::Fd => syscall(FGETXATTR, &[self.fd as usize, name, value, size]),
            Access::NoFollow => syscall(LGETXATTR, &[self.path, name, value, size]),
            Access::Path => syscall(GETXATTR, &[self.path, name, value, size]),
        }
    }

    fn list(&self, mode: Access, value: usize, size: usize) -> isize {
        match mode {
            Access::Fd => syscall(FLISTXATTR, &[self.fd as usize, value, size]),
            Access::NoFollow => syscall(LLISTXATTR, &[self.path, value, size]),
            Access::Path => syscall(LISTXATTR, &[self.path, value, size]),
        }
    }

    fn remove(&self, mode: Access, name: usize) -> isize {
        match mode {
            Access::Fd => syscall(FREMOVEXATTR, &[self.fd as usize, name]),
            Access::NoFollow => syscall(LREMOVEXATTR, &[self.path, name]),
            Access::Path => syscall(REMOVEXATTR, &[self.path, name]),
        }
    }

    /// `ExpectOriginal`.
    #[track_caller]
    fn expect_original(&self, mut m: User) {
        let value = filled(&mut m, 0, VALUE.len());
        assert_eq!(
            VALUE.len() as isize,
            self.get(Access::Path, value.0, VALUE.len(), self.name)
        );
        assert!(value.holds(VALUE));
    }
}

/// `AttributeChangesRequireInodeWritePermission`.
fn attribute_changes_require_inode_write_permission(mut m: User) {
    let mut f = Fixture::set_up(&mut m);
    let check = m.str("user.check");
    let created = m.str("user.created");
    let trusted = m.str("trusted.check");
    let len = VALUE.len();
    assert_eq!(syscall(FCHMOD, &[f.fd as usize, 0o444]), 0);
    assert_eq!(f.set(Access::Path, f.value, len, 0, check), 0);
    assert_eq!(close(f.fd as usize), 0);
    f.fd = open(f.path, O_RDONLY, 0);
    assert!(f.fd >= 0);

    let sticky = f.path_with(&mut m, ".dir");
    let owned = f.path_with(&mut m, ".dir/owned");
    let link = f.path_with(&mut m, ".link");
    assert_eq!(syscall(MKDIR, &[sticky, 0o700]), 0);
    assert_eq!(syscall(CHMOD, &[sticky, 0o1777]), 0);
    assert_eq!(syscall(SETXATTR, &[sticky, f.name, f.value, len, 0]), 0);
    assert_eq!(syscall(SYMLINK, &[f.path, link]), 0);
    assert_eq!(syscall(LSETXATTR, &[link, f.name, f.value, len, 0]), -EPERM);

    let tid = m.room(1);
    let child = fork_tid(tid, move || {
        assert_eq!(syscall(SETRESGID, &[12345, 12345, 12345]), 0);
        assert_eq!(syscall(SETRESUID, &[12345, 12345, 12345]), 0);
        assert_eq!(open(f.path, O_WRONLY, 0), -EACCES);
        for mode in ACCESS {
            assert_eq!(f.set(mode, f.value, len, 0, created), -EACCES);
            assert_eq!(f.remove(mode, check), -EACCES);
            assert_eq!(len as isize, f.get(mode, 0, 0, check));
        }
        assert_eq!(
            syscall(SETXATTR, &[sticky, f.name, f.value, len, 0]),
            -EPERM
        );
        let writable = open(owned, O_CREAT | O_RDONLY | O_EXCL, 0o644);
        assert!(writable >= 0);
        let writable = writable as usize;
        assert_eq!(syscall(FSETXATTR, &[writable, f.name, f.value, len, 0]), 0);
        assert_eq!(syscall(FREMOVEXATTR, &[writable, f.name]), 0);
        assert_eq!(
            syscall(FSETXATTR, &[writable, trusted, f.value, len, 0]),
            -EPERM
        );
        0
    });
    assert!(child >= 0);
    assert_eq!(wait_for_exit(&mut m, child), 0);
    let value = filled(&mut m, 0, len);
    assert_eq!(len as isize, f.get(Access::Path, value.0, len, check));
    assert!(value.holds(VALUE));
    assert_eq!(f.get(Access::Path, 0, 0, created), -ENODATA);
    assert_eq!(syscall(GETXATTR, &[owned, trusted, 0, 0]), -ENODATA);
    assert_eq!(syscall(UNLINK, &[owned]), 0);
    assert_eq!(syscall(RMDIR, &[sticky]), 0);
    assert_eq!(syscall(UNLINK, &[link]), 0);
    f.tear_down();
}

/// `ReadonlyMountRejectsMutationBeforeNamespaceChecks`.
fn readonly_mount_rejects_mutation_before_namespace_checks(mut m: User) {
    let mut f = Fixture::set_up(&mut m);
    let link = f.path_with(&mut m, ".link");
    assert_eq!(syscall(SYMLINK, &[f.path, link]), 0);
    assert_eq!(close(f.fd as usize), 0);
    f.filesystem.unmount();
    f.filesystem.mount(&mut m, MS_RDONLY);
    f.fd = open(f.path, O_RDONLY, 0);
    assert!(f.fd >= 0);
    assert_eq!(
        syscall(LSETXATTR, &[link, f.name, f.value, VALUE.len(), 0]),
        -EROFS
    );
    assert_eq!(syscall(LREMOVEXATTR, &[link, f.name]), -EROFS);
    assert_eq!(f.remove(Access::Fd, f.name), -EROFS);
    f.expect_original(m);
    f.tear_down();
}

/// `MutationRequiresPathOrOpenFile`.
fn mutation_requires_path_or_open_file(mut m: User) {
    let f = Fixture::set_up(&mut m);
    let empty = m.str("");
    let len = VALUE.len();
    assert_eq!(
        syscall(SETXATTR, &[empty, f.name, f.value, len, 0]),
        -ENOENT
    );
    assert_eq!(syscall(REMOVEXATTR, &[empty, f.name]), -ENOENT);
    let path_fd = open(f.path, O_PATH, 0);
    assert!(path_fd >= 0);
    let path_fd = path_fd as usize;
    assert_eq!(
        syscall(FSETXATTR, &[path_fd, f.name, f.value, len, 0]),
        -EBADF
    );
    assert_eq!(syscall(FREMOVEXATTR, &[path_fd, f.name]), -EBADF);
    assert_eq!(close(path_fd), 0);
    f.expect_original(m);
    f.tear_down();
}

/// `ReadOnlyOutputReturnsEFAULT`.
fn read_only_output_returns_efault(mut m: User) {
    let f = Fixture::set_up(&mut m);
    let output = map_anonymous(PAGE_SIZE);
    fill(output, 0x5a, PAGE_SIZE);
    assert_eq!(mprotect(output, PAGE_SIZE, PROT_READ), 0);
    for mode in ACCESS {
        assert_eq!(f.get(mode, output, MAX, f.name), -EFAULT);
        assert_eq!(f.list(mode, output, MAX), -EFAULT);
    }
    assert_eq!(munmap(output, PAGE_SIZE), 0);
    f.expect_original(m);
    f.tear_down();
}

/// `OutputCapacityCopiesOnlyActualBytes`.
fn output_capacity_copies_only_actual_bytes(mut m: User) {
    let f = Fixture::set_up(&mut m);
    let len = VALUE.len();
    let capacities = [len, 2048, 2049, 4096, 4097, 8192, 8193, 65535, MAX, MAX + 1];
    let output = m.room::<u8>(MAX + 1 + 16);
    let small = m.room::<u8>(VALUE.len());
    for mode in ACCESS {
        let needed = f.list(mode, 0, 0);
        assert!(needed > 0);
        let listed = needed as usize;
        for capacity in capacities {
            let size = capacity + 16;
            fill(output.0, FILL, size);
            assert_eq!(len as isize, f.get(mode, output.0, capacity, f.name));
            assert!(output.holds(VALUE));
            assert!(all_are(output.0 + len, FILL, size - len));
            fill(output.0, FILL, size);
            assert_eq!(needed, f.list(mode, output.0, capacity));
            assert!(output.holds(NAME));
            assert!(all_are(output.0 + listed, FILL, size - listed));
        }
        fill(small.0, FILL, len);
        assert_eq!(f.get(mode, small.0, len - 1, f.name), -ERANGE);
        assert!(all_are(small.0, FILL, len));
        assert_eq!(f.list(mode, small.0, listed - 1), -ERANGE);
        assert!(all_are(small.0, FILL, len));
    }
    f.tear_down();
}

/// `EmptyResultsIgnoreInvalidPointers`.
fn empty_results_ignore_invalid_pointers(mut m: User) {
    let f = Fixture::set_up(&mut m);
    let bad = 1;
    for mode in ACCESS {
        assert_eq!(VALUE.len() as isize, f.get(mode, bad, 0, f.name));
        assert_eq!(NAME.len() as isize, f.list(mode, bad, 0));
        assert_eq!(f.set(mode, bad, 0, 0, f.name), 0);
        assert_eq!(f.get(mode, 0, MAX, f.name), 0);
        assert_eq!(f.set(mode, f.value, VALUE.len(), 0, f.name), 0);
    }
    assert_eq!(syscall(REMOVEXATTR, &[f.path, f.name]), 0);
    for mode in ACCESS {
        assert_eq!(f.list(mode, 0, MAX), 0);
    }
    f.tear_down();
}

/// `InputBoundariesFlagsAndDescriptorPrecedence`.
fn input_boundaries_flags_and_descriptor_precedence(mut m: User) {
    let f = Fixture::set_up(&mut m);
    let input = m.room::<u8>(MAX + 1);
    for index in 0..=MAX {
        input.at(index).store((index * 37) as u8);
    }
    let output = m.room::<u8>(MAX);
    for mode in ACCESS {
        for size in [0, 1, 2048] {
            assert_eq!(f.set(mode, input.0, size, 0, f.name), 0);
            fill(output.0, FILL, size + 1);
            assert_eq!(size as isize, f.get(mode, output.0, size + 1, f.name));
            assert!(equal(input, output, size));
            assert_eq!(FILL, output.at(size).load());
        }
        assert_eq!(f.set(mode, f.value, VALUE.len(), 0, f.name), 0);
        assert_eq!(f.set(mode, 1, MAX + 1, 0, f.name), -E2BIG);
        assert_eq!(f.set(mode, 1, 1, 0x4000, f.name), -EINVAL);
        assert_eq!(f.set(mode, input.0, 1, XATTR_CREATE, f.name), -EEXIST);
        f.expect_original(m);
        // ext4 with ea_inode may support this; single-block ext4 rejects it.
        let result = f.set(mode, input.0, MAX, XATTR_REPLACE, f.name);
        if result == 0 {
            fill(output.0, 0, MAX);
            assert_eq!(MAX as isize, f.get(mode, output.0, MAX, f.name));
            assert!(equal(output, input, MAX));
            assert_eq!(f.set(mode, f.value, VALUE.len(), 0, f.name), 0);
        } else {
            assert!(result == -ENOSPC || result == -E2BIG, "{result}");
            f.expect_original(m);
        }
    }
    let none = usize::MAX;
    assert_eq!(syscall(FSETXATTR, &[none, 0, 0, MAX + 1, 0x4000]), -EBADF);
    assert_eq!(syscall(FGETXATTR, &[none, 0, 0, MAX]), -EBADF);
    assert_eq!(syscall(FLISTXATTR, &[none, 0, MAX]), -EBADF);
    f.tear_down();
}

/// `NameAndPathErrorsRetainLinuxPrecedence`.
fn name_and_path_errors_retain_linux_precedence(mut m: User) {
    let f = Fixture::set_up(&mut m);
    let missing = f.path_with(&mut m, ".missing");
    let empty = m.str("");
    assert_eq!(syscall(SETXATTR, &[missing, empty, 0, 0, 0]), -ERANGE);
    assert_eq!(syscall(SETXATTR, &[missing, 0, 0, 0, 0x4000]), -EINVAL);
    assert_eq!(syscall(GETXATTR, &[missing, 0, 0, 0]), -ENOENT);
    assert_eq!(syscall(FSETXATTR, &[f.fd as usize, 0, 0, 0, 0]), -EFAULT);
    assert_eq!(syscall(FGETXATTR, &[f.fd as usize, empty, 0, 0]), -ERANGE);
    f.expect_original(m);
    f.tear_down();
}

/// `RemoveCopiesNameBeforePathButDescriptorBeforeName`.
fn remove_copies_name_before_path_but_descriptor_before_name(mut m: User) {
    let f = Fixture::set_up(&mut m);
    let missing = f.path_with(&mut m, ".missing");
    let empty = m.str("");
    let long_name = c_string(&mut m, &[b'x'; 256]);
    // REMOVE copies the name before path resolution, unlike GET. Neither
    // path lookup failure nor a bad pathname may hide a name-copy error.
    for operation in [REMOVEXATTR, LREMOVEXATTR] {
        for pathname in [missing, 0] {
            for name in [empty, long_name] {
                assert_eq!(syscall(operation, &[pathname, name]), -ERANGE);
            }
            assert_eq!(syscall(operation, &[pathname, 0]), -EFAULT);
        }
        assert_eq!(syscall(operation, &[missing, f.name]), -ENOENT);
        assert_eq!(syscall(operation, &[0, f.name]), -EFAULT);
    }
    for name in [0, empty, long_name] {
        assert_eq!(syscall(FREMOVEXATTR, &[usize::MAX, name]), -EBADF);
    }
    for mode in ACCESS {
        assert_eq!(f.remove(mode, empty), -ERANGE);
        assert_eq!(f.remove(mode, long_name), -ERANGE);
    }
    f.expect_original(m);
    f.tear_down();
}

/// How many of the NUL-terminated entries of `list` are `name`; every entry
/// has its NUL.
#[track_caller]
fn count_entries(list: &[u8], name: Option<&[u8]>) -> usize {
    let mut matches = 0;
    let mut rest = list;
    while !rest.is_empty() {
        let size = rest.iter().position(|&byte| byte == 0);
        let size = size.expect("unterminated xattr list entry");
        if name.is_none_or(|name| &rest[..size] == name) {
            matches += 1;
        }
        rest = &rest[size + 1..];
    }
    matches
}

const BYTE_NAMES: [&[u8]; 3] = [
    b"user.byte_\xff",
    b"user.byte_\xfe",
    b"user.byte_\xef\xbf\xbd",
];
const BYTE_VALUES: [&[u8]; 3] = [b"first", b"second", b"replacement"];

/// The `check` of `NamesPreserveArbitraryBytesAcrossAllEntryPoints`.
fn check_byte_names(f: &Fixture, mut m: User, names: &[usize; 3]) {
    let value = m.room::<u8>(32);
    let listed = m.room::<u8>(256);
    for mode in ACCESS {
        for (&name, expected) in names.iter().zip(BYTE_VALUES) {
            fill(value.0, 0, 32);
            assert_eq!(expected.len() as isize, f.get(mode, value.0, 32, name));
            assert!(value.holds(expected));
        }
        let size = f.list(mode, 0, 0);
        assert!(size > 0);
        let len = size as usize;
        fill(listed.0, 0, len);
        assert_eq!(size, f.list(mode, listed.0, len));
        let mut entries = [0; 256];
        listed.get(&mut entries[..len]);
        let entries = &entries[..len];
        assert_eq!(BYTE_NAMES.len() + 1, count_entries(entries, None));
        for name in BYTE_NAMES {
            assert_eq!(1, count_entries(entries, Some(name)));
        }
        assert_eq!(1, count_entries(entries, Some(&NAME[..NAME.len() - 1])));
    }
}

/// `NamesPreserveArbitraryBytesAcrossAllEntryPoints`.
fn names_preserve_arbitrary_bytes_across_all_entry_points(mut m: User) {
    let mut f = Fixture::set_up(&mut m);
    // The replacement-character name is deliberately distinct from each
    // invalid UTF-8 byte sequence; lossy conversion would alias these keys.
    let names = BYTE_NAMES.map(|name| c_string(&mut m, name));
    let values = BYTE_VALUES.map(|value| m.bytes(value).0);
    for index in 0..names.len() {
        assert_eq!(
            f.set(
                ACCESS[index],
                values[index],
                BYTE_VALUES[index].len(),
                XATTR_CREATE,
                names[index]
            ),
            0
        );
    }
    check_byte_names(&f, m, &names);
    assert_eq!(close(f.fd as usize), 0);
    f.filesystem.unmount();
    f.filesystem.mount(&mut m, 0);
    f.fd = open(f.path, O_RDWR, 0);
    assert!(f.fd >= 0);
    check_byte_names(&f, m, &names);
    for index in 0..names.len() {
        assert_eq!(f.remove(ACCESS[index], names[index]), 0);
        for mode in ACCESS {
            assert_eq!(f.get(mode, 0, 0, names[index]), -ENODATA);
            for remaining in index + 1..names.len() {
                assert_eq!(
                    BYTE_VALUES[remaining].len() as isize,
                    f.get(mode, 0, 0, names[remaining])
                );
            }
        }
    }
    f.expect_original(m);
    f.tear_down();
}

/// `GnuNamesRemainDistinctFromUserNames`.
fn gnu_names_remain_distinct_from_user_names(mut m: User) {
    const GNU: &[u8] = b"gnu.byte_\xff";
    const USER: &[u8] = b"user.byte_\xff";
    const LIST_SIZE: usize = NAME.len() + GNU.len() + 1 + USER.len() + 1;
    let f = Fixture::set_up(&mut m);
    let gnu = c_string(&mut m, GNU);
    let user = c_string(&mut m, USER);
    let gnu_value = m.str("gnu");
    let user_value = m.str("user");
    let new_value = m.str("new");
    let value = m.room::<u8>(8);
    let names = m.room::<u8>(LIST_SIZE);
    for mode in ACCESS {
        assert_eq!(f.set(mode, gnu_value, 3, XATTR_CREATE, gnu), 0);
        assert_eq!(f.set(mode, user_value, 4, XATTR_CREATE, user), 0);
        fill(value.0, 0, 8);
        assert_eq!(3, f.get(mode, value.0, 8, gnu));
        assert!(value.holds(b"gnu"));
        assert_eq!(4, f.get(mode, value.0, 8, user));
        assert!(value.holds(b"user"));
        fill(names.0, 0, LIST_SIZE);
        assert_eq!(LIST_SIZE as isize, f.list(mode, names.0, LIST_SIZE));
        let mut listed = [0; LIST_SIZE];
        names.get(&mut listed);
        for expected in [&NAME[..NAME.len() - 1], GNU, USER] {
            assert_eq!(1, count_entries(&listed, Some(expected)));
        }
        assert_eq!(f.set(mode, new_value, 3, XATTR_REPLACE, gnu), 0);
        assert_eq!(3, f.get(mode, value.0, 8, gnu));
        assert!(value.holds(b"new"));
        assert_eq!(f.remove(mode, gnu), 0);
        assert_eq!(f.get(mode, 0, 0, gnu), -ENODATA);
        assert_eq!(4, f.get(mode, value.0, 8, user));
        assert!(value.holds(b"user"));
        assert_eq!(f.remove(mode, user), 0);
    }
    f.expect_original(m);
    f.tear_down();
}

/// `NameByteLimitIncludesNamespaceAndExcludesTerminator`.
fn name_byte_limit_includes_namespace_and_excludes_terminator(mut m: User) {
    let f = Fixture::set_up(&mut m);
    // Linux XATTR_NAME_MAX is 255 bytes for the complete namespace + suffix.
    let mut bytes = [b'x'; 256];
    bytes[..5].copy_from_slice(b"user.");
    bytes[254] = 0xff;
    let name = c_string(&mut m, &bytes[..255]);
    let too_long = c_string(&mut m, &bytes);
    let len = VALUE.len();
    let value = m.room::<u8>(len);
    for mode in ACCESS {
        assert_eq!(f.set(mode, f.value, len, XATTR_CREATE, name), 0);
        fill(value.0, 0, len);
        assert_eq!(len as isize, f.get(mode, value.0, len, name));
        assert!(value.holds(VALUE));
        assert_eq!(f.set(mode, f.value, len, 0, too_long), -ERANGE);
        assert_eq!(f.get(mode, 0, 0, too_long), -ERANGE);
        assert_eq!(f.remove(mode, too_long), -ERANGE);
        assert_eq!(f.remove(mode, name), 0);
    }
    f.expect_original(m);
    f.tear_down();
}

/// `ProtectedCopyFaultsPreserveAttributeAndAllowRecovery`.
fn protected_copy_faults_preserve_attribute_and_allow_recovery(mut m: User) {
    let f = Fixture::set_up(&mut m);
    let user_missing = m.str("user.missing");
    let mapping = map_anonymous(PAGE_SIZE * 2);
    fill(mapping, 0xa7, PAGE_SIZE * 2);
    assert_eq!(mprotect(mapping + PAGE_SIZE, PAGE_SIZE, PROT_NONE), 0);
    let output = m.room::<u8>(128);
    for mode in ACCESS {
        for bad in [mapping + PAGE_SIZE, mapping + PAGE_SIZE - 4] {
            assert_eq!(f.set(mode, bad, VALUE.len(), 0, f.name), -EFAULT);
            f.expect_original(m);
            assert_eq!(f.get(mode, bad, MAX, f.name), -EFAULT);
            assert_eq!(f.list(mode, bad, MAX), -EFAULT);
            fill(output.0, 0, 128);
            assert_eq!(VALUE.len() as isize, f.get(mode, output.0, 128, f.name));
            assert_eq!(NAME.len() as isize, f.list(mode, output.0, 128));
        }
        assert_eq!(
            syscall(GETXATTR, &[f.path, user_missing, mapping + PAGE_SIZE, MAX]),
            -ENODATA
        );
    }
    assert_eq!(munmap(mapping, PAGE_SIZE * 2), 0);
    f.tear_down();
}

/// `PrivateOutputHandlesCopyOnWrite`.
fn private_output_handles_copy_on_write(mut m: User) {
    let f = Fixture::set_up(&mut m);
    let output = map_anonymous(PAGE_SIZE * 2);
    fill(output, 0xa7, PAGE_SIZE * 2);
    let tid = m.room(1);
    let child = fork_tid(tid, move || {
        for mode in ACCESS {
            assert_eq!(f.get(mode, output, MAX, f.name), VALUE.len() as isize);
            assert!(UPtr::<u8>::new(output).holds(VALUE));
            assert_eq!(f.list(mode, output + PAGE_SIZE, MAX), NAME.len() as isize);
            assert!(UPtr::<u8>::new(output + PAGE_SIZE).holds(NAME));
        }
        0
    });
    assert!(child >= 0);
    assert_eq!(wait_for_exit(&mut m, child), 0);
    assert!(all_are(output, 0xa7, PAGE_SIZE * 2));
    assert_eq!(munmap(output, PAGE_SIZE * 2), 0);
    f.tear_down();
}

/// `ResidentNonePageSurvivesSiblingUnmapAndRestoresBytes`.
fn resident_none_page_survives_sibling_unmap_and_restores_bytes(mut m: User) {
    let f = Fixture::set_up(&mut m);
    let reservation = map_anonymous(LEAF_SPAN * 2);
    // Two touched entries in one otherwise untouched leaf table. Removing the
    // accessible entry must not reclaim the table containing the NONE entry.
    let resident = (reservation + LEAF_SPAN - 1) & !(LEAF_SPAN - 1);
    fill(resident, 0x47, PAGE_SIZE);
    fill(resident + PAGE_SIZE, 0x39, PAGE_SIZE);
    assert_eq!(mprotect(resident, PAGE_SIZE, PROT_NONE), 0);
    let present = m.value(0u8);
    assert_eq!(syscall(MINCORE, &[resident, PAGE_SIZE, present.0]), 0);
    assert_eq!(1, present.load() & 1);
    for mode in ACCESS {
        assert_eq!(f.set(mode, resident, VALUE.len(), 0, f.name), -EFAULT);
        f.expect_original(m);
    }
    assert_eq!(munmap(resident + PAGE_SIZE, PAGE_SIZE), 0);
    present.store(0);
    assert_eq!(syscall(MINCORE, &[resident, PAGE_SIZE, present.0]), 0);
    assert_eq!(1, present.load() & 1);
    assert_eq!(mprotect(resident, PAGE_SIZE, PROT_READ | PROT_WRITE), 0);
    assert!(all_are(resident, 0x47, PAGE_SIZE));
    assert_eq!(mprotect(resident, PAGE_SIZE, PROT_NONE), 0);
    assert_eq!(munmap(resident, PAGE_SIZE), 0);
    assert_eq!(
        resident as isize,
        syscall(
            MMAP,
            &[
                resident,
                PAGE_SIZE,
                PROT_READ | PROT_WRITE,
                MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS,
                usize::MAX,
                0
            ]
        )
    );
    assert!(all_are(resident, 0, PAGE_SIZE));
    assert_eq!(munmap(reservation, LEAF_SPAN * 2), 0);
    f.tear_down();
}

/// `ForkRetainsNonePagesAndRestoredWritesUseCopyOnWrite`.
fn fork_retains_none_pages_and_restored_writes_use_copy_on_write(mut m: User) {
    let f = Fixture::set_up(&mut m);
    let resident = map_anonymous(PAGE_SIZE * 2);
    fill(resident, 0x63, PAGE_SIZE * 2);
    assert_eq!(mprotect(resident, PAGE_SIZE * 2, PROT_NONE), 0);
    let tid = m.room(1);
    let mut own = m;
    let child = fork_tid(tid, move || {
        let present = filled(&mut own, 0, 2);
        assert_eq!(syscall(MINCORE, &[resident, PAGE_SIZE * 2, present.0]), 0);
        assert!(present.load() & 1 != 0);
        assert!(present.at(1).load() & 1 != 0);
        assert_eq!(mprotect(resident, PAGE_SIZE, PROT_READ | PROT_WRITE), 0);
        assert!(all_are(resident, 0x63, PAGE_SIZE));
        fill(resident, 0x91, PAGE_SIZE);
        // The second inherited resident page remains NONE through child exit.
        0
    });
    assert!(child >= 0);
    assert_eq!(wait_for_exit(&mut m, child), 0);
    assert_eq!(mprotect(resident, PAGE_SIZE * 2, PROT_READ | PROT_WRITE), 0);
    assert!(all_are(resident, 0x63, PAGE_SIZE * 2));
    assert_eq!(mprotect(resident, PAGE_SIZE * 2, PROT_NONE), 0);
    assert_eq!(munmap(resident, PAGE_SIZE * 2), 0);
    f.tear_down();
}

/// `SymlinkReadsUseNamespacePolicyAndFollowSemantics`.
fn symlink_reads_use_namespace_policy_and_follow_semantics(mut m: User) {
    let f = Fixture::set_up(&mut m);
    let link = f.path_with(&mut m, ".link");
    assert_eq!(syscall(SYMLINK, &[f.path, link]), 0);
    let capability = m.str("security.capability");
    let user_missing = m.str("user.missing");
    let trusted_missing = m.str("trusted.missing");
    for name in [capability, user_missing, trusted_missing] {
        assert_eq!(syscall(LGETXATTR, &[link, name, 0, 0]), -ENODATA);
    }
    let len = VALUE.len();
    let value = filled(&mut m, 0, len);
    assert_eq!(
        len as isize,
        syscall(GETXATTR, &[link, f.name, value.0, len])
    );
    assert!(value.holds(VALUE));
    assert_eq!(syscall(LGETXATTR, &[link, f.name, 0, 0]), -ENODATA);
    assert_eq!(syscall(UNLINK, &[f.path]), 0);
    assert_eq!(syscall(GETXATTR, &[link, capability, 0, 0]), -ENOENT);
    assert_eq!(syscall(LGETXATTR, &[link, capability, 0, 0]), -ENODATA);
    assert_eq!(syscall(UNLINK, &[link]), 0);
    f.tear_down();
}

pub fn main() {
    // In an installed DragonOS a script has done this before the test starts.
    if cfg!(miri) {
        init::dragonos_tmp();
    }
    // Each test gets the same memory anew.
    let m = User::new(0x8_0000);
    attribute_changes_require_inode_write_permission(m);
    readonly_mount_rejects_mutation_before_namespace_checks(m);
    mutation_requires_path_or_open_file(m);
    read_only_output_returns_efault(m);
    output_capacity_copies_only_actual_bytes(m);
    empty_results_ignore_invalid_pointers(m);
    input_boundaries_flags_and_descriptor_precedence(m);
    name_and_path_errors_retain_linux_precedence(m);
    remove_copies_name_before_path_but_descriptor_before_name(m);
    names_preserve_arbitrary_bytes_across_all_entry_points(m);
    gnu_names_remain_distinct_from_user_names(m);
    name_byte_limit_includes_namespace_and_excludes_terminator(m);
    protected_copy_faults_preserve_attribute_and_allow_recovery(m);
    private_output_handles_copy_on_write(m);
    resident_none_page_survives_sibling_unmap_and_restores_bytes(m);
    fork_retains_none_pages_and_restored_writes_use_copy_on_write(m);
    symlink_reads_use_namespace_policy_and_follow_semantics(m);
    exit_group(0)
}
