//! Asterinas, `process/execve/execve_mt_parent.c`: a process that execs from
//! its main thread and from a thread of it while the other threads of it
//! sleep, and a child that shares the file table of its parent and closes a
//! descriptor in it; the `stat` of the process and of the thread before the
//! exec.
//! From `process/execve/execve_mt_parent.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const ACCESS: usize = 21;
const GETPID: usize = 39;
const EXECVE: usize = 59;
const WAIT4: usize = 61;
const READLINK: usize = 89;
const GETTID: usize = 186;
const CLOCK_NANOSLEEP: usize = 230;
const OPENAT: usize = 257;
const DUP3: usize = 292;
const PIPE2: usize = 293;
const CLONE3: usize = 435;

const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_CREAT: usize = 0x40;
const O_TRUNC: usize = 0x200;
const O_CLOEXEC: usize = 0x80000;
const F_OK: usize = 0;
const CLONE_FILES: usize = 0x400;
const SIGCHLD: usize = 17;
const CLOCK_REALTIME: usize = 0;

const EBADF: isize = 9;

/// `struct clone_args`: the two fields that the test sets, and its size.
const CLONE_ARGS_FLAGS: usize = 0;
const CLONE_ARGS_EXIT_SIGNAL: usize = 32;
const CLONE_ARGS_SIZE: usize = 88;

const PATH_MAX: usize = 4096;
/// The buffer of the `FILE` of a file of procfs: its `st_blksize`.
const STAT_CAP: usize = 1024;

/// What the C program has as its literals: the paths that it opens, and the
/// `timespec` of `sleep(1)`.
#[derive(Clone, Copy)]
struct Literals {
    /// `"/proc/self/exe"`.
    exe: UPtr<u8>,
    /// `"/proc/self/stat"`.
    self_stat: UPtr<u8>,
    /// `"/proc/thread-self/stat"`.
    thread_stat: UPtr<u8>,
    /// `"/proc/self/fd/100"`.
    self_fd: UPtr<u8>,
    /// `"/proc/thread-self/fd/100"`.
    thread_fd: UPtr<u8>,
    /// `FILENAME`: `"/tmp/exec_test.stat"`.
    stat_file: UPtr<u8>,
    /// `argv` of the child program: its name and `NULL`.
    child_args: UPtr<usize>,
    /// The `timespec` of `sleep(1)`: `{tv_sec = 1, tv_nsec = 0}`.
    sleep_time: UPtr<[i64; 2]>,
}

impl Literals {
    fn new(m: &mut User) -> Self {
        let exe = UPtr::new(m.str("/proc/self/exe"));
        let self_stat = UPtr::new(m.str("/proc/self/stat"));
        let thread_stat = UPtr::new(m.str("/proc/thread-self/stat"));
        let self_fd = UPtr::new(m.str("/proc/self/fd/100"));
        let thread_fd = UPtr::new(m.str("/proc/thread-self/fd/100"));
        let stat_file = UPtr::new(m.str("/tmp/exec_test.stat"));
        let name = m.str("execve_mt_child");
        let child_args = UPtr::new(m.value([name, 0usize]).0);
        let sleep_time = m.value([1i64, 0i64]);
        Literals {
            exe,
            self_stat,
            thread_stat,
            self_fd,
            thread_fd,
            stat_file,
            child_args,
            sleep_time,
        }
    }
}

/// The buffers that `exec_child` has on the stack of the C program. A thread
/// that execs needs its own, as a thread of the C program needs its own stack.
#[derive(Clone, Copy)]
struct Exec {
    /// `char self_path[PATH_MAX]`.
    self_path: UPtr<u8>,
    /// `char exec_path[PATH_MAX]`.
    exec_path: UPtr<u8>,
    /// The buffer of the `FILE` of the two `stat` files.
    text: UPtr<u8>,
}

impl Exec {
    fn new(m: &mut User) -> Self {
        Exec {
            self_path: m.room::<u8>(PATH_MAX),
            exec_path: m.room::<u8>(PATH_MAX),
            text: m.room::<u8>(STAT_CAP),
        }
    }
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// `fscanf(stat, "%d (execve_mt_paren) %n", &id, &flag)`: what it returned,
/// and the `id` and the `flag` that it set, from the text of the file.
fn scan_stat(text: &[u8]) -> (isize, i32, i32) {
    const NAME: &[u8] = b" (execve_mt_paren)";
    let mut id: i32 = -1;
    let mut flag: i32 = -1;

    let mut at = 0;
    while at < text.len() && is_space(text[at]) {
        at += 1;
    }
    let mut negative = false;
    if at < text.len() && (text[at] == b'-' || text[at] == b'+') {
        negative = text[at] == b'-';
        at += 1;
    }
    let first_digit = at;
    let mut value: i32 = 0;
    while at < text.len() && text[at].is_ascii_digit() {
        value = value * 10 + (text[at] - b'0') as i32;
        at += 1;
    }
    if at == first_digit {
        // `%d` read no number: the end of the file, or a byte that does not
        // match.
        return (if at == text.len() { -1 } else { 0 }, id, flag);
    }
    id = if negative { -value } else { value };
    if text[at..].starts_with(NAME) {
        at += NAME.len();
        // The space of the format matches any whitespace, none included.
        while at < text.len() && is_space(text[at]) {
            at += 1;
        }
        flag = at as i32;
    }
    (1, id, flag)
}

/// The `read` that `fscanf` makes from the `FILE` at `fd`, and what the format
/// made of it.
fn read_stat(fd: usize, text: UPtr<u8>) -> (isize, i32, i32) {
    // The text of the file before may still be here.
    text.store(0);
    let count = syscall(READ, &[fd, text.0, STAT_CAP]);
    assert!(count >= 0);
    let mut buffer = [0u8; STAT_CAP];
    text.get(&mut buffer[..count as usize]);
    scan_stat(&buffer[..count as usize])
}

/// `dirname(self_path)`, and `sprintf(exec_path, "%s/%s", dir_name,
/// "execve_mt_child")`: the path that `execl` runs.
fn child_path(b: Exec, len: usize) {
    // `dirname` cuts at the last '/' that is not at the end.
    let mut end = len;
    while end > 1 && b.self_path.at(end - 1).load() == b'/' {
        end -= 1;
    }
    let mut last = None;
    for i in 0..end {
        if b.self_path.at(i).load() == b'/' {
            last = Some(i);
        }
    }
    let mut at = 0;
    match last {
        // No '/': the directory is ".".
        None => {
            b.exec_path.store(b'.');
            at = 1;
        }
        // A '/' at the start: the directory is "/".
        Some(0) => {
            b.exec_path.store(b'/');
            at = 1;
        }
        // What lies before the last '/'.
        Some(i) => {
            while at < i {
                b.exec_path.at(at).store(b.self_path.at(at).load());
                at += 1;
            }
        }
    }
    for byte in b"/execve_mt_child" {
        b.exec_path.at(at).store(*byte);
        at += 1;
    }
    b.exec_path.at(at).store(0);
}

/// `exec_child`: the `stat` of this process and the `stat` of this thread,
/// then `execl` of the child program (execve_mt_child.rs).
fn exec_child(l: Literals, b: Exec) -> ! {
    let len = ok(syscall(READLINK, &[l.exe.0, b.self_path.0, PATH_MAX - 1]));
    b.self_path.at(len).store(0);

    // `strdup`, `dirname` and `sprintf`: the path of the child program.
    child_path(b, len);

    let stat = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, l.self_stat.0, O_RDONLY, 0],
    ));
    let (ret, id, flag) = read_stat(stat, b.text);
    assert_eq!(ret, 1);
    assert_eq!(syscall(CLOSE, &[stat]), 0);
    assert!(syscall(GETPID, &[]) == id as isize && flag != -1);

    let stat = ok(syscall(
        OPENAT,
        &[AT_FDCWD as usize, l.thread_stat.0, O_RDONLY, 0],
    ));
    let (ret, id, flag) = read_stat(stat, b.text);
    assert_eq!(ret, 1);
    assert_eq!(syscall(CLOSE, &[stat]), 0);
    assert!(syscall(GETTID, &[]) == id as isize && flag != -1);

    // `execl(exec_path, child_name, NULL)`, without an environment
    syscall(
        EXECVE,
        &[b.exec_path.0, l.child_args.0, l.child_args.at(1).0],
    );
    unreachable!("the execve returned")
}

/// `thread_slave`: sleep, or exec; then `exit(EXIT_FAILURE)`.
fn thread_slave(l: Literals, b: Exec, should_sleep: bool) {
    if should_sleep {
        // `sleep(1)`, which the C library makes as a `clock_nanosleep`.
        syscall(
            CLOCK_NANOSLEEP,
            &[CLOCK_REALTIME, 0, l.sleep_time.0, l.sleep_time.0],
        );
    } else {
        exec_child(l, b);
    }
    exit_group(1)
}

/// `write_stat`: the pid, the exit code and the descriptor, as the three lines
/// of `FILENAME` that the child program reads.
fn write_stat(m: &mut User, l: Literals, exit_code: i32, pipefd: i32) -> isize {
    let file = ok(syscall(
        OPENAT,
        &[
            AT_FDCWD as usize,
            l.stat_file.0,
            O_WRONLY | O_CREAT | O_TRUNC,
            0o666,
        ],
    ));
    let pid = syscall(GETPID, &[]);

    let text = m.room::<u8>(48);
    let n = put_text(text, format_args!("{pid}\n{exit_code}\n{pipefd}\n"));
    assert_eq!(syscall(WRITE, &[file, text.0, n]), n as isize);
    // `fclose(file)`
    assert_eq!(syscall(CLOSE, &[file]), 0);
    0
}

/// `FN_TEST(exec_in_main_thread)`: the child execs from its main thread, while
/// two threads of it sleep.
fn exec_in_main_thread(m: &mut User, l: Literals) {
    let tid = m.room(1);
    let memory = *m;
    let pid = fork_tid(tid, move || {
        let mut m = memory;
        assert!(write_stat(&mut m, l, 100, 0) >= 0);

        let one = Exec::new(&mut m);
        spawn(move || thread_slave(l, one, true));
        let two = Exec::new(&mut m);
        spawn(move || thread_slave(l, two, true));

        exec_child(l, Exec::new(&mut m))
    });
    assert!(pid >= 0);

    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[pid as usize, status.0, 0, 0]), pid);
    assert_eq!(status.load() & 0x7f, 0);
    assert_eq!((status.load() & 0xff00) >> 8, 100);
}

/// `FN_TEST(exec_in_slave_thread)`: the child execs from a thread of it, while
/// the main thread and another thread sleep.
fn exec_in_slave_thread(m: &mut User, l: Literals) {
    let tid = m.room(1);
    let memory = *m;
    let pid = fork_tid(tid, move || {
        let mut m = memory;
        assert!(write_stat(&mut m, l, 101, 0) >= 0);

        let one = Exec::new(&mut m);
        let first = spawn(move || thread_slave(l, one, true));
        let two = Exec::new(&mut m);
        let second = spawn(move || thread_slave(l, two, false));

        // `pthread_join(tid1, NULL)`, `pthread_join(tid2, NULL)`
        first.join();
        second.join();
        exit_group(1)
    });
    assert!(pid >= 0);

    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[pid as usize, status.0, 0, 0]), pid);
    assert_eq!(status.load() & 0x7f, 0);
    assert_eq!((status.load() & 0xff00) >> 8, 101);
}

/// `FN_TEST(clone_files)`: a child that shares the file table of the parent
/// closes a descriptor in it, and a second one execs from two threads.
fn clone_files(m: &mut User, l: Literals) {
    let pipefds = m.value([0i32; 2]);
    assert_eq!(syscall(PIPE2, &[pipefds.0, O_CLOEXEC]), 0);

    // Duplicate the pipe fds to high-value FDs to prevent unrelated
    // open operations during multi-threaded exec from reusing them.
    let dupped_pipe_fd = 100;
    let dupped_pipe_write_fd = 101;
    let [read_end, write_end] = pipefds.load();
    ok(syscall(
        DUP3,
        &[read_end as usize, dupped_pipe_fd, O_CLOEXEC],
    ));
    ok(syscall(
        DUP3,
        &[write_end as usize, dupped_pipe_write_fd, 0],
    ));
    assert_eq!(syscall(CLOSE, &[read_end as usize]), 0);
    assert_eq!(syscall(CLOSE, &[write_end as usize]), 0);

    // `struct clone_args args = { .flags = CLONE_FILES, .exit_signal = SIGCHLD }`
    let args = m.value([0usize; 11]);
    args.field::<usize>(CLONE_ARGS_FLAGS).store(CLONE_FILES);
    args.field::<usize>(CLONE_ARGS_EXIT_SIGNAL).store(SIGCHLD);

    let pid = clone(
        CLONE3,
        [args.0, CLONE_ARGS_SIZE, 0, 0, 0, 0],
        None,
        move || {
            assert_eq!(syscall(CLOSE, &[dupped_pipe_write_fd]), 0);
            exit_group(0)
        },
    );
    assert!(pid >= 0);

    let status = m.value(-1i32);
    assert_eq!(syscall(WAIT4, &[pid as usize, status.0, 0, 0]), pid);
    assert_eq!(status.load() & 0x7f, 0);
    assert_eq!((status.load() & 0xff00) >> 8, 0);

    let memory = *m;
    let pid = clone(
        CLONE3,
        [args.0, CLONE_ARGS_SIZE, 0, 0, 0, 0],
        None,
        move || {
            let mut m = memory;
            ok(syscall(ACCESS, &[l.self_fd.0, F_OK]));
            ok(syscall(ACCESS, &[l.thread_fd.0, F_OK]));
            assert!(write_stat(&mut m, l, 102, dupped_pipe_fd as i32) >= 0);

            let one = Exec::new(&mut m);
            let first = spawn(move || thread_slave(l, one, false));
            let two = Exec::new(&mut m);
            let second = spawn(move || thread_slave(l, two, false));

            first.join();
            second.join();
            exit_group(1)
        },
    );
    assert!(pid >= 0);

    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[pid as usize, status.0, 0, 0]), pid);
    assert_eq!(status.load() & 0x7f, 0);
    assert_eq!((status.load() & 0xff00) >> 8, 102);

    assert_eq!(syscall(CLOSE, &[dupped_pipe_fd]), 0);
    assert_eq!(syscall(CLOSE, &[dupped_pipe_write_fd]), -EBADF);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let l = Literals::new(&mut m);
    exec_in_main_thread(&mut m, l);
    exec_in_slave_thread(&mut m, l);
    clone_files(&mut m, l);
    exit_group(0)
}
