//! Asterinas, `fs/name_max/name_max.c`: path components longer than `NAME_MAX`.
//! In `/tmp/name_max`, with `NAME_MAX` as `statfs` reports it, every call that
//! creates, removes, looks up or renames a name of `NAME_MAX + 1` characters or
//! more fails with `ENAMETOOLONG`: as a relative and an absolute path, with a
//! trailing slash, below a directory descriptor, and as an intermediate
//! component. A name of exactly `NAME_MAX` characters works.
//! From `fs/name_max/name_max.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const WRITE: usize = 1;
const CLOSE: usize = 3;
const ACCESS: usize = 21;
const GETCWD: usize = 79;
const CHDIR: usize = 80;
const RENAME: usize = 82;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const CREAT: usize = 85;
const LINK: usize = 86;
const UNLINK: usize = 87;
const SYMLINK: usize = 88;
const STATFS: usize = 137;
const OPENAT: usize = 257;
const MKDIRAT: usize = 258;
const MKNODAT: usize = 259;
const NEWFSTATAT: usize = 262;
const UNLINKAT: usize = 263;

// The flags of the calls (`fcntl.h`, `sys/stat.h`, `unistd.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 0o1;
const O_CREAT: usize = 0o100;
const O_DIRECTORY: usize = 0o200000;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;
const AT_REMOVEDIR: usize = 0x200;
const S_IFREG: usize = 0o100000;
const F_OK: usize = 0;
const STDERR: usize = 2;

// Errors.
const ENOENT: isize = 2;
const EEXIST: isize = 17;
const ENAMETOOLONG: isize = 36;

const PATH_MAX: usize = 4096;
/// `struct stat` of the x86-64 ABI.
const STAT_SIZE: usize = 144;
/// `struct statfs`: 120 bytes, with `f_namelen` at 64.
const STATFS_SIZE: usize = 120;
const F_NAMELEN: usize = 64;

/// The `TEST_TMPDIR` of the test, which is not set, is `/tmp`.
const TMPDIR: &str = "/tmp";

/// The global strings of the test, in user memory.
#[derive(Clone, Copy)]
struct Env {
    base_dir: usize,
    valid_file: usize,
    orig_cwd: UPtr<u8>,
    name_valid: usize,
    name_valid2: usize,
    name_too_long: usize,
    name_large: usize,
}

/// `snprintf(buffer, size, ..)` of C strings: joins `parts` into a buffer of
/// `size` bytes, and asserts that they fit, as the test does.
fn join(m: &mut User, size: usize, parts: &[usize]) -> usize {
    let out = m.room::<u8>(size);
    let mut len = 0;
    for &part in parts {
        let part = UPtr::<u8>::new(part);
        let mut i = 0;
        while part.at(i).load() != 0 {
            if len + 1 < size {
                out.at(len).store(part.at(i).load());
            }
            len += 1;
            i += 1;
        }
    }
    assert!(len > 0 && len < size);
    out.at(len).store(0);
    out.0
}

/// A string of `count` times `byte`, in a buffer of `size` bytes.
fn name(m: &mut User, size: usize, byte: u8, count: usize) -> usize {
    let out = m.room::<u8>(size);
    for i in 0..count {
        out.at(i).store(byte);
    }
    out.at(count).store(0);
    out.0
}

/// `open(path, flags, mode)`.
fn open(path: usize, flags: usize, mode: usize) -> isize {
    syscall(OPENAT, &[AT_FDCWD as usize, path, flags, mode])
}

/// `stat` or `lstat`, by `flags`.
fn stat(m: &mut User, path: usize, flags: usize) -> isize {
    let st = m.room::<u8>(STAT_SIZE);
    syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, st.0, flags])
}

/// `ensure_dir`: `mkdir(path, 0755)`, which may find the directory there.
fn ensure_dir(path: usize) {
    let r = syscall(MKDIR, &[path, 0o755]);
    assert!(r >= 0 || r == -EEXIST);
}

/// `remove_file_if_exists`.
fn remove_file_if_exists(path: usize) {
    let r = syscall(UNLINK, &[path]);
    assert!(r >= 0 || r == -ENOENT);
}

/// `remove_dir_if_exists`.
fn remove_dir_if_exists(path: usize) {
    let r = syscall(RMDIR, &[path]);
    assert!(r >= 0 || r == -ENOENT);
}

/// `setup_prepare_name_max_env`: the directory with a file in it, the names,
/// and the change into the directory.
fn prepare_name_max_env(m: &mut User) -> Env {
    let line = m.room::<u8>(64);
    let len = put_text(line, format_args!("fixture={TMPDIR}\n"));
    syscall(WRITE, &[STDERR, line.0, len]);

    let tmpdir = m.str(TMPDIR);
    let leaf = m.str("/name_max");
    let base_dir = join(m, PATH_MAX, &[tmpdir, leaf]);
    let leaf = m.str("/valid_file");
    let valid_file = join(m, PATH_MAX, &[base_dir, leaf]);

    remove_file_if_exists(valid_file);
    remove_dir_if_exists(base_dir);

    ensure_dir(base_dir);
    let fd = syscall(CREAT, &[valid_file, 0o644]);
    assert!(fd >= 0);
    assert!(syscall(CLOSE, &[fd as usize]) >= 0);

    let st = m.room::<u8>(STATFS_SIZE);
    assert_eq!(syscall(STATFS, &[base_dir, st.0]), 0);
    let name_max = st.field::<u64>(F_NAMELEN).load() as usize;
    assert!(name_max > 0 && name_max < PATH_MAX);

    let name_valid = name(m, PATH_MAX, b'a', name_max);
    let name_valid2 = name(m, PATH_MAX, b'b', name_max);
    let name_too_long = name(m, PATH_MAX, b'c', name_max + 1);
    let name_large = name(m, PATH_MAX * 2, b'd', name_max + 256);

    let orig_cwd = m.room::<u8>(PATH_MAX);
    assert!(syscall(GETCWD, &[orig_cwd.0, PATH_MAX]) > 0);
    assert!(syscall(CHDIR, &[base_dir]) >= 0);

    Env {
        base_dir,
        valid_file,
        orig_cwd,
        name_valid,
        name_valid2,
        name_too_long,
        name_large,
    }
}

/// `creation_name_too_long`.
fn creation_name_too_long(m: &mut User, env: Env) {
    let long = env.name_too_long;
    assert_eq!(open(long, O_CREAT | O_WRONLY, 0o644), -ENAMETOOLONG);
    assert_eq!(syscall(CREAT, &[long, 0o644]), -ENAMETOOLONG);
    assert_eq!(syscall(MKDIR, &[long, 0o755]), -ENAMETOOLONG);
    assert_eq!(
        syscall(MKNODAT, &[AT_FDCWD as usize, long, S_IFREG | 0o644, 0]),
        -ENAMETOOLONG
    );
    let target = m.str("target");
    assert_eq!(syscall(SYMLINK, &[target, long]), -ENAMETOOLONG);
    assert_eq!(syscall(LINK, &[env.valid_file, long]), -ENAMETOOLONG);
}

/// `removal_name_too_long`.
fn removal_name_too_long(m: &mut User, env: Env) {
    let long = env.name_too_long;
    assert_eq!(syscall(UNLINK, &[long]), -ENAMETOOLONG);
    assert_eq!(syscall(RMDIR, &[long]), -ENAMETOOLONG);

    let slash = m.str("/");
    let slash_path = join(m, PATH_MAX + 16, &[long, slash]);
    assert_eq!(syscall(RMDIR, &[slash_path]), -ENAMETOOLONG);
    assert_eq!(syscall(UNLINK, &[slash_path]), -ENAMETOOLONG);
}

/// `lookup_and_access_name_too_long`.
fn lookup_and_access_name_too_long(m: &mut User, env: Env) {
    let long = env.name_too_long;
    assert_eq!(open(long, O_RDONLY, 0), -ENAMETOOLONG);
    assert_eq!(stat(m, long, 0), -ENAMETOOLONG);
    assert_eq!(stat(m, long, AT_SYMLINK_NOFOLLOW), -ENAMETOOLONG);
    assert_eq!(syscall(ACCESS, &[long, F_OK]), -ENAMETOOLONG);

    assert_eq!(syscall(RENAME, &[long, env.valid_file]), -ENAMETOOLONG);
    assert_eq!(syscall(RENAME, &[env.valid_file, long]), -ENAMETOOLONG);
}

/// `path_variants_and_dirfd_name_too_long`.
fn path_variants_and_dirfd_name_too_long(m: &mut User, env: Env) {
    let long = env.name_too_long;
    let slash = m.str("/");

    let abs_path = join(m, PATH_MAX + 512, &[env.base_dir, slash, long]);
    assert_eq!(open(abs_path, O_CREAT | O_WRONLY, 0o644), -ENAMETOOLONG);
    assert_eq!(syscall(MKDIR, &[abs_path, 0o755]), -ENAMETOOLONG);
    assert_eq!(syscall(UNLINK, &[abs_path]), -ENAMETOOLONG);
    assert_eq!(syscall(RMDIR, &[abs_path]), -ENAMETOOLONG);

    let leaf = m.str("/sub_dir");
    let sub_dir = join(m, PATH_MAX + 64, &[env.base_dir, leaf]);
    remove_dir_if_exists(sub_dir);
    assert_eq!(syscall(MKDIR, &[sub_dir, 0o755]), 0);

    let prefixed_path = join(m, PATH_MAX + 512, &[sub_dir, slash, long]);
    assert_eq!(syscall(UNLINK, &[prefixed_path]), -ENAMETOOLONG);
    assert_eq!(syscall(RMDIR, &[prefixed_path]), -ENAMETOOLONG);

    let dirfd = ok(open(sub_dir, O_RDONLY | O_DIRECTORY, 0));
    assert_eq!(
        syscall(OPENAT, &[dirfd, long, O_CREAT | O_WRONLY, 0o644]),
        -ENAMETOOLONG
    );
    assert_eq!(syscall(MKDIRAT, &[dirfd, long, 0o755]), -ENAMETOOLONG);
    assert_eq!(syscall(UNLINKAT, &[dirfd, long, 0]), -ENAMETOOLONG);
    assert_eq!(
        syscall(UNLINKAT, &[dirfd, long, AT_REMOVEDIR]),
        -ENAMETOOLONG
    );
    assert_eq!(syscall(CLOSE, &[dirfd]), 0);

    assert_eq!(syscall(RMDIR, &[sub_dir]), 0);

    let child = m.str("/child");
    let inter_path = join(m, PATH_MAX + 512, &[env.base_dir, slash, long, child]);
    assert_eq!(open(inter_path, O_RDONLY, 0), -ENAMETOOLONG);
    assert_eq!(syscall(UNLINK, &[inter_path]), -ENAMETOOLONG);
    assert_eq!(syscall(RMDIR, &[inter_path]), -ENAMETOOLONG);

    let large_path = join(m, PATH_MAX + 1024, &[env.base_dir, slash, env.name_large]);
    assert_eq!(open(large_path, O_CREAT | O_WRONLY, 0o644), -ENAMETOOLONG);
    assert_eq!(syscall(UNLINK, &[large_path]), -ENAMETOOLONG);
    assert_eq!(syscall(RMDIR, &[large_path]), -ENAMETOOLONG);
}

/// `boundary_name_max`: a name of exactly `NAME_MAX` characters works.
fn boundary_name_max(m: &mut User, env: Env) {
    let fd = ok(syscall(CREAT, &[env.name_valid, 0o644]));
    assert_eq!(syscall(CLOSE, &[fd]), 0);

    assert_eq!(stat(m, env.name_valid, 0), 0);
    let fd_ro = ok(open(env.name_valid, O_RDONLY, 0));
    assert_eq!(syscall(CLOSE, &[fd_ro]), 0);

    assert_eq!(syscall(RENAME, &[env.name_valid, env.name_valid2]), 0);
    assert_eq!(syscall(UNLINK, &[env.name_valid2]), 0);

    assert_eq!(syscall(MKDIR, &[env.name_valid, 0o755]), 0);
    assert_eq!(stat(m, env.name_valid, 0), 0);
    assert_eq!(syscall(RENAME, &[env.name_valid, env.name_valid2]), 0);
    assert_eq!(syscall(RMDIR, &[env.name_valid2]), 0);
}

/// `setup_cleanup_name_max_env`.
fn cleanup_name_max_env(m: &mut User, env: Env) {
    if env.orig_cwd.load() != 0 {
        assert!(syscall(CHDIR, &[env.orig_cwd.0]) >= 0);
    }
    remove_file_if_exists(env.valid_file);

    let leaf = m.str("/sub_dir");
    let sub_dir = join(m, PATH_MAX + 64, &[env.base_dir, leaf]);
    remove_dir_if_exists(sub_dir);

    remove_dir_if_exists(env.base_dir);
}

pub fn main() {
    let mut m = User::new(0x2_0000);

    let env = prepare_name_max_env(&mut m);
    creation_name_too_long(&mut m, env);
    removal_name_too_long(&mut m, env);
    lookup_and_access_name_too_long(&mut m, env);
    path_variants_and_dirfd_name_too_long(&mut m, env);
    boundary_name_max(&mut m, env);
    cleanup_name_max_env(&mut m, env);

    exit_group(0)
}
