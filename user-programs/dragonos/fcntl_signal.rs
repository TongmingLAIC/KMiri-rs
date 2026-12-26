//! What `fcntl_signal.cc` tests: the signal of asynchronous I/O. `F_GETSIG` is
//! 0 at first and `F_SETSIG` checks its number; a file without `fasync` does
//! not take `O_ASYNC`; a pipe or a unix stream socket sends the chosen signal
//! with the descriptor, the reason and the poll bits in the `siginfo_t`, on new
//! data and on the close of the other end; a duplicate of the descriptor
//! changes the signal, while the registered descriptor stays.
//! From `fcntl_signal.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const WRITE: usize = 1;
const CLOSE: usize = 3;
const IOCTL: usize = 16;
const DUP: usize = 32;
const GETPID: usize = 39;
const SOCKETPAIR: usize = 53;
const FCNTL: usize = 72;
const CLOCK_NANOSLEEP: usize = 230;
const OPENAT: usize = 257;
const PIPE2: usize = 293;

// Errors.
const EINVAL: isize = 22;
const ENOTTY: isize = 25;

// The flags and commands of the calls.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_ASYNC: usize = 0x2000;
const F_GETFL: usize = 3;
const F_SETFL: usize = 4;
const F_SETOWN: usize = 8;
const F_SETSIG: usize = 10;
const F_GETSIG: usize = 11;
const FIOASYNC: usize = 0x5452;
const AF_UNIX: usize = 1;
const SOCK_STREAM: usize = 1;
const SIGUSR1: usize = 10;
const SIGUSR2: usize = 12;
const SA_SIGINFO: usize = 4;
const CLOCK_REALTIME: usize = 0;
const SIGRTMAX: usize = 64;

// `si_code` and the poll bits.
const POLL_IN: i32 = 1;
const POLL_OUT: i32 = 2;
const POLL_HUP: i32 = 6;
const EPOLLIN: i32 = 1;
const EPOLLOUT: i32 = 4;
const EPOLLERR: i32 = 8;
const EPOLLHUP: i32 = 0x10;
const EPOLLRDNORM: i32 = 0x40;
const EPOLLWRNORM: i32 = 0x100;
const EPOLLWRBAND: i32 = 0x200;

// The fields of `siginfo_t`.
const SI_CODE: usize = 8;
const SI_BAND: usize = 16;
const SI_FD: usize = 24;

/// The global variables, which the handler writes.
const GLOBALS: usize = 0x1000_0000;
const SIGNAL_COUNT: UPtr<i32> = UPtr::new(GLOBALS);
const SIGNAL_NUMBER: UPtr<i32> = UPtr::new(GLOBALS + 4);
const SIGNAL_FD: UPtr<i32> = UPtr::new(GLOBALS + 8);
const SIGNAL_CODE: UPtr<i32> = UPtr::new(GLOBALS + 12);
const SIGNAL_BAND: UPtr<i32> = UPtr::new(GLOBALS + 16);

/// `reset_signal_state`.
fn reset_signal_state() {
    SIGNAL_COUNT.atomic_store(0);
    SIGNAL_NUMBER.store(0);
    SIGNAL_FD.store(-1);
    SIGNAL_CODE.store(0);
    SIGNAL_BAND.store(0);
}

/// `fasync_signal_handler`.
fn fasync_signal_handler(signal: Signal) {
    SIGNAL_COUNT.atomic_store(SIGNAL_COUNT.atomic_load() + 1);
    SIGNAL_NUMBER.store(signal.number);
    let info = signal.info;
    if info.0 != 0 {
        SIGNAL_FD.store(info.field::<i32>(SI_FD).load());
        SIGNAL_CODE.store(info.field::<i32>(SI_CODE).load());
        SIGNAL_BAND.store(info.field::<i64>(SI_BAND).load() as i32);
    }
}

/// `install_signal_handler`.
fn install_signal_handler(m: &mut User, signum: usize) {
    let act = m.room::<[usize; 4]>(1);
    let h = handler(fasync_signal_handler);
    assert_eq!(sigaction(signum, act, h, SA_SIGINFO, 0, 0), 0);
}

/// `wait_for_signal`.
fn wait_for_signal(m: &mut User) -> bool {
    // `usleep(10 * 1000)`: seconds and nanoseconds.
    let time = m.value([0i64, 10 * 1000 * 1000]);
    for _ in 0..100 {
        if SIGNAL_COUNT.atomic_load() > 0 {
            return true;
        }
        syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, time.0, 0]);
    }
    false
}

fn pipe(fds: UPtr<[i32; 2]>) -> [usize; 2] {
    fds.store([-1, -1]);
    assert_eq!(syscall(PIPE2, &[fds.0, 0]), 0);
    fds.load().map(|fd| fd as usize)
}

fn fcntl(fd: usize, command: usize, arg: usize) -> isize {
    syscall(FCNTL, &[fd, command, arg])
}

fn close(fd: usize) -> isize {
    syscall(CLOSE, &[fd])
}

/// Makes this process the owner of `fd`, with `signum` as its signal, and
/// turns asynchronous I/O on.
fn enable_async(fd: usize, signum: usize) {
    let me = syscall(GETPID, &[]) as usize;
    assert_eq!(fcntl(fd, F_SETOWN, me), 0);
    assert_eq!(fcntl(fd, F_SETSIG, signum), 0);
    let flags = syscall(FCNTL, &[fd, F_GETFL]);
    assert!(flags >= 0);
    assert_eq!(fcntl(fd, F_SETFL, flags as usize | O_ASYNC), 0);
}

/// What the handler saw of the last signal.
fn expect_signal(signum: usize, fd: usize, code: i32, band: i32) {
    assert_eq!(SIGNAL_NUMBER.load(), signum as i32);
    assert_eq!(SIGNAL_FD.load(), fd as i32);
    assert_eq!(SIGNAL_CODE.load(), code);
    assert_eq!(SIGNAL_BAND.load(), band);
}

/// `FcntlSignal.GetSigDefaultsToZero`.
fn get_sig_defaults_to_zero(m: &mut User) {
    let [read_end, write_end] = pipe(m.room(1));

    assert_eq!(syscall(FCNTL, &[read_end, F_GETSIG]), 0);

    close(read_end);
    close(write_end);
}

/// `FcntlSignal.UnsupportedFasyncDoesNotCommitFlag`.
fn unsupported_fasync_does_not_commit_flag(m: &mut User) {
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, m.str("/dev/null"), O_RDONLY]);
    assert!(fd >= 0);
    let fd = fd as usize;

    let before = syscall(FCNTL, &[fd, F_GETFL]);
    assert!(before >= 0);
    assert_eq!(fcntl(fd, F_SETFL, before as usize | O_ASYNC), 0);

    let after = syscall(FCNTL, &[fd, F_GETFL]);
    assert!(after >= 0);
    assert_eq!(after as usize & O_ASYNC, 0);

    let enabled = m.value(1i32);
    assert_eq!(syscall(IOCTL, &[fd, FIOASYNC, enabled.0]), -ENOTTY);

    close(fd);
}

/// `FcntlSignal.SetSigRoundTripAndValidation`.
fn set_sig_round_trip_and_validation(m: &mut User) {
    let [read_end, write_end] = pipe(m.room(1));

    assert_eq!(fcntl(read_end, F_SETSIG, SIGUSR1), 0);
    assert_eq!(syscall(FCNTL, &[read_end, F_GETSIG]), SIGUSR1 as isize);

    assert_eq!(fcntl(read_end, F_SETSIG, SIGRTMAX + 1), -EINVAL);
    assert_eq!(syscall(FCNTL, &[read_end, F_GETSIG]), SIGUSR1 as isize);

    assert_eq!(fcntl(read_end, F_SETSIG, 0), 0);
    assert_eq!(syscall(FCNTL, &[read_end, F_GETSIG]), 0);

    close(read_end);
    close(write_end);
}

/// `FcntlSignal.CustomSignalDeliveredForPipeAsyncIo`.
fn custom_signal_delivered_for_pipe_async_io(m: &mut User) {
    let [read_end, write_end] = pipe(m.room(1));

    install_signal_handler(m, SIGUSR1);
    reset_signal_state();

    enable_async(read_end, SIGUSR1);

    let x = m.bytes(b"x");
    assert_eq!(syscall(WRITE, &[write_end, x.0, 1]), 1);
    assert!(wait_for_signal(m));

    expect_signal(SIGUSR1, read_end, POLL_IN, EPOLLIN | EPOLLRDNORM);

    close(read_end);
    close(write_end);
}

/// `FcntlSignal.PipeCloseReportsLinuxBands`.
fn pipe_close_reports_linux_bands(m: &mut User) {
    let fds = m.room(1);
    let [read_end, write_end] = pipe(fds);

    install_signal_handler(m, SIGUSR1);
    reset_signal_state();

    enable_async(read_end, SIGUSR1);

    assert_eq!(close(write_end), 0);
    assert!(wait_for_signal(m));

    expect_signal(SIGUSR1, read_end, POLL_IN, EPOLLIN | EPOLLRDNORM);

    assert_eq!(close(read_end), 0);

    let [read_end, write_end] = pipe(fds);
    reset_signal_state();

    enable_async(write_end, SIGUSR1);

    assert_eq!(close(read_end), 0);
    assert!(wait_for_signal(m));

    expect_signal(
        SIGUSR1,
        write_end,
        POLL_OUT,
        EPOLLOUT | EPOLLWRNORM | EPOLLWRBAND,
    );

    close(write_end);
}

/// `FcntlSignal.UnixStreamPeerCloseReportsPollHup`.
fn unix_stream_peer_close_reports_poll_hup(m: &mut User) {
    let fds = m.value([-1i32, -1]);
    assert_eq!(syscall(SOCKETPAIR, &[AF_UNIX, SOCK_STREAM, 0, fds.0]), 0);
    let [end, peer] = fds.load().map(|fd| fd as usize);

    install_signal_handler(m, SIGUSR1);
    reset_signal_state();

    enable_async(end, SIGUSR1);

    assert_eq!(close(peer), 0);
    assert!(wait_for_signal(m));

    expect_signal(SIGUSR1, end, POLL_HUP, EPOLLHUP | EPOLLERR);

    close(end);
}

/// `FcntlSignal.DupKeepsRegisteredFdForSiginfo`.
fn dup_keeps_registered_fd_for_siginfo(m: &mut User) {
    let [read_end, write_end] = pipe(m.room(1));

    let dup_fd = syscall(DUP, &[read_end]);
    assert!(dup_fd >= 0);
    let dup_fd = dup_fd as usize;

    install_signal_handler(m, SIGUSR2);
    reset_signal_state();

    enable_async(read_end, SIGUSR1);

    assert_eq!(fcntl(dup_fd, F_SETSIG, SIGUSR2), 0);
    let x = m.bytes(b"x");
    assert_eq!(syscall(WRITE, &[write_end, x.0, 1]), 1);
    assert!(wait_for_signal(m));

    expect_signal(SIGUSR2, read_end, POLL_IN, EPOLLIN | EPOLLRDNORM);

    close(dup_fd);
    close(read_end);
    close(write_end);
}

pub fn main() {
    User::fixed(GLOBALS, 0x1000);
    SIGNAL_FD.store(-1);
    let mut m = User::new(0x8000);
    get_sig_defaults_to_zero(&mut m);
    unsupported_fasync_does_not_commit_flag(&mut m);
    set_sig_round_trip_and_validation(&mut m);
    custom_signal_delivered_for_pipe_async_io(&mut m);
    pipe_close_reports_linux_bands(&mut m);
    unix_stream_peer_close_reports_poll_hup(&mut m);
    dup_keeps_registered_fd_for_siginfo(&mut m);
    exit_group(0)
}
