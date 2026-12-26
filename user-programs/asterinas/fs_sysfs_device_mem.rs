//! Asterinas, `fs/sysfs/device/mem.c`: the memory devices `full`, `null`,
//! `random`, `urandom` and `zero` in sysfs. Each has its canonical directory
//! under `/sys/devices/virtual/mem`, a `subsystem` link to `/sys/class/mem` and
//! the link back, no `driver` and no `device` link, a `dev` attribute of mode
//! 0444 whose number `/sys/dev/char` leads back to the directory, and a node of
//! that number and mode 0666 in `/dev`.
//! From `fs/sysfs/device/mem.c` (`fs/sysfs/device/common.h`).
#![forbid(unsafe_code)]

use core::fmt::Display;

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const FSTAT: usize = 5;
const READLINK: usize = 89;
const OPENAT: usize = 257;
const NEWFSTATAT: usize = 262;

// The flags of the calls.
const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;
const AT_SYMLINK_NOFOLLOW: usize = 0x100;

// Errors.
const ENOENT: isize = 2;
const EINVAL: isize = 22;

// The bits of `st_mode`.
const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;
const S_IFCHR: u32 = 0o020_000;
const S_IFBLK: u32 = 0o060_000;
const S_IFREG: u32 = 0o100_000;
const S_IFLNK: u32 = 0o120_000;
const MODE_BITS: u32 = S_IFMT | 0o7777;

/// `struct stat` of the x86-64 ABI: 144 bytes.
const STAT_SIZE: usize = 144;
const ST_MODE: usize = 24;
const ST_RDEV: usize = 40;

/// The buffers: a path, the text of a link as `realpath` of glibc asks for it,
/// and the buffer of a stream of sysfs.
const PATH_SIZE: usize = 256;
const LINK_SIZE: usize = 1023;
const STREAM_BUFFER: usize = 4096;

/// What a device is expected to look like (`struct device_spec`).
struct DeviceSpec {
    /// Canonical path of the device directory under `/sys/devices`.
    path: &'static str,
    /// Target of the `subsystem` link; `None` requires the link to be absent.
    subsystem: Option<&'static str>,
    /// Target of the `driver` link, likewise.
    driver: Option<&'static str>,
    /// Target of the `device` link of a class device, likewise.
    device_link: Option<&'static str>,
    /// Attributes and their permission bits.
    attributes: &'static [(&'static str, u32)],
    /// The node in `/dev` and its mode.
    node: Option<(&'static str, u32)>,
}

const fn mem_device(path: &'static str, node: &'static str) -> DeviceSpec {
    DeviceSpec {
        path,
        subsystem: Some("/sys/class/mem"),
        driver: None,
        device_link: None,
        attributes: &[("dev", 0o444)],
        node: Some((node, S_IFCHR | 0o666)),
    }
}

/// `mem_devices`.
const MEM_DEVICES: [DeviceSpec; 5] = [
    mem_device("/sys/devices/virtual/mem/full", "/dev/full"),
    mem_device("/sys/devices/virtual/mem/null", "/dev/null"),
    mem_device("/sys/devices/virtual/mem/random", "/dev/random"),
    mem_device("/sys/devices/virtual/mem/urandom", "/dev/urandom"),
    mem_device("/sys/devices/virtual/mem/zero", "/dev/zero"),
];

/// `snprintf(path, .., ..)`: the text as a C string in user memory.
fn path_of(m: &mut User, text: impl Display) -> usize {
    let path = m.room::<u8>(PATH_SIZE);
    let len = put_text(path, text);
    path.at(len).store(0);
    path.0
}

/// `makedev` of `sys/sysmacros.h`.
fn makedev(major: u32, minor: u32) -> u64 {
    let (major, minor) = (u64::from(major), u64::from(minor));
    ((major & 0xfff) << 8) | ((major & !0xfff) << 32) | (minor & 0xff) | ((minor & !0xff) << 12)
}

/// `lstat(path, &st)`: the result, `st_mode` and `st_rdev`.
fn lstat(m: &mut User, path: usize) -> (isize, u32, u64) {
    let st = m.room::<u8>(STAT_SIZE);
    let r = syscall(
        NEWFSTATAT,
        &[AT_FDCWD as usize, path, st.0, AT_SYMLINK_NOFOLLOW],
    );
    (
        r,
        st.field::<u32>(ST_MODE).load(),
        st.field::<u64>(ST_RDEV).load(),
    )
}

/// `realpath(path, resolved)`, as the C library makes it: a `readlink` of every
/// component, which fails with `EINVAL` where the component is no link; the
/// text of a link takes the place of its component.
fn realpath(m: &mut User, path: usize, resolved: UPtr<u8>) {
    // What is left to resolve.
    let mut rest = [0u8; 2 * PATH_SIZE];
    let mut end = 0;
    loop {
        let byte = UPtr::<u8>::new(path).at(end).load();
        if byte == 0 {
            break;
        }
        rest[end] = byte;
        end += 1;
    }
    let link = m.room::<u8>(LINK_SIZE);
    let mut at = 0;
    let mut len = 0;
    loop {
        while at < end && rest[at] == b'/' {
            at += 1;
        }
        if at == end {
            break;
        }
        let start = at;
        while at < end && rest[at] != b'/' {
            at += 1;
        }
        match &rest[start..at] {
            b"." => {}
            b".." => {
                while len > 0 {
                    len -= 1;
                    if resolved.at(len).load() == b'/' {
                        break;
                    }
                }
            }
            component => {
                let parent = len;
                resolved.at(len).store(b'/');
                resolved.at(len + 1).put(component);
                len += 1 + component.len();
                resolved.at(len).store(0);
                let n = syscall(READLINK, &[resolved.0, link.0, LINK_SIZE]);
                if n < 0 {
                    assert_eq!(n, -EINVAL);
                    continue;
                }
                let n = n as usize;
                let mut spliced = [0u8; 2 * PATH_SIZE];
                link.get(&mut spliced[..n]);
                spliced[n..n + end - at].copy_from_slice(&rest[at..end]);
                end = n + end - at;
                at = 0;
                rest = spliced;
                len = if rest[0] == b'/' { 0 } else { parent };
            }
        }
    }
    if len == 0 {
        resolved.store(b'/');
        len = 1;
    }
    resolved.at(len).store(0);
}

/// `strcmp(string, expected) == 0`.
fn is_string(string: UPtr<u8>, expected: &str) -> bool {
    string.holds(expected.as_bytes()) && string.at(expected.len()).load() == 0
}

/// `check_absent`.
fn check_absent(m: &mut User, path: usize) {
    assert_eq!(lstat(m, path).0, -ENOENT);
}

/// `check_mode`.
fn check_mode(m: &mut User, path: usize, mode: u32) {
    let (r, st_mode, _) = lstat(m, path);
    assert_eq!(r, 0);
    assert_eq!(st_mode & MODE_BITS, mode);
}

/// `check_link`: `path` is a symbolic link whose canonical target is `target`.
fn check_link(m: &mut User, path: usize, target: &str) {
    let (r, mode, _) = lstat(m, path);
    assert_eq!(r, 0);
    assert_eq!(mode & S_IFMT, S_IFLNK);
    let resolved = m.room::<u8>(PATH_SIZE);
    realpath(m, path, resolved);
    assert!(is_string(resolved, target));
}

/// The last component of a path, `strrchr(path, '/') + 1`.
fn name_of(path: &str) -> &str {
    &path[path.rfind('/').map_or(0, |slash| slash + 1)..]
}

/// `check_subsystem`: the `subsystem` link and the link back under the bus or
/// class.
fn check_subsystem(m: &mut User, device: &str, subsystem: Option<&str>) {
    let path = path_of(m, format_args!("{device}/subsystem"));
    let Some(subsystem) = subsystem else {
        return check_absent(m, path);
    };
    check_link(m, path, subsystem);

    let mut members = "";
    if subsystem.starts_with("/sys/bus/") {
        members = "/devices";
    } else {
        assert!(subsystem.starts_with("/sys/class/"));
    }

    let path = path_of(m, format_args!("{subsystem}{members}/{}", name_of(device)));
    check_link(m, path, device);
}

/// `check_driver`: the `driver` link and the link back under the driver.
fn check_driver(m: &mut User, device: &str, driver: Option<&str>) {
    let path = path_of(m, format_args!("{device}/driver"));
    let Some(driver) = driver else {
        return check_absent(m, path);
    };
    check_link(m, path, driver);

    let path = path_of(m, format_args!("{driver}/{}", name_of(device)));
    check_link(m, path, device);
}

/// `check_device_link`: the `device` link of a class device.
fn check_device_link(m: &mut User, spec: &DeviceSpec) {
    // Bus devices may expose `device` as an attribute instead.
    if !spec
        .subsystem
        .is_some_and(|subsystem| subsystem.starts_with("/sys/class/"))
    {
        return;
    }

    let path = path_of(m, format_args!("{}/device", spec.path));
    match spec.device_link {
        None => check_absent(m, path),
        Some(target) => check_link(m, path, target),
    }
}

/// `%u` of `fscanf`, from `at` on: white space, then digits.
fn scan_number(text: UPtr<u8>, len: usize, at: &mut usize) -> Option<u32> {
    while *at < len && text.at(*at).load().is_ascii_whitespace() {
        *at += 1;
    }
    let mut value = None;
    while *at < len && text.at(*at).load().is_ascii_digit() {
        value = Some(value.unwrap_or(0) * 10 + u32::from(text.at(*at).load() - b'0'));
        *at += 1;
    }
    value
}

/// `check_node`: the `dev` attribute, the link under `/sys/dev` and the node.
fn check_node(m: &mut User, spec: &DeviceSpec) {
    let path = path_of(m, format_args!("{}/dev", spec.path));
    let Some((node, node_mode)) = spec.node else {
        return check_absent(m, path);
    };

    let (r, mode, _) = lstat(m, path);
    assert_eq!(r, 0);
    assert_eq!(mode & S_IFMT, S_IFREG);

    // The device number is read, since it may vary across kernels: `fopen`,
    // the `fstat` and `read` of `fscanf`, and `fclose`.
    let file = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    assert!(file >= 0);
    let st = m.room::<u8>(STAT_SIZE);
    syscall(FSTAT, &[file as usize, st.0]);
    let text = m.room::<u8>(STREAM_BUFFER);
    let read = syscall(READ, &[file as usize, text.0, STREAM_BUFFER]);
    syscall(CLOSE, &[file as usize]);
    let len = read.max(0) as usize;
    let mut at = 0;
    let major = scan_number(text, len, &mut at);
    let colon = at < len && text.at(at).load() == b':';
    at += 1;
    let minor = scan_number(text, len, &mut at);
    assert!(major.is_some() && colon && minor.is_some());
    let (major, minor) = (major.unwrap(), minor.unwrap());

    assert!(node_mode & S_IFMT == S_IFCHR || node_mode & S_IFMT == S_IFBLK);
    let kind = if node_mode & S_IFMT == S_IFBLK {
        "block"
    } else {
        "char"
    };
    let path = path_of(m, format_args!("/sys/dev/{kind}/{major}:{minor}"));
    check_link(m, path, spec.path);

    // The node against the specification and the number in sysfs.
    let node = m.str(node);
    let (r, mode, rdev) = lstat(m, node);
    assert_eq!(r, 0);
    assert_eq!(mode & MODE_BITS, node_mode);
    assert_eq!(rdev, makedev(major, minor));
}

/// `check_device`: the canonical path of the device, its links, its attributes
/// and its node.
fn check_device(m: &mut User, spec: &DeviceSpec) {
    // An existing directory at its canonical path under `/sys/devices`.
    assert!(spec.path.starts_with("/sys/devices/"));
    let path = m.str(spec.path);
    let (r, mode, _) = lstat(m, path);
    assert_eq!(r, 0);
    assert_eq!(mode & S_IFMT, S_IFDIR);
    let resolved = m.room::<u8>(PATH_SIZE);
    realpath(m, path, resolved);
    assert!(is_string(resolved, spec.path));

    check_subsystem(m, spec.path, spec.subsystem);
    check_driver(m, spec.path, spec.driver);
    check_device_link(m, spec);

    // Each attribute is a regular file with the expected permissions.
    for &(attribute, mode) in spec.attributes {
        let path = path_of(m, format_args!("{}/{attribute}", spec.path));
        check_mode(m, path, S_IFREG | mode);
    }

    check_node(m, spec);
}

/// `mem_devices`.
fn mem_devices(m: &mut User) {
    for spec in &MEM_DEVICES {
        // Each device starts with the user memory of the program unused.
        let mut scratch = *m;
        check_device(&mut scratch, spec);
    }
}

pub fn main() {
    let mut m = User::new(0x2_0000);
    mem_devices(&mut m);
    exit_group(0)
}
