//! DragonOS, `copy_file_range_semantics.cc`: `copy_file_range` refuses a copy
//! between two filesystems with `EXDEV`, and leaves the descriptors' positions,
//! the offsets and the target's bytes as they were, even for a zero-length copy
//! and for an input offset past the end of the source; a bind mount shares the
//! superblock of its source, so a copy through it is clipped at the end of the
//! file and moves only the explicit offsets; within one filesystem the copy uses
//! the descriptors' positions, and a copy of a file onto an overlapping range
//! of itself is `EINVAL`; and a `/proc` file is refused with `EXDEV` before its
//! metadata size is consulted.
//! From `copy_file_range_semantics.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const WRITE: usize = 1;
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const PREAD64: usize = 17;
const ALARM: usize = 37;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const OPENAT: usize = 257;
const UNSHARE: usize = 272;
const COPY_FILE_RANGE: usize = 326;

// Errors.
const EXDEV: isize = 18;
const EINVAL: isize = 22;

// The flags of the calls (`fcntl.h`, `sched.h`, `sys/mount.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;
const CLONE_NEWNS: usize = 0x2_0000;
const MS_BIND: usize = 0x1000;
const MS_REC: usize = 1 << 14;
const MS_PRIVATE: usize = 1 << 18;

/// The root of the fixture: `mkdtemp("/tmp/cfr-semantics-XXXXXX")`, with the
/// fixed name `AAAAAA`.
const ROOT: &str = "/tmp/cfr-semantics-AAAAAA";

/// `CopyFileRangeSemantics`: what `SetUp` makes and `TearDown` takes down.
struct Fixture {
    root: UPtr<u8>,
    a: UPtr<u8>,
    b: UPtr<u8>,
    bind: UPtr<u8>,
    source: usize,
    target: usize,
    mounted_a: bool,
    mounted_b: bool,
    mounted_bind: bool,
}

impl Fixture {
    /// `SetUp`.
    fn new(m: &mut User) -> Self {
        syscall(ALARM, &[30]);
        let result = syscall(UNSHARE, &[CLONE_NEWNS]);
        assert_eq!(result, 0, "unshare failed: errno={}", -result);
        let slash = m.str("/");
        let result = syscall(MOUNT, &[0, slash, 0, MS_REC | MS_PRIVATE, 0]);
        assert_eq!(result, 0, "mount(/, private) failed: errno={}", -result);

        // `mkdtemp`: one `mkdir` of the fixed name.
        let root = m.str(ROOT);
        let result = syscall(MKDIR, &[root, 0o700]);
        assert_eq!(result, 0, "mkdtemp failed: errno={}", -result);
        let root = UPtr::<u8>::new(root);
        let a = UPtr::<u8>::new(m.str("/tmp/cfr-semantics-AAAAAA/a"));
        let b = UPtr::<u8>::new(m.str("/tmp/cfr-semantics-AAAAAA/b"));
        let bind = UPtr::<u8>::new(m.str("/tmp/cfr-semantics-AAAAAA/bind"));
        for path in [a, b, bind] {
            let result = syscall(MKDIR, &[path.0, 0o700]);
            assert_eq!(result, 0, "mkdir failed: errno={}", -result);
        }

        let tmpfs = m.str("tmpfs");
        let size = m.str("size=1m");
        let result = syscall(MOUNT, &[tmpfs, a.0, tmpfs, 0, size]);
        assert_eq!(result, 0, "mount(a) failed: errno={}", -result);
        let result = syscall(MOUNT, &[tmpfs, b.0, tmpfs, 0, size]);
        assert_eq!(result, 0, "mount(b) failed: errno={}", -result);
        let result = syscall(MOUNT, &[a.0, bind.0, 0, MS_BIND, 0]);
        assert_eq!(result, 0, "mount(bind) failed: errno={}", -result);

        let source = ok(syscall(
            OPENAT,
            &[
                AT_FDCWD as usize,
                m.str("/tmp/cfr-semantics-AAAAAA/a/source"),
                O_RDWR | O_CREAT,
                0o600,
            ],
        ));
        let data = m.bytes(b"0123456789abcdef");
        assert_eq!(syscall(WRITE, &[source, data.0, 16]), 16);
        let target = ok(syscall(
            OPENAT,
            &[
                AT_FDCWD as usize,
                m.str("/tmp/cfr-semantics-AAAAAA/b/target"),
                O_RDWR | O_CREAT,
                0o600,
            ],
        ));
        let data = m.bytes(b"target");
        assert_eq!(syscall(WRITE, &[target, data.0, 6]), 6);
        assert_eq!(syscall(LSEEK, &[source, 2, SEEK_SET]), 2);
        assert_eq!(syscall(LSEEK, &[target, 3, SEEK_SET]), 3);

        Fixture {
            root,
            a,
            b,
            bind,
            source,
            target,
            mounted_a: true,
            mounted_b: true,
            mounted_bind: true,
        }
    }
}

impl Drop for Fixture {
    /// `TearDown`.
    fn drop(&mut self) {
        syscall(CLOSE, &[self.source]);
        syscall(CLOSE, &[self.target]);
        if self.mounted_bind {
            let result = syscall(UMOUNT2, &[self.bind.0, 0]);
            assert_eq!(result, 0, "umount(bind) failed: errno={}", -result);
        }
        if self.mounted_b {
            let result = syscall(UMOUNT2, &[self.b.0, 0]);
            assert_eq!(result, 0, "umount(b) failed: errno={}", -result);
        }
        if self.mounted_a {
            let result = syscall(UMOUNT2, &[self.a.0, 0]);
            assert_eq!(result, 0, "umount(a) failed: errno={}", -result);
        }
        for path in [self.bind, self.b, self.a] {
            syscall(RMDIR, &[path.0]);
        }
        syscall(RMDIR, &[self.root.0]);
        syscall(ALARM, &[0]);
    }
}

/// `Rejected`: `Copy` fails with `EXDEV` whatever `len` and the input offset
/// are, and leaves the offsets, the positions and the target as they were.
fn rejected(f: &Fixture, m: &mut User, len: usize, explicit_offsets: bool, input_position: i64) {
    let input = m.value(input_position);
    let output = m.value(3i64);
    let off_in = if explicit_offsets { input.0 } else { 0 };
    let off_out = if explicit_offsets { output.0 } else { 0 };
    let result = syscall(
        COPY_FILE_RANGE,
        &[f.source, off_in, f.target, off_out, len, 0],
    );
    assert_eq!(result, -EXDEV, "copy_file_range: errno={}", -result);
    assert_eq!(input.load(), input_position);
    assert_eq!(output.load(), 3);
    assert_eq!(syscall(LSEEK, &[f.source, 0, SEEK_CUR]), 2);
    assert_eq!(syscall(LSEEK, &[f.target, 0, SEEK_CUR]), 3);
    let contents = m.room::<u8>(7);
    contents.put(&[0; 7]);
    assert_eq!(syscall(PREAD64, &[f.target, contents.0, 7, 0]), 6);
    assert!(contents.holds(b"target\0"));
}

/// `CopyFileRangeSemantics.CrossFilesystemExplicitPreservesState`.
fn cross_filesystem_explicit_preserves_state(m: &mut User) {
    let f = Fixture::new(m);
    rejected(&f, m, 4, true, 2);
}

/// `CopyFileRangeSemantics.CrossFilesystemImplicitPreservesState`.
fn cross_filesystem_implicit_preserves_state(m: &mut User) {
    let f = Fixture::new(m);
    rejected(&f, m, 4, false, 2);
}

/// `CopyFileRangeSemantics.CrossFilesystemZeroLengthStillChecksIdentity`.
fn cross_filesystem_zero_length_still_checks_identity(m: &mut User) {
    let f = Fixture::new(m);
    rejected(&f, m, 0, true, 2);
}

/// `CopyFileRangeSemantics.CrossFilesystemPastEofStillChecksIdentity`.
fn cross_filesystem_past_eof_still_checks_identity(m: &mut User) {
    let f = Fixture::new(m);
    rejected(&f, m, 4, true, 1000);
}

/// `CopyFileRangeSemantics.BindMountUsesSharedSuperblockAndClipsEof`.
fn bind_mount_uses_shared_superblock_and_clips_eof(m: &mut User) {
    let f = Fixture::new(m);
    let same = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/tmp/cfr-semantics-AAAAAA/bind/same"),
            O_RDWR | O_CREAT,
            0o600,
        ],
    ));
    let input = m.value(12i64);
    let output = m.value(1i64);
    let result = syscall(COPY_FILE_RANGE, &[f.source, input.0, same, output.0, 20, 0]);
    assert_eq!(result, 4);
    assert_eq!(input.load(), 16);
    assert_eq!(output.load(), 5);
    assert_eq!(syscall(LSEEK, &[f.source, 0, SEEK_CUR]), 2);
    assert_eq!(syscall(LSEEK, &[same, 0, SEEK_CUR]), 0);
    let data = m.room::<u8>(5);
    data.put(&[0; 5]);
    assert_eq!(syscall(PREAD64, &[same, data.0, 4, 1]), 4);
    assert!(data.holds(b"cdef\0"));
    assert_eq!(syscall(CLOSE, &[same]), 0);
}

/// `CopyFileRangeSemantics.SameFilesystemImplicitPositionsAndOverlap`.
fn same_filesystem_implicit_positions_and_overlap(m: &mut User) {
    let f = Fixture::new(m);
    let same = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            m.str("/tmp/cfr-semantics-AAAAAA/a/same"),
            O_RDWR | O_CREAT,
            0o600,
        ],
    ));
    assert_eq!(syscall(COPY_FILE_RANGE, &[f.source, 0, same, 0, 5, 0]), 5);
    assert_eq!(syscall(LSEEK, &[f.source, 0, SEEK_CUR]), 7);
    assert_eq!(syscall(LSEEK, &[same, 0, SEEK_CUR]), 5);
    let data = m.room::<u8>(6);
    data.put(&[0; 6]);
    assert_eq!(syscall(PREAD64, &[same, data.0, 5, 0]), 5);
    assert!(data.holds(b"23456\0"));
    let input = m.value(0i64);
    let output = m.value(1i64);
    let result = syscall(
        COPY_FILE_RANGE,
        &[f.source, input.0, f.source, output.0, 4, 0],
    );
    assert_eq!(result, -EINVAL, "copy_file_range: errno={}", -result);
    assert_eq!(input.load(), 0);
    assert_eq!(output.load(), 1);
    assert_eq!(syscall(CLOSE, &[same]), 0);
}

/// `CopyFileRangeSemantics.ProcFileRejectsBeforeMetadataEof`.
fn proc_file_rejects_before_metadata_eof(m: &mut User) {
    let f = Fixture::new(m);
    let proc = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/proc/version"), O_RDONLY, 0],
    ));
    let input = m.value(0i64);
    let output = m.value(0i64);
    let result = syscall(
        COPY_FILE_RANGE,
        &[proc, input.0, f.target, output.0, 65536, 0],
    );
    assert_eq!(result, -EXDEV, "copy_file_range: errno={}", -result);
    assert_eq!(input.load(), 0);
    assert_eq!(output.load(), 0);
    assert_eq!(syscall(CLOSE, &[proc]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    cross_filesystem_explicit_preserves_state(&mut m);
    cross_filesystem_implicit_preserves_state(&mut m);
    cross_filesystem_zero_length_still_checks_identity(&mut m);
    cross_filesystem_past_eof_still_checks_identity(&mut m);
    bind_mount_uses_shared_superblock_and_clips_eof(&mut m);
    same_filesystem_implicit_positions_and_overlap(&mut m);
    proc_file_rejects_before_metadata_eof(&mut m);
    exit_group(0)
}
