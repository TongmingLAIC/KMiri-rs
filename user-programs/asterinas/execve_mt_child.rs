//! Asterinas, `process/execve/execve_mt_child.c`: the program that
//! `execve_mt_parent` execs from a process with several threads. It is the
//! process of its caller, with its first thread alone, and without the
//! descriptor that was to be closed.
#![forbid(unsafe_code)]

use kmiri_user::*;

const READ: usize = 0;
const CLOSE: usize = 3;
const ACCESS: usize = 21;
const GETPID: usize = 39;
const UNLINK: usize = 87;
const GETTID: usize = 186;
const OPENAT: usize = 257;

const AT_FDCWD: isize = -100;
const F_OK: usize = 0;
const ENOENT: isize = 2;
const EBADF: isize = 9;

/// `fopen(path, "r")`, one `read` of the file, and `fclose`; how much it read.
fn read_file(m: &mut User, path: &str, buffer: &mut [u8]) -> usize {
    let file = ok(syscall(OPENAT, &[AT_FDCWD as usize, m.str(path), 0]));
    let text = m.room::<u8>(buffer.len());
    let count = ok(syscall(READ, &[file, text.0, buffer.len()]));
    assert_eq!(syscall(CLOSE, &[file]), 0);
    text.get(&mut buffer[..count]);
    count
}

/// The number at the start of `text`, and what follows it.
fn number(text: &[u8]) -> (isize, &[u8]) {
    let digits = text.iter().take_while(|c| c.is_ascii_digit()).count();
    assert!(digits > 0);
    let value = text[..digits]
        .iter()
        .fold(0, |n, c| n * 10 + (c - b'0') as isize);
    (value, &text[digits..])
}

/// `fscanf(stat, "%d (execve_mt_child) %n", ..)`: the number in the file.
fn stat_of(m: &mut User, path: &str) -> isize {
    let mut buffer = [0; 1024];
    let count = read_file(m, path, &mut buffer);
    let (id, rest) = number(&buffer[..count]);
    assert!(rest.starts_with(b" (execve_mt_child) "));
    id
}

pub fn main() {
    let mut m = User::new(0x4000);
    let mut buffer = [0; 1024];
    let count = read_file(&mut m, "/tmp/exec_test.stat", &mut buffer);
    let (pid, rest) = number(&buffer[..count]);
    let (exit_code, rest) = number(&rest[1..]);
    let (pipefd, _) = number(&rest[1..]);
    assert_eq!(syscall(UNLINK, &[m.str("/tmp/exec_test.stat")]), 0);

    assert_eq!(syscall(GETPID, &[]), pid);
    assert_eq!(syscall(GETTID, &[]), pid);

    if pipefd != 0 {
        assert_eq!(
            syscall(ACCESS, &[m.str("/proc/self/fd/100"), F_OK]),
            -ENOENT
        );
        assert_eq!(
            syscall(ACCESS, &[m.str("/proc/thread-self/fd/100"), F_OK]),
            -ENOENT
        );
        assert_eq!(syscall(CLOSE, &[pipefd as usize]), -EBADF);
    }

    let id = stat_of(&mut m, "/proc/self/stat");
    assert_eq!(syscall(GETPID, &[]), id);
    let id = stat_of(&mut m, "/proc/thread-self/stat");
    assert_eq!(syscall(GETTID, &[]), id);

    exit_group(exit_code as usize)
}
