//! Two processes on each of two CPUs go into the kernel and back at the same
//! time: whether a CPU is in user mode must be known for each CPU.
#![forbid(unsafe_code)]

use kmiri_user::*;

const READ: usize = 0;
const WRITE: usize = 1;
const GETPID: usize = 39;
const WAIT4: usize = 61;
const SCHED_SETAFFINITY: usize = 203;
const PIPE2: usize = 293;

fn pipe(m: &mut User) -> [usize; 2] {
    let fds = m.room::<i32>(2);
    assert_eq!(syscall(PIPE2, &[fds.0, 0]), 0);
    [fds.load(), fds.at(1).load()].map(|fd| ok(fd as isize))
}

pub fn main() {
    let mut m = User::new(0x1000);
    let byte = m.value(0u8);
    let [ready, tell_ready] = pipe(&mut m);
    let [go, tell_go] = pipe(&mut m);
    // The mask of one CPU.
    let cpus = [1u64, 2].map(|mask| m.value(mask));
    let pin = move |cpu: usize| assert_eq!(syscall(SCHED_SETAFFINITY, &[0, 8, cpus[cpu].0]), 0);
    let work = move || {
        assert_eq!(syscall(READ, &[go, byte.0, 1]), 1);
        for _ in 0..10 {
            assert!(syscall(GETPID, &[]) > 0);
        }
        0
    };

    pin(0);
    let mut children = [0; 4];
    for child in &mut children[..2] {
        *child = fork(move || {
            pin(1);
            assert_eq!(syscall(WRITE, &[tell_ready, byte.0, 1]), 1);
            work()
        });
        assert!(*child > 0);
        assert_eq!(syscall(READ, &[ready, byte.0, 1]), 1);
    }
    for child in &mut children[2..] {
        *child = fork(work);
        assert!(*child > 0);
    }
    let all = m.bytes(&[0; 4]);
    assert_eq!(syscall(WRITE, &[tell_go, all.0, 4]), 4);
    let status = m.room::<i32>(1);
    for child in [children[2], children[3], children[0], children[1]] {
        status.store(-1);
        assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
        assert_eq!(status.load(), 0);
    }
    power_off()
}
