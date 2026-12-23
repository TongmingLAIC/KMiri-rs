//! Asterinas, `security/namespace/unshare.c`: the flags that `unshare` refuses,
//! the three that fail while the process has a second thread and succeed once it
//! is gone, and `CLONE_FILES` and `CLONE_FS`, which take effect in the calling
//! thread alone.
#![forbid(unsafe_code)]

use kmiri_user::*;

const UNSHARE: usize = 272;
const FSTAT: usize = 5;
const CLOSE: usize = 3;
const OPENAT: usize = 257;
const UNLINK: usize = 87;
const GETCWD: usize = 79;
const CHDIR: usize = 80;
const CLOCK_NANOSLEEP: usize = 230;

const AT_FDCWD: isize = -100;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_TRUNC: usize = 0x200;
const FILE_MODE: usize = 0o644;
const CLOCK_REALTIME: usize = 0;
const STDIN: usize = 0;
const STDOUT: usize = 1;
const STDERR: usize = 2;

const EINVAL: isize = 22;

// The flags that `clone` accepts and `unshare` does not.
const CLONE_CHILD_CLEARTID: usize = 0x0020_0000;
const CLONE_CHILD_SETTID: usize = 0x0100_0000;
const CLONE_DETACHED: usize = 0x0040_0000;
const CLONE_IO: usize = 0x8000_0000;
const CLONE_PARENT: usize = 0x0000_8000;
const CLONE_PARENT_SETTID: usize = 0x0010_0000;
const CLONE_PIDFD: usize = 0x0000_1000;
const CLONE_PTRACE: usize = 0x0000_2000;
const CLONE_SETTLS: usize = 0x0008_0000;
const CLONE_UNTRACED: usize = 0x0080_0000;
const CLONE_VFORK: usize = 0x0000_4000;

// The flags that `unshare` does accept.
const CLONE_VM: usize = 0x0000_0100;
const CLONE_FS: usize = 0x0000_0200;
const CLONE_FILES: usize = 0x0000_0400;
const CLONE_SIGHAND: usize = 0x0000_0800;
const CLONE_THREAD: usize = 0x0001_0000;

const STAT_SIZE: usize = 144;
const ST_INO: usize = 8;

const CWD_BUF_SIZE: usize = 1024;
const THREAD_CWD: &str = "/tmp";

/// `st_ino` of the `struct stat` at `at`.
fn st_ino(at: UPtr<u8>) -> u64 {
    at.field::<u64>(ST_INO).load()
}

/// Whether the C string at `at` is `s`.
fn is_string(at: UPtr<u8>, s: &[u8]) -> bool {
    at.holds(s) && at.at(s.len()).load() == 0
}

/// `strcmp(a, b) == 0` for two C strings in user memory.
fn same_string(a: UPtr<u8>, b: UPtr<u8>) -> bool {
    let mut i = 0;
    loop {
        let byte = a.at(i).load();
        if byte != b.at(i).load() {
            return false;
        }
        if byte == 0 {
            return true;
        }
        i += 1;
    }
}

/// `test_invalid_flags`: the flags that only `clone` accepts.
fn invalid_flags() {
    assert_eq!(syscall(UNSHARE, &[CLONE_CHILD_CLEARTID]), -EINVAL);
    assert_eq!(syscall(UNSHARE, &[CLONE_CHILD_SETTID]), -EINVAL);
    assert_eq!(syscall(UNSHARE, &[CLONE_DETACHED]), -EINVAL);
    assert_eq!(syscall(UNSHARE, &[CLONE_IO]), -EINVAL);
    assert_eq!(syscall(UNSHARE, &[CLONE_PARENT]), -EINVAL);
    assert_eq!(syscall(UNSHARE, &[CLONE_PARENT_SETTID]), -EINVAL);
    assert_eq!(syscall(UNSHARE, &[CLONE_PIDFD]), -EINVAL);
    assert_eq!(syscall(UNSHARE, &[CLONE_PTRACE]), -EINVAL);
    assert_eq!(syscall(UNSHARE, &[CLONE_SETTLS]), -EINVAL);
    assert_eq!(syscall(UNSHARE, &[CLONE_UNTRACED]), -EINVAL);
    assert_eq!(syscall(UNSHARE, &[CLONE_VFORK]), -EINVAL);
}

/// `sleep_1s_thread`: the thread sleeps for a second, so that the process has
/// two threads while the parent tries to unshare what it shares with it. What is
/// left of the second goes to `spec`, as the C library's `sleep` has it.
fn sleep_1s(spec: UPtr<[i64; 2]>) {
    syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, spec.0, spec.0]);
}

/// `test_single_thread_flags`: what is shared with a thread cannot be unshared
/// while the thread lives, and can be once it is gone.
fn single_thread_flags(m: &mut User) {
    assert_eq!(
        syscall(UNSHARE, &[CLONE_VM | CLONE_SIGHAND | CLONE_THREAD]),
        0
    );

    let spec = m.value([1i64, 0i64]);
    let sleeper = spawn(move || sleep_1s(spec));

    assert_eq!(syscall(UNSHARE, &[CLONE_VM]), -EINVAL);
    assert_eq!(syscall(UNSHARE, &[CLONE_SIGHAND]), -EINVAL);
    assert_eq!(syscall(UNSHARE, &[CLONE_THREAD]), -EINVAL);

    sleeper.join();

    assert_eq!(syscall(UNSHARE, &[CLONE_VM]), 0);
    assert_eq!(syscall(UNSHARE, &[CLONE_SIGHAND]), 0);
    assert_eq!(syscall(UNSHARE, &[CLONE_THREAD]), 0);
}

/// `unshare_files_thread`: the thread's own descriptor table, in which the file
/// is closed; the parent keeps its descriptor.
fn unshare_files_thread(fd: usize) {
    assert_eq!(syscall(UNSHARE, &[CLONE_FILES]), 0);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
}

/// `test_unshare_files`: `CLONE_FILES` copies the descriptor table, so the
/// standard descriptors keep their inodes and a descriptor that the thread
/// closes stays open in the parent.
fn unshare_files(m: &mut User) {
    let old_stdin = m.room::<u8>(STAT_SIZE);
    let old_stdout = m.room::<u8>(STAT_SIZE);
    let old_stderr = m.room::<u8>(STAT_SIZE);
    let new_stdin = m.room::<u8>(STAT_SIZE);
    let new_stdout = m.room::<u8>(STAT_SIZE);
    let new_stderr = m.room::<u8>(STAT_SIZE);

    assert_eq!(syscall(FSTAT, &[STDIN, old_stdin.0]), 0);
    assert_eq!(syscall(FSTAT, &[STDOUT, old_stdout.0]), 0);
    assert_eq!(syscall(FSTAT, &[STDERR, old_stderr.0]), 0);

    assert_eq!(syscall(UNSHARE, &[CLONE_FILES]), 0);

    assert_eq!(syscall(FSTAT, &[STDIN, new_stdin.0]), 0);
    assert_eq!(st_ino(old_stdin), st_ino(new_stdin));
    assert_eq!(syscall(FSTAT, &[STDOUT, new_stdout.0]), 0);
    assert_eq!(st_ino(old_stdout), st_ino(new_stdout));
    assert_eq!(syscall(FSTAT, &[STDERR, new_stderr.0]), 0);
    assert_eq!(st_ino(old_stderr), st_ino(new_stderr));

    let path = m.str("/tmp/unshare_files_test.txt");
    let fd = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            path,
            O_CREAT | O_RDWR | O_TRUNC,
            FILE_MODE,
        ],
    ));
    let stat1 = m.room::<u8>(STAT_SIZE);
    assert_eq!(syscall(FSTAT, &[fd, stat1.0]), 0);

    let thread = spawn(move || unshare_files_thread(fd));
    thread.join();

    let stat2 = m.room::<u8>(STAT_SIZE);
    assert_eq!(syscall(FSTAT, &[fd, stat2.0]), 0);
    assert_eq!(st_ino(stat1), st_ino(stat2));
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    assert_eq!(syscall(UNLINK, &[path]), 0);
}

/// `unshare_fs_thread`: the thread's own `fs`, in which it changes directory;
/// the parent keeps its own.
fn unshare_fs_thread(cwd: UPtr<u8>, dir: usize) {
    assert_eq!(syscall(UNSHARE, &[CLONE_FS]), 0);
    assert_eq!(syscall(CHDIR, &[dir]), 0);
    assert!(syscall(GETCWD, &[cwd.0, CWD_BUF_SIZE]) >= 0);
}

/// `test_unshare_fs`: `CLONE_FS` copies the root and the working directory, so
/// the thread moves to `/tmp` and the parent's directory does not change.
fn unshare_fs(m: &mut User) {
    let cwd_buf1 = m.room::<u8>(CWD_BUF_SIZE);
    let cwd_buf2 = m.room::<u8>(CWD_BUF_SIZE);

    assert!(syscall(GETCWD, &[cwd_buf1.0, CWD_BUF_SIZE]) >= 0);
    assert!(!is_string(cwd_buf1, THREAD_CWD.as_bytes()));

    let dir = m.str(THREAD_CWD);
    let thread = spawn(move || unshare_fs_thread(cwd_buf2, dir));
    thread.join();

    assert!(is_string(cwd_buf2, THREAD_CWD.as_bytes()));

    assert!(syscall(GETCWD, &[cwd_buf2.0, CWD_BUF_SIZE]) >= 0);
    assert!(same_string(cwd_buf1, cwd_buf2));
}

pub fn main() {
    let mut m = User::new(0x8000);

    invalid_flags();
    single_thread_flags(&mut m);
    unshare_files(&mut m);
    unshare_fs(&mut m);

    exit_group(0)
}
