//! Asterinas, `process/ptrace/set_options.c`: a tracer sets the options of its
//! tracee. `PTRACE_O_EXITKILL` makes the tracee die with `SIGKILL` when the
//! tracer that set it exits; an option that the kernel does not know fails with
//! `EINVAL`, and the options of a process that is not traced, or that is not
//! stopped, fail with `ESRCH`. `PTRACE_O_TRACEEXEC` and `PTRACE_O_TRACEEXIT`
//! stop the tracee at its `execve` and at its exit: the event is in the status
//! that `waitpid` reports and in the `siginfo_t` that `PTRACE_GETSIGINFO`
//! gives, and `PTRACE_GETEVENTMSG` gives the pid of the exec'd process and the
//! exit status of the exiting one.
//! From `process/ptrace/set_options.c`, whose tests of the clone-family events
//! are left out: the C does not compile them for Asterinas.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const PIPE2: usize = 293;
const PAUSE: usize = 34;
const GETPID: usize = 39;
const EXECVE: usize = 59;
const WAIT4: usize = 61;
const KILL: usize = 62;
const PTRACE: usize = 101;
const GETUID: usize = 102;
const PRCTL: usize = 157;
const GETTID: usize = 186;
const TGKILL: usize = 234;
const OPENAT: usize = 257;

/// The requests of `ptrace`.
const PTRACE_TRACEME: usize = 0;
const PTRACE_CONT: usize = 7;
const PTRACE_GETREGS: usize = 12;
const PTRACE_SETOPTIONS: usize = 0x4200;
const PTRACE_GETEVENTMSG: usize = 0x4201;
const PTRACE_GETSIGINFO: usize = 0x4202;

/// The options that the test sets.
const PTRACE_O_TRACEEXEC: usize = 0x10;
const PTRACE_O_TRACEEXIT: usize = 0x40;
const PTRACE_O_EXITKILL: usize = 0x10_0000;

/// The events that those options stop at.
const PTRACE_EVENT_EXEC: usize = 4;
const PTRACE_EVENT_EXIT: usize = 6;

/// The signals.
const SIGTRAP: usize = 5;
const SIGKILL: usize = 9;
const SIGSTOP: usize = 19;

const ESRCH: isize = 3;
const EINVAL: isize = 22;

/// `PR_SET_CHILD_SUBREAPER`: the children of a child that exits become the
/// children of the process that sets it.
const PR_SET_CHILD_SUBREAPER: usize = 36;

/// `YAMA_SCOPE_NO_ATTACH`: the scope at which the test is skipped.
const YAMA_SCOPE_NO_ATTACH: usize = 3;

/// The flags of `waitpid`.
const WNOHANG: usize = 1;
const WUNTRACED: usize = 2;

const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;

/// The offsets of the fields of `siginfo_t` that the test reads.
const SI_SIGNO: usize = 0;
const SI_CODE: usize = 8;
const SI_PID: usize = 16;
const SI_UID: usize = 20;

/// `WIFEXITED(status)`.
fn wifexited(status: i32) -> bool {
    status & 0x7f == 0
}

/// `WEXITSTATUS(status)`.
fn wexitstatus(status: i32) -> i32 {
    (status >> 8) & 0xff
}

/// `WIFSIGNALED(status)`.
fn wifsignaled(status: i32) -> bool {
    !matches!(status & 0x7f, 0 | 0x7f)
}

/// `WTERMSIG(status)`.
fn wtermsig(status: i32) -> i32 {
    status & 0x7f
}

/// `WIFSTOPPED(status)`.
fn wifstopped(status: i32) -> bool {
    status & 0xff == 0x7f
}

/// `WSTOPSIG(status)`.
fn wstopsig(status: i32) -> i32 {
    (status >> 8) & 0xff
}

/// `read_yama_scope()`: what `/proc/sys/kernel/yama/ptrace_scope` says, as
/// `atoi` reads it from the text.
fn read_yama_scope(m: &mut User) -> usize {
    let path = m.str("/proc/sys/kernel/yama/ptrace_scope");
    let fd = ok(syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY]));
    // `char buf[32]`: `read` may fill all but its last byte.
    let buffer = m.room::<u8>(32);
    let count = ok(syscall(READ, &[fd, buffer.0, 31]));
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    let mut value = 0;
    for i in 0..count {
        let digit = buffer.at(i).load();
        if !digit.is_ascii_digit() {
            break;
        }
        value = value * 10 + (digit - b'0') as usize;
    }
    value
}

/// `raise`: the C library sends the signal to the calling thread.
fn raise(sig: usize) -> isize {
    let tid = syscall(GETTID, &[]) as usize;
    let pid = syscall(GETPID, &[]) as usize;
    syscall(TGKILL, &[pid, tid, sig])
}

/// `PTRACE_TRACEME` and `raise(SIGSTOP)`: what a tracee does first, so that
/// its parent finds it stopped with `SIGSTOP`.
fn stop_for_parent() {
    assert_eq!(syscall(PTRACE, &[PTRACE_TRACEME, 0, 0, 0]), 0);
    assert!(raise(SIGSTOP) >= 0);
}

/// `ptrace_event_status`: the bits above the low 8 of the status that `waitpid`
/// reports for the stop of an event (`status >> 8`), and the `si_code` of its
/// `siginfo_t`: `SIGTRAP`, with the number of the event in the bits above it.
fn ptrace_event_status(event: usize) -> i32 {
    (SIGTRAP | (event << 8)) as i32
}

/// What `PTRACE_SETOPTIONS_TEST` leaves to the test that uses it: the tracee,
/// the status of the `waitpid` that reported its event stop, and the message of
/// the event.
struct Tracee {
    pid: usize,
    status: UPtr<i32>,
    eventmsg: UPtr<u64>,
}

/// `PTRACE_SETOPTIONS_TEST(name, tracee_fn)`: the tracee is forked, makes its
/// parent its tracer and stops with `SIGSTOP`; the parent sets `option`,
/// continues the tracee, and waits for the stop of `event`, whose `siginfo_t`
/// and message it reads.
fn setoptions_test(
    m: &mut User,
    option: usize,
    event: usize,
    tracee: fn(&mut User),
) -> Option<Tracee> {
    // `SKIP_TEST_IF(read_yama_scope() == YAMA_SCOPE_NO_ATTACH)`.
    if read_yama_scope(m) == YAMA_SCOPE_NO_ATTACH {
        skip("Yama ptrace_scope forbids attaching");
        return None;
    }

    let tid = m.room::<u32>(1);
    let status = m.room::<i32>(1);
    let eventmsg = m.value(u64::MAX);
    let siginfo = m.room::<u8>(128);
    let mut memory = *m;
    let pid = fork_tid(tid, move || {
        stop_for_parent();
        tracee(&mut memory);
        255
    });
    assert!(pid >= 0);
    let pid = pid as usize;

    assert_eq!(syscall(WAIT4, &[pid, status.0, 0, 0]), pid as isize);
    let s = status.load();
    assert!(wifstopped(s));
    assert_eq!(wstopsig(s), SIGSTOP as i32);

    assert_eq!(syscall(PTRACE, &[PTRACE_SETOPTIONS, pid, 0, option]), 0);
    assert_eq!(syscall(PTRACE, &[PTRACE_CONT, pid, 0, 0]), 0);

    let event_status = ptrace_event_status(event);
    assert_eq!(syscall(WAIT4, &[pid, status.0, 0, 0]), pid as isize);
    let s = status.load();
    assert!(wifstopped(s));
    assert_eq!(s >> 8, event_status);

    assert_eq!(syscall(PTRACE, &[PTRACE_GETSIGINFO, pid, 0, siginfo.0]), 0);
    assert!(
        siginfo.field::<i32>(SI_SIGNO).load() == SIGTRAP as i32
            && siginfo.field::<i32>(SI_CODE).load() == event_status
            && siginfo.field::<i32>(SI_PID).load() == pid as i32
            && siginfo.field::<u32>(SI_UID).load() == syscall(GETUID, &[]) as u32
    );
    assert_eq!(
        syscall(PTRACE, &[PTRACE_GETEVENTMSG, pid, 0, eventmsg.0]),
        0
    );

    Some(Tracee {
        pid,
        status,
        eventmsg,
    })
}

/// `CLEANUP_CHILD()`: the tracee is continued, and exits with 0.
fn cleanup_child(tracee: &Tracee) {
    assert_eq!(syscall(PTRACE, &[PTRACE_CONT, tracee.pid, 0, 0]), 0);
    assert_eq!(
        syscall(WAIT4, &[tracee.pid, tracee.status.0, 0, 0]),
        tracee.pid as isize
    );
    let s = tracee.status.load();
    assert!(wifexited(s));
    assert_eq!(wexitstatus(s), 0);
}

/// `tracee_exec`: the tracee execs `/bin/true`, which exits with 0.
fn tracee_exec(m: &mut User) {
    let path = m.str("/bin/true");
    // `char *const argv[] = { "/bin/true", NULL };`
    let argv = m.room::<[usize; 2]>(1);
    argv.store([path, 0]);
    // `char *const envp[] = { NULL };`
    let envp = m.room::<[usize; 1]>(1);
    envp.store([0]);
    assert_eq!(syscall(EXECVE, &[path, argv.0, envp.0]), 0);
    exit_group(usize::MAX)
}

/// `tracee_exit`: the tracee exits with 0.
fn tracee_exit(_: &mut User) {
    exit_group(0)
}

/// `test_ptrace_exit_kill`: the tracer is a child of the test and the tracee a
/// child of the tracer; when the tracer exits, `PTRACE_O_EXITKILL` makes the
/// tracee die with `SIGKILL`.
fn ptrace_exit_kill(m: &mut User) {
    // `SKIP_TEST_IF(read_yama_scope() == YAMA_SCOPE_NO_ATTACH)`.
    if read_yama_scope(m) == YAMA_SCOPE_NO_ATTACH {
        skip("Yama ptrace_scope forbids attaching");
        return;
    }

    let pid_pipe = m.room::<i32>(2);
    assert_eq!(syscall(PRCTL, &[PR_SET_CHILD_SUBREAPER, 1]), 0);
    assert_eq!(syscall(PIPE2, &[pid_pipe.0, 0]), 0);

    // What the tracer child works with: the status of its `waitpid`, the word
    // in which the kernel puts the pid of its own child, and the word that it
    // writes into the pipe.
    let tracer_status = m.room::<i32>(1);
    let tracee_tid = m.room::<u32>(1);
    let tracee_pid_word = m.room::<u32>(1);

    let tracer_pid = fork_tid(m.room(1), move || {
        assert_eq!(syscall(CLOSE, &[pid_pipe.at(0).load() as usize]), 0);
        let tracee_pid = fork_tid(tracee_tid, move || {
            assert_eq!(syscall(CLOSE, &[pid_pipe.at(1).load() as usize]), 0);
            stop_for_parent();
            loop {
                syscall(PAUSE, &[]);
            }
        });
        assert!(tracee_pid >= 0);

        tracee_pid_word.store(tracee_pid as u32);
        assert_eq!(
            syscall(
                WRITE,
                &[pid_pipe.at(1).load() as usize, tracee_pid_word.0, 4]
            ),
            4
        );
        assert_eq!(syscall(CLOSE, &[pid_pipe.at(1).load() as usize]), 0);

        assert_eq!(
            syscall(WAIT4, &[tracee_pid as usize, tracer_status.0, 0, 0]),
            tracee_pid
        );
        let s = tracer_status.load();
        assert!(wifstopped(s));
        assert_eq!(wstopsig(s), SIGSTOP as i32);

        assert_eq!(
            syscall(
                PTRACE,
                &[PTRACE_SETOPTIONS, tracee_pid as usize, 0, PTRACE_O_EXITKILL]
            ),
            0
        );
        assert_eq!(
            syscall(PTRACE, &[PTRACE_CONT, tracee_pid as usize, 0, 0]),
            0
        );
        0
    });
    assert!(tracer_pid >= 0);
    let tracer_pid = tracer_pid as usize;

    assert_eq!(syscall(CLOSE, &[pid_pipe.at(1).load() as usize]), 0);
    let tracee_pid_read = m.room::<u32>(1);
    assert_eq!(
        syscall(
            READ,
            &[pid_pipe.at(0).load() as usize, tracee_pid_read.0, 4]
        ),
        4
    );
    assert_eq!(syscall(CLOSE, &[pid_pipe.at(0).load() as usize]), 0);

    let status = m.value(-1i32);
    assert_eq!(
        syscall(WAIT4, &[tracer_pid, status.0, 0, 0]),
        tracer_pid as isize
    );
    let s = status.load();
    assert!(wifexited(s));
    assert_eq!(wexitstatus(s), 0);

    let tracee_pid = tracee_pid_read.load() as usize;
    assert_eq!(
        syscall(WAIT4, &[tracee_pid, status.0, 0, 0]),
        tracee_pid as isize
    );
    let s = status.load();
    assert!(wifsignaled(s));
    assert_eq!(wtermsig(s), SIGKILL as i32);
}

/// `test_ptrace_setoptions_validation`: an option that the kernel does not know
/// fails with `EINVAL`; the options of a tracee that has been continued, and of
/// a process that is not traced at all, fail with `ESRCH`.
fn ptrace_setoptions_validation(m: &mut User) {
    // `SKIP_TEST_IF(read_yama_scope() == YAMA_SCOPE_NO_ATTACH)`.
    if read_yama_scope(m) == YAMA_SCOPE_NO_ATTACH {
        skip("Yama ptrace_scope forbids attaching");
        return;
    }

    let status = m.room::<i32>(1);

    let pid = fork_tid(m.room(1), || {
        stop_for_parent();
        loop {
            syscall(PAUSE, &[]);
        }
    });
    assert!(pid >= 0);
    let pid = pid as usize;

    assert_eq!(syscall(WAIT4, &[pid, status.0, 0, 0]), pid as isize);
    let s = status.load();
    assert!(wifstopped(s));
    assert_eq!(wstopsig(s), SIGSTOP as i32);

    assert_eq!(
        syscall(PTRACE, &[PTRACE_SETOPTIONS, pid, 0, 1 << 31]),
        -EINVAL
    );
    assert_eq!(syscall(PTRACE, &[PTRACE_CONT, pid, 0, 0]), 0);
    assert_eq!(
        syscall(PTRACE, &[PTRACE_SETOPTIONS, pid, 0, PTRACE_O_TRACEEXIT]),
        -ESRCH
    );
    assert_eq!(syscall(KILL, &[pid, SIGKILL]), 0);

    assert_eq!(syscall(WAIT4, &[pid, status.0, 0, 0]), pid as isize);
    let s = status.load();
    assert!(wifsignaled(s));
    assert_eq!(wtermsig(s), SIGKILL as i32);

    let pid = fork_tid(m.room(1), || {
        assert!(raise(SIGSTOP) >= 0);
        255
    });
    assert!(pid >= 0);
    let pid = pid as usize;

    assert_eq!(syscall(WAIT4, &[pid, status.0, WUNTRACED, 0]), pid as isize);
    let s = status.load();
    assert!(wifstopped(s));
    assert_eq!(wstopsig(s), SIGSTOP as i32);

    assert_eq!(
        syscall(PTRACE, &[PTRACE_SETOPTIONS, pid, 0, PTRACE_O_TRACEEXIT]),
        -ESRCH
    );
    assert_eq!(syscall(KILL, &[pid, SIGKILL]), 0);

    assert_eq!(syscall(WAIT4, &[pid, status.0, 0, 0]), pid as isize);
    let s = status.load();
    assert!(wifsignaled(s));
    assert_eq!(wtermsig(s), SIGKILL as i32);
}

/// `test_ptrace_trace_exec`: `PTRACE_O_TRACEEXEC` stops the tracee at its
/// `execve`, and `PTRACE_GETEVENTMSG` gives the pid of the tracee.
fn ptrace_trace_exec(m: &mut User) {
    let Some(tracee) = setoptions_test(m, PTRACE_O_TRACEEXEC, PTRACE_EVENT_EXEC, tracee_exec)
    else {
        return;
    };

    assert_eq!(tracee.eventmsg.load(), tracee.pid as u64);
    cleanup_child(&tracee);
}

/// `test_ptrace_trace_exit`: `PTRACE_O_TRACEEXIT` stops the tracee at its exit,
/// and `PTRACE_GETEVENTMSG` gives its exit status.
fn ptrace_trace_exit(m: &mut User) {
    let Some(tracee) = setoptions_test(m, PTRACE_O_TRACEEXIT, PTRACE_EVENT_EXIT, tracee_exit)
    else {
        return;
    };

    // Confirm the tracee has not yet exited at this point.
    assert_eq!(
        syscall(WAIT4, &[tracee.pid, tracee.status.0, WNOHANG, 0]),
        0
    );

    // Only for x86-64 in the C too. The kernel built for KMiri has another
    // architecture, without `PTRACE_GETREGS`.
    if cfg!(not(miri)) {
        // `struct user_regs_struct regs = { 0 };`: 27 words.
        let regs = m.room::<[u64; 27]>(1);
        assert_eq!(syscall(PTRACE, &[PTRACE_GETREGS, tracee.pid, 0, regs.0]), 0);
    }

    let eventmsg = tracee.eventmsg.load() as i32;
    assert!(wifexited(eventmsg));
    assert_eq!(wexitstatus(eventmsg), 0);

    cleanup_child(&tracee);
}

pub fn main() {
    let mut m = User::new(0x8000);
    ptrace_exit_kill(&mut m);
    ptrace_setoptions_validation(&mut m);
    ptrace_trace_exec(&mut m);
    ptrace_trace_exit(&mut m);
    exit_group(0)
}
