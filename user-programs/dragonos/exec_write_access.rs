//! DragonOS, `exec_write_access.cc`: a file cannot be executed while it is
//! open for writing, through a `dup` or a shared mapping too, and cannot be
//! opened for writing or truncated while it runs, until the last process that
//! runs it has exited; a memfd and an `O_TMPFILE` file that are still open count
//! as writers or not as Linux counts them; an `execve` that rejects the format
//! leaves no denial of writes behind; and a script is writable while its
//! interpreter runs.
//!
//! The C copies its own binary to `image` and executes the copy, which it tells
//! by its arguments to exit, or to keep running while the parent looks at it.
//! Here the binary that is copied and executed is a program of its own,
//! exec_write_image.rs.
//! From `exec_write_access.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const MMAP: usize = 9;
const MUNMAP: usize = 11;
const PWRITE64: usize = 18;
const DUP: usize = 32;
const EXECVE: usize = 59;
const WAIT4: usize = 61;
const FCNTL: usize = 72;
const TRUNCATE: usize = 76;
const RENAME: usize = 82;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const LINK: usize = 86;
const UNLINK: usize = 87;
const READLINK: usize = 89;
const FCHMOD: usize = 91;
const MOUNT: usize = 165;
const UMOUNT2: usize = 166;
const GETDENTS64: usize = 217;
const OPENAT: usize = 257;
const PIPE2: usize = 293;
const MEMFD_CREATE: usize = 319;

// The flags of the calls.
const AT_FDCWD: usize = -100isize as usize;
const O_RDONLY: usize = 0;
const O_WRONLY: usize = 1;
const O_RDWR: usize = 2;
const O_ACCMODE: isize = 3;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_TRUNC: usize = 0x200;
const O_NONBLOCK: usize = 0x800;
const O_DIRECTORY: usize = 0x10000;
const O_CLOEXEC: usize = 0x80000;
const O_TMPFILE: usize = 0x400000 | O_DIRECTORY;

const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_SHARED: usize = 1;

const MFD_CLOEXEC: usize = 1;
const MFD_ALLOW_SEALING: usize = 2;
const F_GETFL: usize = 3;
const F_ADD_SEALS: usize = 1033;
const F_SEAL_SEAL: usize = 0x1;
const F_SEAL_SHRINK: usize = 0x2;
const F_SEAL_GROW: usize = 0x4;
const F_SEAL_WRITE: usize = 0x8;
const F_SEAL_EXEC: usize = 0x20;

const SIGPIPE: usize = 13;
const SIG_IGN: usize = 1;
const SA_RESTART: usize = 0x1000_0000;

// The errors that the test expects.
const EPERM: isize = 1;
const EINTR: isize = 4;
const ENOEXEC: isize = 8;
const ETXTBSY: isize = 26;

const PATH_MAX: usize = 4096;
/// The block in which the test copies its binary.
const COPY_BLOCK: usize = 16384;
/// `struct stat` of the x86-64 ABI.
const STAT_SIZE: usize = 144;
/// The buffer of a `DIR` of the C library.
const DIR_BUFFER: usize = 32768;
/// `struct linux_dirent64`: the offsets of `d_reclen` and `d_name`.
const D_RECLEN: usize = 16;
const D_NAME: usize = 19;

/// `self_path`: the program that the test copies and executes.
const IMAGE_PROGRAM: &str = "/bin/exec_write_image";

/// The directory of a test (`mkdtemp`, with a fixed name) and what is in it.
const DIRECTORY: &str = "/tmp/exec-write-access-AAAAAA";
const IMAGE: &str = "/tmp/exec-write-access-AAAAAA/image";
const ALIAS: &str = "/tmp/exec-write-access-AAAAAA/alias";
const MERGED: &str = "/tmp/exec-write-access-AAAAAA/merged";
const MERGED_IMAGE: &str = "/tmp/exec-write-access-AAAAAA/merged/image";

/// What the whole program shares.
#[derive(Clone, Copy)]
struct Program {
    /// The address of `IMAGE_PROGRAM`.
    self_path: usize,
    /// Where `fork` has the child's number stored.
    tid: UPtr<u32>,
}

/// The members of the fixture `ExecWriteAccess`; -1 is a descriptor that is
/// closed, or a child that is not there.
struct Fixture {
    child: isize,
    memfd: isize,
    ready: [isize; 2],
    release: [isize; 2],
}

fn open(path: usize, flags: usize) -> isize {
    syscall(OPENAT, &[AT_FDCWD, path, flags])
}

fn open_mode(path: usize, flags: usize, mode: usize) -> isize {
    syscall(OPENAT, &[AT_FDCWD, path, flags, mode])
}

fn pipe(m: &mut User) -> [isize; 2] {
    let fds = m.value([-1i32; 2]);
    assert_eq!(syscall(PIPE2, &[fds.0, 0]), 0);
    fds.load().map(|fd| fd as isize)
}

/// `byte_io`: writes or reads one byte.
fn byte_io(m: &mut User, fd: isize, writing: bool) -> bool {
    let byte = m.value(b'R');
    let call = if writing { WRITE } else { READ };
    loop {
        let n = syscall(call, &[fd as usize, byte.0, 1]);
        if n != -EINTR {
            return n == 1;
        }
    }
}

/// `snprintf(.., "%d", n)`: the address of the string.
fn number(m: &mut User, n: isize) -> usize {
    let text = m.room::<u8>(24);
    let len = put_text(text, n);
    text.at(len).store(0);
    text.0
}

/// `"/proc/self/fd/" + std::to_string(fd)`.
fn procfd(m: &mut User, fd: usize) -> usize {
    let path = m.room::<u8>(32);
    let len = put_text(path, format_args!("/proc/self/fd/{fd}"));
    path.at(len).store(0);
    path.0
}

/// `ExecWriteAccess::SetUp`: the directory, the copy of the binary in it, and
/// the two pipes.
fn setup(m: &mut User, program: Program) -> Fixture {
    let directory = m.str(DIRECTORY);
    assert_eq!(syscall(MKDIR, &[directory, 0o700]), 0);
    let input = open(program.self_path, O_RDONLY);
    assert!(input >= 0);
    let image = m.str(IMAGE);
    let output = open_mode(image, O_WRONLY | O_CREAT | O_EXCL, 0o700);
    assert!(output >= 0);
    let (input, output) = (input as usize, output as usize);
    let buf = m.room::<u8>(COPY_BLOCK);
    let n = loop {
        let n = syscall(READ, &[input, buf.0, COPY_BLOCK]);
        if n <= 0 {
            break n;
        }
        let mut done = 0;
        while done < n {
            let written = syscall(
                WRITE,
                &[output, buf.at(done as usize).0, (n - done) as usize],
            );
            if written <= 0 {
                break;
            }
            done += written;
        }
        assert_eq!(done, n);
    };
    assert_eq!(n, 0);
    syscall(CLOSE, &[input]);
    syscall(CLOSE, &[output]);
    let ready = pipe(m);
    let release = pipe(m);
    Fixture {
        child: -1,
        memfd: -1,
        ready,
        release,
    }
}

/// `ExecWriteAccess::TearDown`, for the image at `image`.
fn teardown(m: &mut User, fixture: Fixture, image: &str) {
    for fd in fixture.release {
        if fd >= 0 {
            syscall(CLOSE, &[fd as usize]);
        }
    }
    if fixture.child > 0 {
        let status = m.room::<i32>(1);
        while syscall(WAIT4, &[fixture.child as usize, status.0, 0, 0]) == -EINTR {}
    }
    for fd in fixture.ready {
        if fd >= 0 {
            syscall(CLOSE, &[fd as usize]);
        }
    }
    if fixture.memfd >= 0 {
        syscall(CLOSE, &[fixture.memfd as usize]);
    }
    let alias = m.str(ALIAS);
    syscall(UNLINK, &[alias]);
    let image = m.str(image);
    syscall(UNLINK, &[image]);
    let directory = m.str(DIRECTORY);
    syscall(RMDIR, &[directory]);
}

/// The environment that `execl` passes on.
fn environment(m: &mut User) -> usize {
    let search = m.str("PATH=/bin:/usr/bin");
    let home = m.str("HOME=/root");
    m.value([search, home, 0]).0
}

/// `start`: executes `path` in a child, and returns when the image runs; with
/// `fork_then_exec`, when a child of it runs the image and it runs
/// `IMAGE_PROGRAM` itself.
fn start(m: &mut User, program: Program, fixture: &mut Fixture, fork_then_exec: bool, path: usize) {
    let (ready, release) = (fixture.ready, fixture.release);
    let option = m.str(if fork_then_exec {
        "--fork-image"
    } else {
        "--hold-image"
    });
    let output = number(m, ready[1]);
    let input = number(m, release[0]);
    let argv = m.value([path, option, output, input, program.self_path, 0]);
    let envp = environment(m);
    fixture.child = fork_tid(program.tid, move || {
        syscall(CLOSE, &[ready[0] as usize]);
        syscall(CLOSE, &[release[1] as usize]);
        let result = syscall(EXECVE, &[path, argv.0, envp]);
        (-result) as usize
    });
    assert!(fixture.child >= 0);
    syscall(CLOSE, &[ready[1] as usize]);
    fixture.ready[1] = -1;
    syscall(CLOSE, &[release[0] as usize]);
    fixture.release[0] = -1;
    assert!(byte_io(m, ready[0], false));
    if fork_then_exec {
        assert!(byte_io(m, ready[0], false));
    }
}

/// `finish`: lets the image exit, and waits for it.
fn finish(m: &mut User, fixture: &mut Fixture) {
    assert!(byte_io(m, fixture.release[1], true));
    let status = m.value(0i32);
    let child = fixture.child;
    assert_eq!(syscall(WAIT4, &[child as usize, status.0, 0, 0]), child);
    fixture.child = -1;
    assert_eq!(status.load() & 0x7f, 0);
    assert_eq!(status.load() >> 8 & 0xff, 0);
}

/// `exec_errno`: the `errno` of an `execve` of `path` in a child, 0 if it ran
/// the image, or -1.
fn exec_errno(m: &mut User, program: Program, path: usize) -> isize {
    let option = m.str("--exit-image");
    let argv = m.value([path, option, 0]);
    let envp = environment(m);
    let pid = fork_tid(program.tid, move || {
        let result = syscall(EXECVE, &[path, argv.0, envp]);
        (-result) as usize
    });
    if pid < 0 {
        return -1;
    }
    let status = m.value(0i32);
    if syscall(WAIT4, &[pid as usize, status.0, 0, 0]) != pid {
        return -1;
    }
    let status = status.load();
    if status & 0x7f != 0 {
        return -1;
    }
    (status >> 8 & 0xff) as isize
}

fn expect_open_error(path: usize, flags: usize) {
    assert_eq!(open(path, flags), -ETXTBSY);
}

fn expect_writable(m: &mut User) {
    let image = m.str(IMAGE);
    let fd = open(image, O_WRONLY);
    assert!(fd >= 0, "open: {}", -fd);
    syscall(CLOSE, &[fd as usize]);
}

/// `WritableDescriptionPreventsExecUntilLastClose`.
fn writable_description_prevents_exec_until_last_close(mut m: User, program: Program) {
    let fixture = setup(&mut m, program);
    let image = m.str(IMAGE);
    let fd = open(image, O_WRONLY | O_CLOEXEC);
    assert!(fd >= 0);
    let duplicate = syscall(DUP, &[fd as usize]);
    syscall(CLOSE, &[fd as usize]);
    assert_eq!(exec_errno(&mut m, program, image), ETXTBSY);
    syscall(CLOSE, &[duplicate as usize]);
    assert_eq!(exec_errno(&mut m, program, image), 0);
    teardown(&mut m, fixture, IMAGE);
}

/// `RunningImageRejectsWritesTruncateAndHardlinkAlias`.
fn running_image_rejects_writes_truncate_and_hardlink_alias(mut m: User, program: Program) {
    let mut fixture = setup(&mut m, program);
    let image = m.str(IMAGE);
    let alias = m.str(ALIAS);
    assert_eq!(syscall(LINK, &[image, alias]), 0);
    start(&mut m, program, &mut fixture, false, image);
    expect_open_error(image, O_WRONLY);
    expect_open_error(image, O_RDWR);
    expect_open_error(image, O_RDONLY | O_TRUNC);
    expect_open_error(alias, O_WRONLY);
    assert_eq!(syscall(TRUNCATE, &[image, 0]), -ETXTBSY);
    finish(&mut m, &mut fixture);
    expect_writable(&mut m);
    teardown(&mut m, fixture, IMAGE);
}

/// `ForkKeepsDenyAfterParentExecAndLastExitReleasesIt`.
fn fork_keeps_deny_after_parent_exec_and_last_exit_releases_it(mut m: User, program: Program) {
    let mut fixture = setup(&mut m, program);
    let image = m.str(IMAGE);
    // The exec'ed helper forks, then replaces its own image with the original
    // binary. Only its child retains the copied executable's mm.
    start(&mut m, program, &mut fixture, true, image);
    expect_open_error(image, O_WRONLY);
    finish(&mut m, &mut fixture);
    expect_writable(&mut m);
    teardown(&mut m, fixture, IMAGE);
}

/// `ProcMemReferenceDoesNotExtendExecutableDenyPastExit`.
fn proc_mem_reference_does_not_extend_executable_deny_past_exit(mut m: User, program: Program) {
    let mut fixture = setup(&mut m, program);
    let image = m.str(IMAGE);
    start(&mut m, program, &mut fixture, false, image);
    let mem_path = m.room::<u8>(32);
    let len = put_text(mem_path, format_args!("/proc/{}/mem", fixture.child));
    mem_path.at(len).store(0);
    let mem_fd = open(mem_path.0, O_RDONLY);
    assert!(mem_fd >= 0, "open: {}", -mem_fd);
    // Keep the external mm reference alive while the last task exits. Waiting
    // for the task, rather than closing /proc/pid/mem, must release exe deny.
    finish(&mut m, &mut fixture);
    expect_writable(&mut m);
    syscall(CLOSE, &[mem_fd as usize]);
    teardown(&mut m, fixture, IMAGE);
}

/// `SharedMappingKeepsWritableDescriptionAfterClose`.
fn shared_mapping_keeps_writable_description_after_close(mut m: User, program: Program) {
    let fixture = setup(&mut m, program);
    let image = m.str(IMAGE);
    let fd = open(image, O_RDWR);
    assert!(fd >= 0);
    let fd = fd as usize;
    let mapping = syscall(MMAP, &[0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0]);
    syscall(CLOSE, &[fd]);
    let mapping = ok(mapping);
    assert_eq!(exec_errno(&mut m, program, image), ETXTBSY);
    assert_eq!(syscall(MUNMAP, &[mapping, 4096]), 0);
    assert_eq!(exec_errno(&mut m, program, image), 0);
    teardown(&mut m, fixture, IMAGE);
}

/// `RejectedFormatReleasesTemporaryDeny`.
fn rejected_format_releases_temporary_deny(mut m: User, program: Program) {
    let fixture = setup(&mut m, program);
    let image = m.str(IMAGE);
    let fd = open(image, O_WRONLY | O_TRUNC);
    assert!(fd >= 0);
    let oops = m.bytes(b"oops");
    assert_eq!(syscall(WRITE, &[fd as usize, oops.0, 4]), 4);
    syscall(CLOSE, &[fd as usize]);
    assert_eq!(exec_errno(&mut m, program, image), ENOEXEC);
    expect_writable(&mut m);
    teardown(&mut m, fixture, IMAGE);
}

/// `clone_self_memfd`: the binary, copied into a memfd.
fn clone_self_memfd(m: &mut User, program: Program) -> usize {
    let source = open(program.self_path, O_RDONLY);
    assert!(source >= 0, "open: {}", -source);
    let source = source as usize;
    let name = m.str("exec-write-access");
    let fd = syscall(MEMFD_CREATE, &[name, MFD_ALLOW_SEALING | MFD_CLOEXEC]);
    assert!(fd >= 0, "memfd_create: {}", -fd);
    let fd = fd as usize;
    let buffer = m.room::<u8>(COPY_BLOCK);
    let n = loop {
        let n = syscall(READ, &[source, buffer.0, COPY_BLOCK]);
        if n <= 0 {
            break n;
        }
        let mut done = 0;
        while done < n {
            let written = syscall(
                WRITE,
                &[fd, buffer.at(done as usize).0, (n - done) as usize],
            );
            assert!(written > 0, "write: {}", -written);
            done += written;
        }
    };
    syscall(CLOSE, &[source]);
    assert!(n >= 0, "read: {}", -n);
    assert_eq!(syscall(FCHMOD, &[fd, 0o511]), 0);
    fd
}

/// `InternalMemfdExecAndProcfdReopenHaveDistinctWriteCounts`.
fn internal_memfd_exec_and_procfd_reopen(mut m: User, program: Program) {
    let mut fixture = setup(&mut m, program);
    let memfd = clone_self_memfd(&mut m, program);
    fixture.memfd = memfd as isize;
    let path = procfd(&mut m, memfd);
    let flags = ok(syscall(FCNTL, &[memfd, F_GETFL])) as isize;
    assert_eq!(flags & O_ACCMODE, O_RDWR as isize);

    // Linux alloc_file_pseudo() leaves the initial O_RDWR fd open while exec
    // succeeds. A fresh path open through procfs must still count as a writer.
    assert_eq!(exec_errno(&mut m, program, path), 0);
    let reopened = open(path, O_RDWR);
    assert!(reopened >= 0, "open: {}", -reopened);
    assert_eq!(exec_errno(&mut m, program, path), ETXTBSY);
    assert_eq!(syscall(CLOSE, &[reopened as usize]), 0);
    assert_eq!(exec_errno(&mut m, program, path), 0);

    // Match runc's sealing order without closing the original writable fd.
    assert_eq!(syscall(FCNTL, &[memfd, F_ADD_SEALS, F_SEAL_EXEC]), 0);
    let seals = F_SEAL_SEAL | F_SEAL_SHRINK | F_SEAL_GROW | F_SEAL_WRITE;
    assert_eq!(syscall(FCNTL, &[memfd, F_ADD_SEALS, seals]), 0);
    let byte = m.bytes(b"x");
    assert_eq!(syscall(PWRITE64, &[memfd, byte.0, 1, 0]), -EPERM);
    assert_eq!(exec_errno(&mut m, program, path), 0);

    start(&mut m, program, &mut fixture, false, path);
    assert_eq!(open(path, O_RDWR), -ETXTBSY);
    finish(&mut m, &mut fixture);
    teardown(&mut m, fixture, IMAGE);
}

/// `OpenTmpfileStillCountsAsPathWriter`.
fn open_tmpfile_still_counts_as_path_writer(mut m: User, program: Program) {
    let fixture = setup(&mut m, program);
    // `O_TMPFILE` is opened via a directory path, unlike a memfd.
    let directory = m.str(DIRECTORY);
    let fd = open_mode(directory, O_TMPFILE | O_RDWR, 0o700);
    assert!(fd >= 0, "open: {}", -fd);
    let path = procfd(&mut m, fd as usize);
    assert_eq!(exec_errno(&mut m, program, path), ETXTBSY);
    assert_eq!(syscall(CLOSE, &[fd as usize]), 0);
    teardown(&mut m, fixture, IMAGE);
}

/// `ScriptIsWritableWhileItsInterpreterRuns`.
fn script_is_writable_while_its_interpreter_runs(mut m: User, program: Program) {
    let mut fixture = setup(&mut m, program);
    // Use the image program itself as a shebang interpreter; no shell dependency.
    let image = m.str(IMAGE);
    let fd = open(image, O_WRONLY | O_TRUNC);
    assert!(fd >= 0);
    let script = m.room::<u8>(64);
    let len = put_text(script, format_args!("#!{IMAGE_PROGRAM} --script-image\n"));
    assert_eq!(syscall(WRITE, &[fd as usize, script.0, len]), len as isize);
    syscall(CLOSE, &[fd as usize]);
    start(&mut m, program, &mut fixture, false, image);
    expect_writable(&mut m);
    finish(&mut m, &mut fixture);
    teardown(&mut m, fixture, IMAGE);
}

/// `remove_tree`: unlinks the file at `path`, or empties the directory and
/// removes it.
fn remove_tree(mut m: User, path: UPtr<u8>, len: usize) {
    let fd = open(path.0, O_RDONLY | O_NONBLOCK | O_CLOEXEC | O_DIRECTORY);
    if fd < 0 {
        syscall(UNLINK, &[path.0]);
        return;
    }
    let fd = fd as usize;
    // `opendir` looks at what it has opened.
    let stat = m.room::<u8>(STAT_SIZE);
    syscall(FSTAT, &[fd, stat.0]);
    let entries = m.room::<u8>(DIR_BUFFER);
    loop {
        let n = syscall(GETDENTS64, &[fd, entries.0, DIR_BUFFER]);
        if n <= 0 {
            break;
        }
        let mut at = 0;
        while at < n as usize {
            let entry = entries.at(at);
            let name = entry.at(D_NAME);
            if !name.holds(b".\0") && !name.holds(b"..\0") {
                // `path + "/" + entry->d_name`, in memory of its own.
                let mut own = m;
                let child = own.room::<u8>(PATH_MAX);
                let mut bytes = [0u8; PATH_MAX];
                path.get(&mut bytes[..len]);
                bytes[len] = b'/';
                let mut end = len + 1;
                while name.at(end - len - 1).load() != 0 {
                    bytes[end] = name.at(end - len - 1).load();
                    end += 1;
                }
                child.put(&bytes[..end + 1]);
                remove_tree(own, child, end);
            }
            at += entry.field::<u16>(D_RECLEN).load() as usize;
        }
    }
    syscall(CLOSE, &[fd]);
    syscall(RMDIR, &[path.0]);
}

/// `OverlayExecWriteAccess.SharedMappingExecFollowsOverlayDescriptionLifetime`.
fn shared_mapping_exec_follows_overlay_description_lifetime(mut m: User, program: Program) {
    let fixture = setup(&mut m, program);
    for name in [
        "/tmp/exec-write-access-AAAAAA/lower",
        "/tmp/exec-write-access-AAAAAA/upper",
        "/tmp/exec-write-access-AAAAAA/work",
        MERGED,
    ] {
        let name = m.str(name);
        assert_eq!(syscall(MKDIR, &[name, 0o700]), 0);
    }
    let image = m.str(IMAGE);
    let upper = m.str("/tmp/exec-write-access-AAAAAA/upper/image");
    assert_eq!(syscall(RENAME, &[image, upper]), 0);
    let merged = m.str(MERGED);
    let overlay = m.str("overlay");
    let options = m.str(
        "lowerdir=/tmp/exec-write-access-AAAAAA/lower,\
         upperdir=/tmp/exec-write-access-AAAAAA/upper,\
         workdir=/tmp/exec-write-access-AAAAAA/work",
    );
    assert_eq!(syscall(MOUNT, &[overlay, merged, overlay, 0, options]), 0);
    let image = m.str(MERGED_IMAGE);

    let fd = open(image, O_RDWR);
    assert!(fd >= 0, "open: {}", -fd);
    let fd = fd as usize;
    let mapping = syscall(MMAP, &[0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0]);
    if mapping < 0 {
        syscall(CLOSE, &[fd]);
    }
    let mapping = ok(mapping);
    assert_eq!(exec_errno(&mut m, program, image), ETXTBSY);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    // Linux overlay mmap retains the backing file, not the outer writable
    // description used for overlay executable write exclusion.
    assert_eq!(exec_errno(&mut m, program, image), 0);
    assert_eq!(syscall(MUNMAP, &[mapping, 4096]), 0);
    assert_eq!(exec_errno(&mut m, program, image), 0);

    // `OverlayExecWriteAccess::TearDown`.
    assert_eq!(syscall(UMOUNT2, &[merged, 0]), 0);
    teardown(&mut m, fixture, MERGED_IMAGE);
    let directory = m.room::<u8>(PATH_MAX);
    directory.put(DIRECTORY.as_bytes());
    directory.at(DIRECTORY.len()).store(0);
    remove_tree(m, directory, DIRECTORY.len());
}

pub fn main() {
    // In an installed DragonOS a script has done this before the test starts.
    if cfg!(miri) {
        init::dragonos_tmp();
    }
    let mut m = User::new(0x80000);

    // A failed exec must be reported as a test failure, not kill the runner.
    let action = m.room::<[usize; 4]>(1);
    let old = m.room::<[usize; 4]>(1);
    sigaction(
        SIGPIPE,
        action,
        SIG_IGN,
        SA_RESTART,
        1 << (SIGPIPE - 1),
        old.0,
    );
    // The C finds its own binary this way; here the image is `IMAGE_PROGRAM`.
    let exe = m.str("/proc/self/exe");
    let path = m.room::<u8>(PATH_MAX);
    assert!(syscall(READLINK, &[exe, path.0, PATH_MAX - 1]) >= 0);
    let program = Program {
        self_path: m.str(IMAGE_PROGRAM),
        tid: m.room(1),
    };

    // Every test works in a copy of the allocator, so they reuse its memory.
    writable_description_prevents_exec_until_last_close(m, program);
    running_image_rejects_writes_truncate_and_hardlink_alias(m, program);
    fork_keeps_deny_after_parent_exec_and_last_exit_releases_it(m, program);
    proc_mem_reference_does_not_extend_executable_deny_past_exit(m, program);
    shared_mapping_keeps_writable_description_after_close(m, program);
    rejected_format_releases_temporary_deny(m, program);
    internal_memfd_exec_and_procfd_reopen(m, program);
    open_tmpfile_still_counts_as_path_writer(m, program);
    script_is_writable_while_its_interpreter_runs(m, program);
    shared_mapping_exec_follows_overlay_description_lifetime(m, program);
    exit_group(0)
}
