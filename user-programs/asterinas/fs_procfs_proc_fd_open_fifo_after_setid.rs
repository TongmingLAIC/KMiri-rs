//! Asterinas, `fs/procfs/proc_fd_open_fifo_after_setid.c`: a process that has
//! given up root re-opens a FIFO through the procfs entry of a descriptor that
//! it still has. The entry of `/proc/self/fd` has the owner that the process
//! has after `setresuid`, the FIFO that it leads to keeps its own owner, which
//! is root, and the process can still open it for reading, so that the byte
//! that root writes to the other end arrives.
//! From `fs/procfs/proc_fd_open_fifo_after_setid.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const WAIT4: usize = 61;
const UNLINK: usize = 87;
const SETRESUID: usize = 117;
const SETRESGID: usize = 119;
const PRCTL: usize = 157;
const OPENAT: usize = 257;
const MKNODAT: usize = 259;
const NEWFSTATAT: usize = 262;

// The flags of the calls (`fcntl.h`, `sys/stat.h`, `sys/prctl.h`).
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_NOFOLLOW: usize = 0x2_0000;
const O_PATH: usize = 0x20_0000;
const S_IFIFO: usize = 0o010_000;

// The options of `prctl`, and the value that `PR_SET_DUMPABLE` takes.
const PR_GET_DUMPABLE: usize = 3;
const PR_SET_DUMPABLE: usize = 4;
const SUID_DUMP_USER: usize = 1;

// The effective uid and gid that the child takes.
const TEST_ID: u32 = 65535;

/// `struct stat` of the x86-64 ABI: 144 bytes, with `st_uid` at 28 and
/// `st_gid` at 32.
const STAT_SIZE: usize = 144;
const ST_UID: usize = 28;
const ST_GID: usize = 32;

const FIFO_PATH: &str = "/tmp/proc-fd-open-fifo-after-setid";
const PROC_FD_DIR: &str = "/proc/self/fd";
/// `char proc_fd_path[64]`.
const PROC_FD_PATH_CAP: usize = 64;

/// `open(path, flags)`: `openat(AT_FDCWD, path, flags, 0)`.
fn open(path: usize, flags: usize) -> isize {
    syscall(OPENAT, &[AT_FDCWD as usize, path, flags, 0])
}

/// `stat(path, st)`: `newfstatat(AT_FDCWD, path, st, 0)`.
fn stat(path: usize, st: UPtr<u8>) -> isize {
    syscall(NEWFSTATAT, &[AT_FDCWD as usize, path, st.0, 0])
}

/// The owner that `st` reports: `st_uid` and `st_gid`.
fn owner(st: UPtr<u8>) -> (u32, u32) {
    (
        st.field::<u32>(ST_UID).load(),
        st.field::<u32>(ST_GID).load(),
    )
}

/// `WIFEXITED(status)`.
fn wifexited(status: i32) -> bool {
    status & 0x7f == 0
}

/// `WEXITSTATUS(status)`.
fn wexitstatus(status: i32) -> i32 {
    (status >> 8) & 0xff
}

/// The child of `fork`: it gives up root, then re-opens the FIFO through the
/// procfs entry of the descriptor that it inherited. What it needs is in the
/// memory that it inherits from the parent.
fn reopen_after_setid(
    proc_fd_path: usize,
    proc_fd_dir: usize,
    dir_stat: UPtr<u8>,
    fd_stat: UPtr<u8>,
    byte: UPtr<u8>,
) -> usize {
    assert_eq!(
        syscall(SETRESGID, &[usize::MAX, TEST_ID as usize, usize::MAX]),
        0
    );
    assert_eq!(
        syscall(SETRESUID, &[usize::MAX, TEST_ID as usize, usize::MAX]),
        0
    );

    // Asterinas has no "dumpable" attribute: `prctl(PR_SET_DUMPABLE, 1)` is
    // accepted and does nothing, and `prctl(PR_GET_DUMPABLE)` does not say 1.
    assert_eq!(syscall(PRCTL, &[PR_SET_DUMPABLE, SUID_DUMP_USER]), 0);
    let dumpable = syscall(PRCTL, &[PR_GET_DUMPABLE]);
    assert_ne!(dumpable, 1);

    // The entries of `/proc/self/fd` have the owner that the process has now.
    assert_eq!(stat(proc_fd_dir, dir_stat), 0);
    assert_eq!(owner(dir_stat), (TEST_ID, TEST_ID));

    // Open the procfs entry itself: with `O_PATH | O_NOFOLLOW`, `fstat` reports
    // the owner of `/proc/self/fd/<n>`, not that of the FIFO that it leads to.
    let proc_fd = open(proc_fd_path, O_PATH | O_NOFOLLOW);
    assert!(
        proc_fd >= 0,
        "open(proc_fd_path, O_PATH | O_NOFOLLOW): errno={}",
        -proc_fd
    );
    assert_eq!(syscall(FSTAT, &[proc_fd as usize, fd_stat.0]), 0);
    assert_eq!(owner(fd_stat), (TEST_ID, TEST_ID));
    assert_eq!(syscall(CLOSE, &[proc_fd as usize]), 0);

    // The FIFO is owned by root, and the world may read it: so it opens.
    let reopened_fd = open(proc_fd_path, O_RDONLY);
    assert!(
        reopened_fd >= 0,
        "open(proc_fd_path, O_RDONLY): errno={}",
        -reopened_fd
    );
    assert_eq!(syscall(FSTAT, &[reopened_fd as usize, fd_stat.0]), 0);
    assert_eq!(owner(fd_stat), (0, 0));

    assert_eq!(syscall(READ, &[reopened_fd as usize, byte.0, 1]), 1);
    assert_eq!(byte.load(), b'X');
    assert_eq!(syscall(CLOSE, &[reopened_fd as usize]), 0);
    0
}

/// `open_fifo_via_proc_fd_after_setid`.
fn open_fifo_via_proc_fd_after_setid(m: &mut User) {
    // `mkfifo(FIFO_PATH, 0644)`.
    let fifo = m.str(FIFO_PATH);
    let made = syscall(
        MKNODAT,
        &[AT_FDCWD as usize, fifo, (S_IFIFO | 0o644) as usize, 0],
    );
    assert_eq!(made, 0, "mkfifo: errno={}", -made);

    // `open(FIFO_PATH, O_PATH)`.
    let fifo_fd = ok(open(fifo, O_PATH));

    // `snprintf(proc_fd_path, sizeof(proc_fd_path), "/proc/self/fd/%d", fifo_fd)`.
    let proc_fd_path = m.room::<u8>(PROC_FD_PATH_CAP);
    let len = put_text(proc_fd_path, format_args!("/proc/self/fd/{fifo_fd}"));
    proc_fd_path.at(len).store(0);

    // What the child uses, in the memory that it inherits from this process.
    let proc_fd_dir = m.str(PROC_FD_DIR);
    let dir_stat = m.room::<u8>(STAT_SIZE);
    let fd_stat = m.room::<u8>(STAT_SIZE);
    let byte = m.value(0u8);

    // `fork()`.
    let child = fork_tid(m.room(1), move || {
        reopen_after_setid(proc_fd_path.0, proc_fd_dir, dir_stat, fd_stat, byte)
    });
    assert!(child >= 0, "fork: errno={}", -child);

    // `open(FIFO_PATH, O_WRONLY)`: it returns when the child has opened the
    // other end of the FIFO.
    let writer_fd = ok(open(fifo, O_WRONLY));

    // `write(writer_fd, "X", 1)`.
    let x = m.value(b'X');
    let written = syscall(WRITE, &[writer_fd, x.0, 1]);
    assert_eq!(written, 1, "write: errno={}", -written);

    // `close(writer_fd)`.
    assert_eq!(syscall(CLOSE, &[writer_fd]), 0);

    // `waitpid(child, &status, 0)`.
    let status = m.value(0i32);
    assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
    let status = status.load();
    assert!(wifexited(status));
    assert_eq!(wexitstatus(status), 0);

    // `close(fifo_fd)` and `unlink(FIFO_PATH)`.
    assert_eq!(syscall(CLOSE, &[fifo_fd]), 0);
    assert_eq!(syscall(UNLINK, &[fifo]), 0);
}

pub fn main() {
    let mut m = User::new(0x8000);
    open_fifo_via_proc_fd_after_setid(&mut m);
    exit_group(0)
}
