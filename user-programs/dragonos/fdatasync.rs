//! DragonOS, `fdatasync.cc`: `fdatasync` writes a regular file out and leaves
//! its descriptor's offset where it was, and it works on a directory; a closed
//! descriptor and an `O_PATH` descriptor are refused with `EBADF`, and both
//! ends of a pipe and of a socket pair with `EINVAL`. `fsync` refuses an
//! `O_PATH` descriptor with `EBADF` too.
//! From `fdatasync.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const WRITE: usize = 1;
const CLOSE: usize = 3;
const LSEEK: usize = 8;
const FSYNC: usize = 74;
const FDATASYNC: usize = 75;
const UNLINK: usize = 87;
const OPENAT: usize = 257;
const PIPE2: usize = 293;
const SOCKETPAIR: usize = 53;

// The flags of `open` and `lseek`, and the errors.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_DIRECTORY: usize = 0x1_0000;
const O_PATH: usize = 0x20_0000;
const SEEK_SET: usize = 0;
const SEEK_CUR: usize = 1;
const EBADF: isize = 9;
const EINVAL: isize = 22;

// The domain and type of the socket pair.
const AF_UNIX: usize = 1;
const SOCK_STREAM: usize = 1;

/// `char tmpl[] = "/tmp/dunitest_fdatasync_XXXXXX"` of `TempFile`, with the
/// fixed name `AAAAAA`.
const TMP: &str = "/tmp/dunitest_fdatasync_AAAAAA";

/// `kData` of `write_test_data`.
const DATA: &[u8] = b"DragonOS fdatasync dunitest data\n";

/// `TempFile`: the file that `mkstemp` makes, closed and unlinked when it goes
/// out of scope.
struct TempFile {
    fd: isize,
    /// `path_`: the name that `mkstemp` wrote into `tmpl`, if it made the file.
    path: Option<UPtr<u8>>,
}

impl TempFile {
    /// `TempFile()`: `mkstemp` of the fixed name is one `openat`.
    fn new(m: &mut User) -> Self {
        let path = m.str(TMP);
        let fd = syscall(
            OPENAT,
            &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_EXCL, 0o600],
        );
        TempFile {
            fd,
            path: if fd >= 0 { Some(UPtr::new(path)) } else { None },
        }
    }

    /// `valid()`.
    fn valid(&self) -> bool {
        self.fd >= 0
    }

    /// `fd()`.
    fn fd(&self) -> usize {
        self.fd as usize
    }

    /// `path()`.
    fn path(&self) -> UPtr<u8> {
        self.path.expect("mkstemp failed")
    }

    /// `write_test_data()`: what `write` returned.
    fn write_test_data(&self, m: &mut User) -> isize {
        let data = m.bytes(DATA);
        syscall(WRITE, &[self.fd(), data.0, DATA.len()])
    }

    /// `close_fd()`.
    fn close_fd(&mut self) -> isize {
        let fd = self.fd;
        self.fd = -1;
        syscall(CLOSE, &[fd as usize])
    }
}

impl Drop for TempFile {
    /// `~TempFile()`.
    fn drop(&mut self) {
        if self.fd >= 0 {
            syscall(CLOSE, &[self.fd as usize]);
        }
        if let Some(path) = self.path {
            syscall(UNLINK, &[path.0]);
        }
    }
}

/// `ExpectFdatasyncErrno`: `fdatasync` on `fd` fails with `expected`.
fn expect_fdatasync_errno(fd: usize, expected: isize) {
    let result = syscall(FDATASYNC, &[fd]);
    assert_eq!(result, -expected, "got errno={}", -result);
}

/// `Fdatasync.TempFileSucceedsAndPreservesOffset`.
fn temp_file_succeeds_and_preserves_offset(m: &mut User) {
    let file = TempFile::new(m);
    assert!(file.valid(), "mkstemp failed: errno={}", -file.fd);
    let written = file.write_test_data(m);
    assert_eq!(
        written,
        DATA.len() as isize,
        "write failed: errno={}",
        -written
    );
    assert_eq!(syscall(LSEEK, &[file.fd(), 3, SEEK_SET]), 3);
    assert_eq!(syscall(FDATASYNC, &[file.fd()]), 0);
    assert_eq!(syscall(LSEEK, &[file.fd(), 0, SEEK_CUR]), 3);
}

/// `Fdatasync.TempDirSucceeds`.
fn temp_dir_succeeds(m: &mut User) {
    let dir_fd = syscall(
        OPENAT,
        &[AT_FDCWD as usize, m.str("/tmp"), O_RDONLY | O_DIRECTORY, 0],
    );
    assert!(dir_fd >= 0, "open directory failed: errno={}", -dir_fd);
    assert_eq!(syscall(FDATASYNC, &[dir_fd as usize]), 0);
    syscall(CLOSE, &[dir_fd as usize]);
}

/// `Fdatasync.InvalidFdReturnsEbadf`.
fn invalid_fd_returns_ebadf(m: &mut User) {
    let mut file = TempFile::new(m);
    assert!(file.valid(), "mkstemp failed: errno={}", -file.fd);
    let fd = file.fd();
    assert_eq!(file.close_fd(), 0);
    expect_fdatasync_errno(fd, EBADF);
}

/// `Fdatasync.OPathFdReturnsEbadf`.
fn fdatasync_o_path_fd_returns_ebadf(m: &mut User) {
    let file = TempFile::new(m);
    assert!(file.valid(), "mkstemp failed: errno={}", -file.fd);
    let path = file.path();
    let path_fd = syscall(OPENAT, &[AT_FDCWD as usize, path.0, O_PATH, 0]);
    assert!(path_fd >= 0, "open O_PATH failed: errno={}", -path_fd);
    expect_fdatasync_errno(path_fd as usize, EBADF);
    syscall(CLOSE, &[path_fd as usize]);
}

/// `Fdatasync.PipeReturnsEinval`.
fn pipe_returns_einval(m: &mut User) {
    let pipefd = m.value([-1i32; 2]);
    let made = syscall(PIPE2, &[pipefd.0, 0]);
    assert_eq!(made, 0, "pipe failed: errno={}", -made);
    let [read_end, write_end] = pipefd.load();
    expect_fdatasync_errno(read_end as usize, EINVAL);
    expect_fdatasync_errno(write_end as usize, EINVAL);
    syscall(CLOSE, &[read_end as usize]);
    syscall(CLOSE, &[write_end as usize]);
}

/// `Fdatasync.SocketPairReturnsEinval`.
fn socket_pair_returns_einval(m: &mut User) {
    let fds = m.value([-1i32; 2]);
    let made = syscall(SOCKETPAIR, &[AF_UNIX, SOCK_STREAM, 0, fds.0]);
    assert_eq!(made, 0, "socketpair failed: errno={}", -made);
    let [first, second] = fds.load();
    expect_fdatasync_errno(first as usize, EINVAL);
    expect_fdatasync_errno(second as usize, EINVAL);
    syscall(CLOSE, &[first as usize]);
    syscall(CLOSE, &[second as usize]);
}

/// `Fsync.OPathFdReturnsEbadf`.
fn fsync_o_path_fd_returns_ebadf(m: &mut User) {
    let file = TempFile::new(m);
    assert!(file.valid(), "mkstemp failed: errno={}", -file.fd);
    let path = file.path();
    let path_fd = syscall(OPENAT, &[AT_FDCWD as usize, path.0, O_PATH, 0]);
    assert!(path_fd >= 0, "open O_PATH failed: errno={}", -path_fd);
    let result = syscall(FSYNC, &[path_fd as usize]);
    assert_eq!(result, -EBADF, "got errno={}", -result);
    syscall(CLOSE, &[path_fd as usize]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    temp_file_succeeds_and_preserves_offset(&mut m);
    temp_dir_succeeds(&mut m);
    invalid_fd_returns_ebadf(&mut m);
    fdatasync_o_path_fd_returns_ebadf(&mut m);
    pipe_returns_einval(&mut m);
    socket_pair_returns_einval(&mut m);
    fsync_o_path_fd_returns_ebadf(&mut m);
    exit_group(0)
}
