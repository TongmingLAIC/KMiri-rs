//! Signal handlers: one for a signal that the process sends itself, and one for
//! a signal of its child, which interrupts a `read` that the kernel then starts
//! again (`SA_RESTART`). Then a child that waits on a futex in shared memory.
#![forbid(unsafe_code)]

use kmiri_user::*;

const READ: usize = 0;
const WRITE: usize = 1;
const NANOSLEEP: usize = 35;
const GETPID: usize = 39;
const WAIT4: usize = 61;
const KILL: usize = 62;
const FUTEX: usize = 202;
const PIPE2: usize = 293;

const SIGUSR1: usize = 10;
const SIGUSR2: usize = 12;
/// `SA_SIGINFO | SA_RESTART`
const FLAGS: usize = 0x1000_0004;
const FUTEX_WAIT: usize = 0;
const FUTEX_WAKE: usize = 1;
const EAGAIN: isize = 11;

const GLOBALS: usize = 0x1000_0000;
/// By signal: how often its handler ran, and who had sent it.
const COUNT: UPtr<u32> = UPtr::new(GLOBALS);
const SENDER: UPtr<i32> = UPtr::new(GLOBALS + 0x100);

fn on_signal(s: Signal) {
    let n = s.number as usize;
    assert_eq!(s.info.field::<i32>(0).load(), s.number);
    SENDER.at(n).store(s.info.field::<i32>(16).load());
    COUNT.at(n).store(COUNT.at(n).load() + 1);
}

fn sleep(time: UPtr<[i64; 2]>) {
    assert_eq!(syscall(NANOSLEEP, &[time.0, 0]), 0);
}

pub fn main() {
    User::fixed(GLOBALS, 0x1000);
    let mut m = User::new(0x1000);
    let act = m.room::<[usize; 4]>(1);
    for signal in [SIGUSR1, SIGUSR2] {
        assert_eq!(sigaction(signal, act, handler(on_signal), FLAGS, 0, 0), 0);
    }
    let me = syscall(GETPID, &[]);
    assert_eq!(syscall(KILL, &[me as usize, SIGUSR1]), 0);
    assert_eq!(
        (COUNT.at(SIGUSR1).load(), SENDER.at(SIGUSR1).load()),
        (1, me as i32)
    );

    let fds = m.room::<i32>(2);
    assert_eq!(syscall(PIPE2, &[fds.0, 0]), 0);
    let [reader, writer] = [fds.load(), fds.at(1).load()].map(|fd| ok(fd as isize));
    let status = m.value(-1i32);
    let byte = m.value(b'z');
    // Long enough for the parent to wait in its `read`.
    let pause = m.value([0i64, 20_000_000]);
    let child = fork(move || {
        sleep(pause);
        assert_eq!(syscall(KILL, &[me as usize, SIGUSR2]), 0);
        assert_eq!(syscall(WRITE, &[writer, byte.0, 1]), 1);
        0
    });
    assert!(child > 0);
    let got = m.value(0u8);
    assert_eq!(syscall(READ, &[reader, got.0, 1]), 1);
    assert_eq!(got.load(), b'z');
    assert_eq!(
        (COUNT.at(SIGUSR2).load(), SENDER.at(SIGUSR2).load()),
        (1, child as i32)
    );
    assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
    assert_eq!(status.load(), 0);

    // MAP_SHARED | MAP_ANONYMOUS
    let shared = UPtr::<u32>::new(ok(syscall(9, &[0, 0x1000, 3, 0x21, usize::MAX, 0])));
    shared.store(0);
    let waiter = fork(move || loop {
        match syscall(FUTEX, &[shared.0, FUTEX_WAIT, 0, 0, 0, 0]) {
            0 => return 5,
            e => assert_eq!(e, -EAGAIN),
        }
    });
    assert!(waiter > 0);
    let nap = m.value([0i64, 1_000_000]);
    while syscall(FUTEX, &[shared.0, FUTEX_WAKE, 1, 0, 0, 0]) != 1 {
        sleep(nap);
    }
    assert_eq!(syscall(WAIT4, &[waiter as usize, status.0, 0, 0]), waiter);
    assert_eq!(status.load(), 5 << 8);
    exit_group(0)
}
