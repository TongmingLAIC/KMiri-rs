//! DragonOS, `process/proc_vm_size.cc`: `ExecHelper`, the part of the test that
//! runs after an exec. It reports `VmSize` and `VmPeak` of its own address
//! space, then waits for the parent, which compares them with the files that it
//! opened before the exec. The program gets its arguments from
//! `/proc/self/cmdline`: a `main` here is not handed an `argv`.
#![forbid(unsafe_code)]

use kmiri_user::*;

const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const POLL: usize = 7;
const OPENAT: usize = 257;

const AT_FDCWD: usize = -100isize as usize;
const O_RDONLY: usize = 0;
const POLLIN: u16 = 1;
const EINTR: isize = 4;

const CAP: usize = 16384;

/// `ReadFile`: the file, in `buffer`; returns its length.
fn read_file(m: &mut User, path: &str, buffer: UPtr<u8>) -> usize {
    let path = m.str(path);
    let fd = ok(syscall(OPENAT, &[AT_FDCWD, path, O_RDONLY, 0]));
    let mut used = 0;
    loop {
        assert!(used + 1 < CAP, "the file is too long");
        let count = syscall(READ, &[fd, buffer.at(used).0, CAP - used - 1]);
        if count == -EINTR {
            continue;
        }
        if count == 0 {
            break;
        }
        used += ok(count);
    }
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    used
}

/// The number that `text` starts with, and what follows it.
fn number(text: &[u8]) -> (usize, &[u8]) {
    let digits = text.iter().take_while(|c| c.is_ascii_digit()).count();
    assert!(digits > 0);
    let value = text[..digits]
        .iter()
        .fold(0, |n, c| n * 10 + (c - b'0') as usize);
    (value, &text[digits..])
}

/// `ParseVmField`: the bytes of the line `key` of `status`, which are in kB.
fn vm_field(status: &[u8], key: &[u8]) -> usize {
    let value = status
        .split(|&c| c == b'\n')
        .find_map(|line| line.strip_prefix(key))
        .expect("status has no such field");
    let (kb, unit) = number(value.trim_ascii_start());
    assert_eq!(unit.trim_ascii_start(), b"kB");
    kb * 1024
}

/// `Transfer`, writing.
fn send(fd: usize, data: UPtr<u8>, length: usize) {
    let mut done = 0;
    while done < length {
        let n = syscall(WRITE, &[fd, data.at(done).0, length - done]);
        if n == -EINTR {
            continue;
        }
        assert!(n > 0);
        done += n as usize;
    }
}

/// `Transfer`, reading one byte: polls before the read.
fn receive_byte(m: &mut User, fd: usize) {
    let event = m.room::<u8>(8);
    let byte = m.room::<u8>(1);
    loop {
        event.field::<i32>(0).store(fd as i32);
        event.field::<u16>(4).store(POLLIN);
        event.field::<u16>(6).store(0);
        let ready = loop {
            let ready = syscall(POLL, &[event.0, 1, 5000]);
            if ready != -EINTR {
                break ready;
            }
        };
        assert!(ready > 0);
        let n = syscall(READ, &[fd, byte.0, 1]);
        if n != -EINTR {
            assert_eq!(n, 1);
            return;
        }
    }
}

pub fn main() {
    let mut m = User::new(0x5000);
    let data = m.room::<u8>(CAP);
    let mut text = [0; CAP];

    // `argv`: the name, `--proc-vm-size-exec`, and the two descriptors.
    let len = read_file(&mut m, "/proc/self/cmdline", data);
    data.get(&mut text[..len]);
    let mut argv = text[..len].split(|&c| c == 0).skip(1);
    assert_eq!(argv.next(), Some(&b"--proc-vm-size-exec"[..]));
    let (report, _) = number(argv.next().unwrap());
    let (control, _) = number(argv.next().unwrap());

    // The address space stays as it is from here on.
    let len = read_file(&mut m, "/proc/self/status", data);
    data.get(&mut text[..len]);
    let status = &text[..len];
    let snapshot = m.value([vm_field(status, b"VmSize:"), vm_field(status, b"VmPeak:")]);
    send(report, snapshot.field(0), 16);
    receive_byte(&mut m, control);
    exit_group(0)
}
