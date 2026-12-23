//! A thread that shares the memory and the files of its process: it sends what
//! the first thread wrote through a pipe, and exits; the first one waits for
//! that on the futex at which the kernel stores 0 then.
#![forbid(unsafe_code)]

use kmiri_user::*;

const READ: usize = 0;
const WRITE: usize = 1;
const GETTID: usize = 186;
const PIPE2: usize = 293;

pub fn main() {
    let mut m = User::new(0x1000);
    let word = m.bytes(b"ping");
    let fds = m.room::<i32>(2);
    assert_eq!(syscall(PIPE2, &[fds.0, 0]), 0);
    let [reader, writer] = [fds.load(), fds.at(1).load()].map(|fd| ok(fd as isize));

    let own = m.value(0u32);
    let thread = spawn(move || {
        own.store(syscall(GETTID, &[]) as u32);
        assert_eq!(syscall(WRITE, &[writer, word.0, 4]), 4);
    });
    let got = m.room::<u8>(4);
    assert_eq!(syscall(READ, &[reader, got.0, 4]), 4);
    assert!(got.holds(b"ping"));
    thread.join();
    assert_eq!(own.load() as usize, thread.tid);
    exit_group(0)
}
