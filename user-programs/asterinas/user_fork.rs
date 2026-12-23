//! A process that forks: the child writes to its copy of the parent's memory,
//! sends the bytes through a pipe and exits with 3; the parent's own memory
//! does not change.
#![forbid(unsafe_code)]

use kmiri_user::*;

const READ: usize = 0;
const WRITE: usize = 1;
const WAIT4: usize = 61;
const GETPPID: usize = 110;
const PIPE2: usize = 293;

pub fn main() {
    let mut m = User::new(0x1000);
    let word = m.bytes(b"empty");
    let fds = m.room::<i32>(2);
    assert_eq!(syscall(PIPE2, &[fds.0, 0]), 0);
    let [reader, writer] = [fds.load(), fds.at(1).load()].map(|fd| ok(fd as isize));

    let parent = syscall(39, &[]);
    let child = fork(move || {
        word.put(b"child");
        assert_eq!(syscall(WRITE, &[writer, word.0, 5]), 5);
        assert_eq!(syscall(GETPPID, &[]), parent);
        3
    });
    assert!(child > 0);

    let got = m.room::<u8>(5);
    assert_eq!(syscall(READ, &[reader, got.0, 5]), 5);
    assert!(got.holds(b"child"));
    assert!(word.holds(b"empty"));
    let status = m.value(-1i32);
    assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
    assert_eq!(status.load(), 3 << 8);
    exit_group(0)
}
