//! Asterinas, `security/lsm/module_selection.c`: the files of Yama in
//! `/proc/sys/kernel` are there exactly when the `lsm=` parameter of the kernel
//! command line, if there is one, names `yama`. From `module_selection.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;

// Errors.
const ENOENT: isize = 2;

// `open` and `stat`.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const SIZEOF_STAT: usize = 144;
const ST_MODE: usize = 24;
const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;

const CMDLINE_BUFFER_SIZE: usize = 4096;

const CMDLINE_PATH: &str = "/proc/cmdline";
const YAMA_DIR_PATH: &str = "/proc/sys/kernel/yama";
const YAMA_PTRACE_SCOPE_PATH: &str = "/proc/sys/kernel/yama/ptrace_scope";

fn open_read_only(path: usize) -> isize {
    syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0])
}

/// `read_cmdline`: the kernel command line, in `cmdline`; returns its length.
fn read_cmdline(m: &mut User, cmdline: &mut [u8; CMDLINE_BUFFER_SIZE]) -> usize {
    let buffer = m.room::<u8>(CMDLINE_BUFFER_SIZE);
    let fd = ok(open_read_only(m.str(CMDLINE_PATH)));
    let len = ok(syscall(READ, &[fd, buffer.0, CMDLINE_BUFFER_SIZE - 1]));
    buffer.get(&mut cmdline[..len]);
    assert_eq!(syscall(CLOSE, &[fd]), 0);
    len
}

/// `isspace`.
fn is_space(byte: &u8) -> bool {
    matches!(byte, b' ' | b'\t'..=b'\r')
}

/// `trim`: `string` without the spaces around it.
fn trim(mut string: &[u8]) -> &[u8] {
    while let Some((first, rest)) = string.split_first() {
        if !is_space(first) {
            break;
        }
        string = rest;
    }
    while let Some((last, rest)) = string.split_last() {
        if !is_space(last) {
            break;
        }
        string = rest;
    }
    string
}

/// `find_effective_lsm_param`: the value of `lsm=` in `cmdline`. A parameter
/// that cannot be repeated has the value of its last occurrence.
fn find_effective_lsm_param(cmdline: &[u8]) -> Option<&[u8]> {
    // The command line is a C string: it ends at its first 0.
    cmdline
        .split(|&byte| byte == 0)
        .next()
        .unwrap_or_default()
        .split(|&byte| byte == b' ' || byte == b'\n')
        .filter_map(|token| token.strip_prefix(b"lsm="))
        // The value is copied to a buffer, which it must fit.
        .inspect(|value| assert!(value.len() < CMDLINE_BUFFER_SIZE))
        .last()
}

/// `module_list_contains`: whether the list, separated by commas, has the
/// module.
fn module_list_contains(list: &[u8], module_name: &[u8]) -> bool {
    // The list is copied to a buffer before it is split.
    assert!(list.len() < CMDLINE_BUFFER_SIZE);
    list.split(|&byte| byte == b',')
        .filter(|module| !module.is_empty())
        .any(|module| trim(module) == module_name)
}

fn expect_yama_enabled(m: &mut User) -> bool {
    let mut cmdline = [0; CMDLINE_BUFFER_SIZE];
    let len = read_cmdline(m, &mut cmdline);

    match find_effective_lsm_param(&cmdline[..len]) {
        None => true,
        Some(lsm_param) => module_list_contains(lsm_param, b"yama"),
    }
}

fn test_yama_procfs_visibility_follows_lsm_selection(m: &mut User) {
    let expect_yama = expect_yama_enabled(m);
    let statbuf = m.room::<u8>(SIZEOF_STAT);
    let dir = m.str(YAMA_DIR_PATH);
    let stat = || syscall(NEWFSTATAT, &[AT_FDCWD as usize, dir, statbuf.0, 0]);
    let ptrace_scope = m.str(YAMA_PTRACE_SCOPE_PATH);

    if expect_yama {
        assert_eq!(stat(), 0);
        assert_eq!(statbuf.field::<u32>(ST_MODE).load() & S_IFMT, S_IFDIR);
        let fd = ok(open_read_only(ptrace_scope));
        assert_eq!(syscall(CLOSE, &[fd]), 0);
    } else {
        assert_eq!(stat(), -ENOENT);
        assert_eq!(open_read_only(ptrace_scope), -ENOENT);
    }
}

pub fn main() {
    let mut m = User::new(0x8000);
    test_yama_procfs_visibility_follows_lsm_selection(&mut m);
    exit_group(0)
}
