//! Asterinas, `time/itimer/timer_create.c`: a POSIX timer that is created,
//! armed and deleted, whose notification is a signal (`SIGEV_SIGNAL`), a signal
//! to the thread that created it (`SIGEV_THREAD_ID`), or a thread
//! (`SIGEV_THREAD`, which the C library emulates), made with the raw system
//! calls and through the C library; and the arguments that `timer_create`
//! refuses.
#![forbid(unsafe_code)]

use kmiri_user::*;

const TIMER_CREATE: usize = 222;
const TIMER_SETTIME: usize = 223;
const TIMER_DELETE: usize = 226;
const CLOCK_NANOSLEEP: usize = 230;
const RT_SIGPROCMASK: usize = 14;
const RT_SIGTIMEDWAIT: usize = 128;
const GETTID: usize = 186;

const CLOCK_REALTIME: usize = 0;
/// `-1`, as the C passes a `clockid_t`: an `int`, which arrives as `0xffffffff`.
const CLOCK_INVALID: usize = 0xffff_ffff;

const SIGALRM: usize = 14;
/// The C library's `SIGRTMIN`, the lowest real-time signal that it leaves to
/// the program; `strace` writes it `SIGRT_2`, as the two below are its own.
const SIGRTMIN: usize = 34;
/// The signal with which the C library's `SIGEV_THREAD` thread waits: the
/// `SIGCANCEL` that it keeps to itself.
const SIGCANCEL: usize = 32;

const SI_TIMER: i32 = -2;

const SIGEV_SIGNAL: i32 = 0;
const SIGEV_THREAD: i32 = 2;
const SIGEV_THREAD_ID: i32 = 4;

const SIG_SETMASK: usize = 2;
/// Every signal but `SIGSETXID` (33), which the C library needs in each thread.
const ALL_BUT_SIGSETXID: u64 = !(1 << 32);

const SA_SIGINFO: usize = 4;

const EINVAL: isize = 22;
const EFAULT: isize = 14;

const DELAY_NS: i64 = 100 * 1000 * 1000;

/// `struct sigevent`: `sigev_value`, `sigev_signo`, `sigev_notify`, `_sigev_un`.
const SIGEVENT: usize = 64;
const SEV_VALUE: usize = 0;
const SEV_SIGNO: usize = 8;
const SEV_NOTIFY: usize = 12;
const SEV_UN: usize = 16;

/// `struct siginfo_t`: `si_signo`, `si_code`, and `si_value` at 24.
const SIGINFO: usize = 128;
const SI_SIGNO: usize = 0;
const SI_CODE: usize = 8;
const SI_VALUE: usize = 24;

/// The globals of the C program, at addresses that its handler finds.
const GLOBALS: usize = 0x1000_0000;
/// `expected_sig`.
const EXPECTED_SIG: UPtr<i32> = UPtr::new(GLOBALS);
/// `sig_val`.
const SIG_VAL: UPtr<i32> = UPtr::new(GLOBALS + 4);
/// `sig_tid`.
const SIG_TID: UPtr<i32> = UPtr::new(GLOBALS + 8);

/// Which of the two `timer_create`s a case uses: the system call, or the C
/// library's, which emulates `SIGEV_THREAD`.
enum Prefix {
    Raw,
    Glibc,
}

/// A `struct sigevent` in user memory, zero everywhere but `sigev_value` and
/// `sigev_signo`, as the C initializes one.
fn sigevent(m: &mut User, value: i32, signo: i32) -> UPtr<u8> {
    let sev = m.bytes(&[0; SIGEVENT]);
    sev.field::<i32>(SEV_VALUE).store(value);
    sev.field::<i32>(SEV_SIGNO).store(signo);
    sev
}

/// `RAW_timer_create`: the system call itself.
fn raw_timer_create(clockid: usize, sev: Option<UPtr<u8>>, timerid: UPtr<i32>) -> isize {
    syscall(
        TIMER_CREATE,
        &[clockid, sev.map_or(0, |sev| sev.0), timerid.0],
    )
}

/// `GLIBC_timer_create`: the C library's, which passes every `sigevent` to the
/// kernel as it is but `SIGEV_THREAD`, which it emulates.
fn glibc_timer_create(m: &mut User, sev: Option<UPtr<u8>>, timerid: UPtr<i32>) -> isize {
    match sev {
        Some(sev) if sev.field::<i32>(SEV_NOTIFY).load() == SIGEV_THREAD => {
            thread_timer_create(m, sev, timerid)
        }
        _ => raw_timer_create(CLOCK_REALTIME, sev, timerid),
    }
}

/// `timer_create` with `SIGEV_THREAD`, as the C library emulates it: a thread
/// that waits for the timer's signal, and runs the function in a thread of its
/// own when the signal comes; the timer is aimed at the waiting thread.
fn thread_timer_create(m: &mut User, sev: UPtr<u8>, timerid: UPtr<i32>) -> isize {
    // What the function gets, at an address that the timer carries, as the C
    // library passes the address of its own record.
    let value = m.value(sev.field::<i32>(SEV_VALUE).load());
    let set = m.value(1u64 << (SIGCANCEL - 1));
    let mask = m.value(ALL_BUT_SIGSETXID);
    let info = m.room::<u8>(SIGINFO);
    let waiter = spawn(move || {
        // The thread of the C library blocks every signal but the one that
        // `setuid` needs, and takes the timer's signal out of the air.
        syscall(RT_SIGPROCMASK, &[SIG_SETMASK, mask.0, 0, 8]);
        loop {
            if syscall(RT_SIGTIMEDWAIT, &[set.0, info.0, 0, 8]) == SIGCANCEL as isize {
                let value = value.load();
                // The function runs in a thread of its own.
                spawn(move || sig_function(value));
            }
        }
    });

    let gsev = m.bytes(&[0; SIGEVENT]);
    gsev.field::<usize>(SEV_VALUE).store(value.0);
    gsev.field::<i32>(SEV_SIGNO).store(SIGCANCEL as i32);
    gsev.field::<i32>(SEV_NOTIFY).store(SIGEV_THREAD_ID);
    gsev.field::<i32>(SEV_UN).store(waiter.tid as i32);
    raw_timer_create(CLOCK_REALTIME, Some(gsev), timerid)
}

/// `sig_handler`: what the signal carried and the thread that took it, when it
/// is the signal that is expected and comes from a timer.
fn sig_handler(s: Signal) {
    let expected = EXPECTED_SIG.load();
    if s.number != expected
        || s.info.field::<i32>(SI_SIGNO).load() != expected
        || s.info.field::<i32>(SI_CODE).load() != SI_TIMER
    {
        return;
    }
    SIG_VAL.store(
        SIG_VAL
            .load()
            .wrapping_add(s.info.field::<i32>(SI_VALUE).load()),
    );
    SIG_TID.store(SIG_TID.load().wrapping_add(syscall(GETTID, &[]) as i32));
}

/// `sig_function`: the notification adds the value that it gets, and the
/// thread that it runs in.
fn sig_function(val: i32) {
    SIG_VAL.store(SIG_VAL.load().wrapping_add(val));
    SIG_TID.store(SIG_TID.load().wrapping_add(syscall(GETTID, &[]) as i32));
}

/// `FIRE_TIMER`: the timer is created, armed for `DELAY_NS`, waited for four
/// times as long, deleted, and `sig_val` is compared with what the timer
/// carried: the `sival_int` of the `sigevent`, or the number of the timer when
/// the program gave none.
fn fire_timer(m: &mut User, spec: UPtr<[i64; 4]>, prefix: Prefix, sev: Option<UPtr<u8>>) {
    let timerid = m.room::<i32>(1);
    let created = match prefix {
        Prefix::Glibc => glibc_timer_create(m, sev, timerid),
        Prefix::Raw => raw_timer_create(CLOCK_REALTIME, sev, timerid),
    };
    assert_eq!(created, 0);

    SIG_VAL.store(0);
    SIG_TID.store(0);
    assert_eq!(
        syscall(TIMER_SETTIME, &[timerid.load() as usize, 0, spec.0, 0]),
        0
    );

    // `usleep(DELAY_US * 4)`: four times the delay of the timer.
    let wait = m.value([0i64, 4 * DELAY_NS]);
    syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, wait.0, 0]);

    assert_eq!(syscall(TIMER_DELETE, &[timerid.load() as usize]), 0);

    let expected = match sev {
        Some(sev) => sev.field::<i32>(SEV_VALUE).load(),
        None => timerid.load(),
    };
    assert_eq!(SIG_VAL.load(), expected);
}

/// `test_timer_signal`: a `SIGEV_SIGNAL` timer, whose signal the handler takes
/// in the thread that armed the timer, with the value that it carried.
fn test_timer_signal(m: &mut User, spec: UPtr<[i64; 4]>, tid: i32) {
    let sev = sigevent(m, 0xdead, SIGRTMIN as i32);
    sev.field::<i32>(SEV_NOTIFY).store(SIGEV_SIGNAL);

    fire_timer(m, spec, Prefix::Glibc, Some(sev));
    assert_eq!(SIG_TID.load(), tid);

    fire_timer(m, spec, Prefix::Raw, Some(sev));
    assert_eq!(SIG_TID.load(), tid);
}

/// `test_timer_thread_id`: a timer aimed at the thread that armed it, whose
/// signal the handler takes there.
fn test_timer_thread_id(m: &mut User, spec: UPtr<[i64; 4]>, tid: i32) {
    let sev = sigevent(m, 0xdead, SIGRTMIN as i32);
    sev.field::<i32>(SEV_NOTIFY).store(SIGEV_THREAD_ID);
    sev.field::<i32>(SEV_UN).store(tid);

    fire_timer(m, spec, Prefix::Glibc, Some(sev));
    assert_eq!(SIG_TID.load(), tid);

    fire_timer(m, spec, Prefix::Raw, Some(sev));
    assert_eq!(SIG_TID.load(), tid);
}

/// `test_timer_thread`: `SIGEV_THREAD`, which the C library turns into a thread
/// that runs the function in a thread of its own, and which the kernel treats
/// as a signal to the process.
fn test_timer_thread(m: &mut User, spec: UPtr<[i64; 4]>, tid: i32) {
    let sev = sigevent(m, 0, 0);
    sev.field::<i32>(SEV_NOTIFY).store(SIGEV_THREAD);
    sev.field::<usize>(SEV_UN)
        .store(sig_function as *const () as usize);

    fire_timer(m, spec, Prefix::Glibc, Some(sev));
    assert!(SIG_TID.load() != 0 && SIG_TID.load() != tid);

    // The raw system call treats `SIGEV_THREAD` as `SIGEV_SIGNAL`.
    sev.field::<i32>(SEV_SIGNO).store(SIGRTMIN as i32);
    fire_timer(m, spec, Prefix::Raw, Some(sev));
    assert_eq!(SIG_TID.load(), tid);
}

/// `test_timer_null`: without a `sigevent`, the kernel sends `SIGALRM` with the
/// number of the timer, which only the raw system call keeps as it is.
fn test_timer_null(m: &mut User, spec: UPtr<[i64; 4]>, tid: i32) {
    let saved = EXPECTED_SIG.load();
    EXPECTED_SIG.store(SIGALRM as i32);

    fire_timer(m, spec, Prefix::Raw, None);
    assert_eq!(SIG_TID.load(), tid);

    EXPECTED_SIG.store(saved);
}

/// `test_timer_invalid`: the clock, the `sigevent`, its notification and its
/// signal that `timer_create` refuses.
fn test_timer_invalid(m: &mut User) {
    let sev = sigevent(m, 0, SIGRTMIN as i32);
    let timerid = m.room::<i32>(1);

    sev.field::<i32>(SEV_NOTIFY).store(SIGEV_SIGNAL);
    assert_eq!(raw_timer_create(CLOCK_INVALID, Some(sev), timerid), -EINVAL);
    assert_eq!(
        raw_timer_create(CLOCK_REALTIME, Some(sev), UPtr::new(0)),
        -EFAULT
    );

    sev.field::<i32>(SEV_NOTIFY).store(-1);
    assert_eq!(
        raw_timer_create(CLOCK_REALTIME, Some(sev), timerid),
        -EINVAL
    );

    sev.field::<i32>(SEV_NOTIFY).store(SIGEV_THREAD_ID);
    sev.field::<i32>(SEV_UN).store(-1);
    assert_eq!(
        raw_timer_create(CLOCK_REALTIME, Some(sev), timerid),
        -EINVAL
    );

    sev.field::<i32>(SEV_NOTIFY).store(SIGEV_SIGNAL);
    sev.field::<i32>(SEV_SIGNO).store(-1);
    assert_eq!(
        raw_timer_create(CLOCK_REALTIME, Some(sev), timerid),
        -EINVAL
    );

    sev.field::<i32>(SEV_NOTIFY).store(SIGEV_SIGNAL);
    sev.field::<i32>(SEV_SIGNO).store(257);
    assert_eq!(
        raw_timer_create(CLOCK_REALTIME, Some(sev), timerid),
        -EINVAL
    );
}

/// `setup`: the signal that the handler expects, the thread that it must run
/// in, and the handler of `SIGALRM` and `SIGRTMIN`.
fn setup(m: &mut User) -> i32 {
    EXPECTED_SIG.store(SIGRTMIN as i32);
    let tid = ok(syscall(GETTID, &[])) as i32;
    let act = m.room::<[usize; 4]>(1);
    let h = handler(sig_handler);
    assert_eq!(sigaction(SIGALRM, act, h, SA_SIGINFO, 0, 0), 0);
    assert_eq!(sigaction(SIGRTMIN, act, h, SA_SIGINFO, 0, 0), 0);
    tid
}

pub fn main() {
    User::fixed(GLOBALS, 0x1000);
    let mut m = User::new(0x8000);

    let tid = setup(&mut m);

    // `timerspec`: no interval, one expiration after `DELAY_NS`.
    let spec = m.value([0i64, 0, 0, DELAY_NS]);
    test_timer_signal(&mut m, spec, tid);
    test_timer_thread_id(&mut m, spec, tid);
    test_timer_thread(&mut m, spec, tid);
    test_timer_null(&mut m, spec, tid);
    test_timer_invalid(&mut m);
    exit_group(0)
}
