//! Asterinas, `memory/mmap/mmap_and_fork.c`: what a fork does with an
//! anonymous mapping that the child writes through. With `MAP_SHARED` the
//! parent sees the child's value, whether or not it had touched the page
//! before the fork; with `MAP_PRIVATE` it keeps its own value, and the page
//! that it had not touched is still zero. From `mmap_and_fork.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

const MMAP: usize = 9;
const MUNMAP: usize = 11;
const WAIT4: usize = 61;

const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_SHARED: usize = 1;
const MAP_PRIVATE: usize = 2;
const MAP_ANONYMOUS: usize = 0x20;

/// The `int` that the test writes lies at this index of the mapping: past the
/// four bytes that `mmap` asks for, but on the page that it gets.
const OFFSET: usize = 2;

/// `do_test`: map one `int` anonymously, store `init_value` at `OFFSET` if it
/// is not zero, let a child store `new_value` there, wait for it, and check
/// that the parent reads `expected_value`.
fn do_test(
    m: &mut User,
    out: UPtr<u8>,
    shared_flag: usize,
    init_value: i32,
    new_value: i32,
    expected_value: i32,
) {
    let mapping = ok(syscall(
        MMAP,
        &[
            0,
            4,
            PROT_READ | PROT_WRITE,
            shared_flag | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    let shared_memory = UPtr::<i32>::new(mapping).at(OFFSET);

    if init_value != 0 {
        shared_memory.store(init_value);
    }

    let pid = fork_tid(m.room(1), move || {
        shared_memory.store(new_value);
        print(
            out,
            format_args!(
                "Child process: Value in shared memory: {}\n",
                shared_memory.load()
            ),
        );
        0
    });
    assert!(pid >= 0);

    let child_status = m.value(-1i32);
    assert!(syscall(WAIT4, &[usize::MAX, child_status.0, 0, 0]) >= 0);
    assert_eq!(child_status.load(), 0);

    print(
        out,
        format_args!(
            "Parent process: Value in shared memory: {}\n",
            shared_memory.load()
        ),
    );
    assert_eq!(shared_memory.load(), expected_value);
    assert_eq!(syscall(MUNMAP, &[mapping, 4]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let out = m.room::<u8>(64);
    print(out, "Fork non-accessed shared region\n");
    do_test(&mut m, out, MAP_SHARED, 0, 123, 123);
    print(out, "Fork accessed shared region\n");
    do_test(&mut m, out, MAP_SHARED, 1, 123, 123);
    print(out, "Fork non-accessed private region\n");
    do_test(&mut m, out, MAP_PRIVATE, 0, 123, 0);
    print(out, "Fork accessed private region\n");
    do_test(&mut m, out, MAP_PRIVATE, 1, 123, 1);
    exit_group(0)
}
