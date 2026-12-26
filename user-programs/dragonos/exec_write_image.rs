//! DragonOS, `exec_write_access.cc`: the part of the test's `main` that runs
//! when the test executes its own binary. `exec_write_access` copies this
//! program to files of its own, executes the copies, and tells them by their
//! arguments what to do. The program gets its arguments from
//! `/proc/self/cmdline`: a `main` here is not handed an `argv`.
#![forbid(unsafe_code)]

use kmiri_user::*;

const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const EXECVE: usize = 59;
const WAIT4: usize = 61;
const OPENAT: usize = 257;

const AT_FDCWD: usize = -100isize as usize;
const O_RDONLY: usize = 0;
const EINTR: isize = 4;

/// Room for the command line, and for the arguments in it.
const CMDLINE_SIZE: usize = 4096;
const MAX_ARGS: usize = 8;

/// `argc` and `argv`: the strings of `/proc/self/cmdline`, each with a 0 at its
/// end.
fn arguments(m: &mut User) -> (usize, [UPtr<u8>; MAX_ARGS]) {
    let path = m.str("/proc/self/cmdline");
    let cmdline = m.room::<u8>(CMDLINE_SIZE);
    let fd = ok(syscall(OPENAT, &[AT_FDCWD, path, O_RDONLY]));
    let mut len = 0;
    loop {
        let room = CMDLINE_SIZE - 1 - len;
        assert!(room > 0, "the command line is too long");
        let n = ok(syscall(READ, &[fd, cmdline.at(len).0, room]));
        if n == 0 {
            break;
        }
        len += n;
    }
    assert_eq!(syscall(CLOSE, &[fd]), 0);

    let mut argv = [cmdline; MAX_ARGS];
    let (mut argc, mut at) = (0, 0);
    while at < len {
        argv[argc] = cmdline.at(at);
        argc += 1;
        while cmdline.at(at).load() != 0 {
            at += 1;
        }
        at += 1;
    }
    (argc, argv)
}

/// `strcmp(arg, option) == 0`.
fn is(arg: UPtr<u8>, option: &str) -> bool {
    arg.holds(option.as_bytes()) && arg.at(option.len()).load() == 0
}

/// `atoi`, of an argument that is a number.
fn atoi(arg: UPtr<u8>) -> usize {
    let mut value = 0;
    let mut at = 0;
    while arg.at(at).load() != 0 {
        let digit = arg.at(at).load();
        assert!(digit.is_ascii_digit());
        value = value * 10 + (digit - b'0') as usize;
        at += 1;
    }
    assert!(at > 0);
    value
}

/// `byte_io`: writes or reads one byte.
fn byte_io(m: &mut User, fd: usize, writing: bool) -> bool {
    let byte = m.value(b'R');
    let call = if writing { WRITE } else { READ };
    loop {
        let n = syscall(call, &[fd, byte.0, 1]);
        if n != -EINTR {
            return n == 1;
        }
    }
}

/// Tells the test that the image runs, and runs until the test says so.
fn hold(m: &mut User, output: usize, input: usize) {
    assert!(byte_io(m, output, true));
    assert!(byte_io(m, input, false));
}

/// `--fork-image`: the child holds the image, and the parent executes the
/// program at `program`, which waits for the child.
fn fork_image(m: &mut User, output: UPtr<u8>, input: UPtr<u8>, program: UPtr<u8>) -> ! {
    let tid = m.room(1);
    let memory = *m;
    let pid = fork_tid(tid, move || {
        let mut m = memory;
        hold(&mut m, atoi(output), atoi(input));
        0
    });
    assert!(pid >= 0);
    let descendant = m.room::<u8>(24);
    let len = put_text(descendant, pid);
    descendant.at(len).store(0);
    let option = m.str("--reap-image");
    let argv = m.value([program.0, option, output.0, descendant.0, 0]);
    let search = m.str("PATH=/bin:/usr/bin");
    let home = m.str("HOME=/root");
    let envp = m.value([search, home, 0]);
    let result = syscall(EXECVE, &[program.0, argv.0, envp.0]);
    panic!("execve: {}", -result)
}

/// `--reap-image`: the image is replaced; only the child `pid` still runs it.
fn reap_image(m: &mut User, output: usize, pid: usize) {
    assert!(byte_io(m, output, true));
    let status = m.value(-1i32);
    assert!(syscall(WAIT4, &[pid, status.0, 0, 0]) > 0);
    assert_eq!(status.load() & 0x7f, 0);
    assert_eq!(status.load() >> 8 & 0xff, 0);
}

pub fn main() {
    let mut m = User::new(0x4000);
    let (argc, argv) = arguments(&mut m);
    if argc == 2 && is(argv[1], "--exit-image") {
        exit_group(0)
    }
    if argc == 7 && is(argv[1], "--script-image") {
        // shebang adds its optional argument and script pathname before argv[1].
        hold(&mut m, atoi(argv[4]), atoi(argv[5]));
        exit_group(0)
    }
    if argc == 5 && is(argv[1], "--hold-image") {
        hold(&mut m, atoi(argv[2]), atoi(argv[3]));
        exit_group(0)
    }
    if argc == 5 && is(argv[1], "--fork-image") {
        fork_image(&mut m, argv[2], argv[3], argv[4])
    }
    if argc == 4 && is(argv[1], "--reap-image") {
        reap_image(&mut m, atoi(argv[2]), atoi(argv[3]));
        exit_group(0)
    }
    panic!("unknown arguments")
}
