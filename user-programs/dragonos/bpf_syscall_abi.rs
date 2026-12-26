//! What `bpf()` does with the `union bpf_attr` that `bpf_syscall_abi.cc` gives
//! it: a query of a descriptor that is not a cgroup gives `EBADF`; a size
//! beyond the bytes that the kernel knows gives `E2BIG` when the tail is not
//! zero, and a size of zero never dereferences a null pointer; a short input
//! still gets the fixed output fields written, and a field in a read-only page
//! gives `EFAULT` after they are written; a cgroup directory that was removed
//! gives `ENOENT`; the other commands and the unsupported map types give an
//! error instead of a panic; and a map of type array is still made.
//! From `bpf_syscall_abi.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const GETPID: usize = 39;
const MKDIR: usize = 83;
const RMDIR: usize = 84;
const CAPGET: usize = 125;
const BPF: usize = 321;
const OPENAT: usize = 257;

const AT_FDCWD: usize = -100isize as usize;

// The `errno`s.
const EPERM: isize = 1;
const ENOENT: isize = 2;
const E2BIG: isize = 7;
const EBADF: isize = 9;
const EACCES: isize = 13;
const EFAULT: isize = 14;
const EINVAL: isize = 22;

// The flags of `open` (`fcntl.h`).
const O_RDONLY: usize = 0;
const O_DIRECTORY: usize = 0x10000;
const O_CLOEXEC: usize = 0x80000;

// The flags of `mmap` and `mprotect` (`sys/mman.h`).
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 2;
const MAP_ANONYMOUS: usize = 0x20;
const PAGE_SIZE: usize = 4096;

// `enum bpf_cmd`.
const BPF_MAP_CREATE: usize = 0;
const BPF_PROG_ATTACH: usize = 8;
const BPF_PROG_QUERY: usize = 16;
const BPF_MAP_LOOKUP_BATCH: usize = 24;

// `enum bpf_attach_type`.
const BPF_CGROUP_DEVICE: u32 = 6;
const BPF_TRACE_RAW_TP: u32 = 23;
const BPF_LSM_CGROUP: u32 = 43;

// `enum bpf_map_type`.
const BPF_MAP_TYPE_ARRAY: u32 = 2;
const BPF_MAP_TYPE_RINGBUF: u32 = 27;

// `BPF_F_QUERY_EFFECTIVE`.
const BPF_F_QUERY_EFFECTIVE: u32 = 1;

/// `union bpf_attr`: 168 bytes as the binding that the test is built with has
/// it, of which the kernel knows the first 144.
const ATTR_SIZE: usize = 168;
const KNOWN_SIZE: usize = 144;

// The offsets of the fields of `union bpf_attr` that the test sets.
const MAP_TYPE: usize = 0;
const KEY_SIZE: usize = 4;
const VALUE_SIZE: usize = 8;
const MAX_ENTRIES: usize = 12;

const QUERY_TARGET_FD: usize = 0;
const QUERY_ATTACH_TYPE: usize = 4;
const QUERY_FLAGS: usize = 8;
const QUERY_ATTACH_FLAGS: usize = 12;
const QUERY_PROG_IDS: usize = 16;
const QUERY_PROG_CNT: usize = 24;
const QUERY_PROG_ATTACH_FLAGS: usize = 32;
const QUERY_LINK_IDS: usize = 40;
const QUERY_REVISION: usize = 56;

/// `offsetof(union bpf_attr, query.attach_flags)`: the size of the input of
/// `BPF_PROG_QUERY` that reaches `attach_flags`.
const QUERY_INPUT_SIZE: usize = QUERY_ATTACH_FLAGS;

// `capget`'s `__user_cap_header_struct` and the `__user_cap_data_struct`s.
const CAP_VERSION_3: u32 = 0x2008_0522;
const CAP_NET_ADMIN: u32 = 12;
const CAP_DATA_SIZE: usize = 24;

/// `Query(attr, size)`: `bpf(BPF_PROG_QUERY, attr, size)`.
fn query(attr: UPtr<u8>, size: usize) -> isize {
    syscall(BPF, &[BPF_PROG_QUERY, attr.0, size])
}

/// A `union bpf_attr` of 168 zero bytes.
fn zero_attr(m: &mut User) -> UPtr<u8> {
    let attr = m.room::<u8>(ATTR_SIZE);
    attr.put(&[0u8; ATTR_SIZE]);
    attr
}

/// `InvalidDeviceQuery()`: a zero `union bpf_attr` with `target_fd` `-1` and
/// `attach_type` `BPF_CGROUP_DEVICE`.
fn invalid_device_query(m: &mut User) -> UPtr<u8> {
    let attr = zero_attr(m);
    attr.field::<u32>(QUERY_TARGET_FD).store(u32::MAX);
    attr.field::<u32>(QUERY_ATTACH_TYPE)
        .store(BPF_CGROUP_DEVICE);
    attr
}

/// `std::memcpy(dst, &attr, sizeof(attr))`.
fn copy_attr(dst: UPtr<u8>, src: UPtr<u8>) {
    let mut bytes = [0u8; ATTR_SIZE];
    src.get(&mut bytes);
    dst.put(&bytes);
}

/// `HasNetAdmin()`.
fn has_net_admin(m: &mut User) -> bool {
    let header = m.value([CAP_VERSION_3, 0]);
    let data = m.bytes(&[0u8; CAP_DATA_SIZE]);
    if syscall(CAPGET, &[header.0, data.0]) != 0 {
        return false;
    }
    data.field::<u32>(0).load() & (1 << CAP_NET_ADMIN) != 0
}

fn invalid_fd_with_native_and_extended_size(m: &mut User) {
    if !has_net_admin(m) {
        skip("there is no CAP_NET_ADMIN");
        return;
    }
    let attr = invalid_device_query(m);
    assert_eq!(query(attr, ATTR_SIZE), -EBADF);

    let wide = m.room::<u8>(512);
    wide.put(&[0u8; 512]);
    copy_attr(wide, attr);
    assert_eq!(query(wide, 512), -EBADF);
}

fn unknown_tail_must_be_zero(m: &mut User) {
    let attr = invalid_device_query(m);
    let wide = m.room::<u8>(512);
    wide.put(&[0u8; 512]);
    copy_attr(wide, attr);
    // Linux 6.6 knows 144 bytes; the binding has later fields, and byte 144 is
    // still unknown input.
    wide.at(KNOWN_SIZE).store(1u8);
    assert_eq!(query(wide, 152), -E2BIG);
    wide.at(KNOWN_SIZE).store(0u8);
    wide.at(511).store(1u8);
    assert_eq!(query(wide, 512), -E2BIG);
    assert_eq!(query(UPtr::new(0), 4097), -E2BIG);
}

fn zero_sized_null_attribute_does_not_fault_kernel() {
    // The syscall may report an ordinary error after zero-initializing attr;
    // the invariant is that size=0 never dereferences a null pointer.
    assert!(query(UPtr::new(0), 0) < 0);
}

fn invalid_and_non_cgroup_file_descriptors(m: &mut User) {
    if !has_net_admin(m) {
        skip("there is no CAP_NET_ADMIN");
        return;
    }
    let fd = ok(syscall(
        OPENAT,
        &[AT_FDCWD, m.str("/dev/null"), O_RDONLY | O_CLOEXEC, 0],
    ));
    let attr = invalid_device_query(m);
    attr.field::<u32>(QUERY_TARGET_FD).store(fd as u32);
    assert_eq!(query(attr, ATTR_SIZE), -EBADF);
    syscall(CLOSE, &[fd]);

    let cgroup_file = syscall(
        OPENAT,
        &[
            AT_FDCWD,
            m.str("/sys/fs/cgroup/cgroup.controllers"),
            O_RDONLY | O_CLOEXEC,
            0,
        ],
    );
    if cgroup_file >= 0 {
        attr.field::<u32>(QUERY_TARGET_FD).store(cgroup_file as u32);
        assert_eq!(query(attr, ATTR_SIZE), -EBADF);
        syscall(CLOSE, &[cgroup_file as usize]);
    }
}

fn empty_cgroup_query_and_flags_validation(m: &mut User) {
    if !has_net_admin(m) {
        skip("there is no CAP_NET_ADMIN");
        return;
    }
    let fd = syscall(
        OPENAT,
        &[
            AT_FDCWD,
            m.str("/sys/fs/cgroup"),
            O_RDONLY | O_DIRECTORY | O_CLOEXEC,
            0,
        ],
    );
    if fd < 0 {
        skip("there is no cgroup2 mount");
        return;
    }
    let fd = fd as u32;
    let attr = invalid_device_query(m);
    attr.field::<u32>(QUERY_TARGET_FD).store(fd);
    attr.field::<u32>(QUERY_FLAGS).store(BPF_F_QUERY_EFFECTIVE);
    attr.field::<u32>(QUERY_ATTACH_FLAGS).store(123);
    assert_eq!(query(attr, ATTR_SIZE), 0);
    assert_eq!(attr.field::<u32>(QUERY_ATTACH_FLAGS).load(), 0);

    attr.field::<u64>(QUERY_LINK_IDS).store(123);
    attr.field::<u64>(QUERY_REVISION).store(456);
    assert_eq!(query(attr, ATTR_SIZE), 0);
    attr.field::<u64>(QUERY_LINK_IDS).store(0);
    attr.field::<u64>(QUERY_REVISION).store(0);

    attr.field::<u64>(QUERY_PROG_ATTACH_FLAGS).store(1);
    assert_eq!(query(attr, ATTR_SIZE), -EINVAL);

    attr.field::<u64>(QUERY_PROG_ATTACH_FLAGS).store(0);
    attr.field::<u32>(QUERY_ATTACH_TYPE).store(BPF_LSM_CGROUP);
    attr.field::<u32>(QUERY_FLAGS).store(0);
    let prog_id = m.value(0u32);
    attr.field::<u32>(QUERY_PROG_CNT).store(1);
    attr.field::<u64>(QUERY_PROG_IDS).store(prog_id.0 as u64);
    assert_eq!(query(attr, ATTR_SIZE), -EINVAL);

    attr.field::<u32>(QUERY_ATTACH_TYPE).store(BPF_TRACE_RAW_TP);
    assert_eq!(query(attr, ATTR_SIZE), -EINVAL);
    syscall(CLOSE, &[fd as usize]);
}

/// The page size is a constant of the program, so the check of `sysconf` is
/// left out.
fn short_input_still_writes_fixed_output_fields(m: &mut User) {
    if !has_net_admin(m) {
        skip("there is no CAP_NET_ADMIN");
        return;
    }
    let fd = syscall(
        OPENAT,
        &[
            AT_FDCWD,
            m.str("/sys/fs/cgroup"),
            O_RDONLY | O_DIRECTORY | O_CLOEXEC,
            0,
        ],
    );
    if fd < 0 {
        skip("there is no cgroup2 mount");
        return;
    }
    let fd = fd as u32;
    let attr = invalid_device_query(m);
    attr.field::<u32>(QUERY_TARGET_FD).store(fd);
    attr.field::<u32>(QUERY_FLAGS).store(BPF_F_QUERY_EFFECTIVE);
    attr.field::<u32>(QUERY_ATTACH_FLAGS).store(123);
    assert_eq!(query(attr, QUERY_INPUT_SIZE), 0);
    assert_eq!(attr.field::<u32>(QUERY_ATTACH_FLAGS).load(), 0);

    // `attach_flags` lies in a writable page and `prog_cnt` in a read-only one.
    let pages = ok(syscall(
        MMAP,
        &[
            0,
            2 * PAGE_SIZE,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    assert_eq!(
        syscall(MPROTECT, &[pages + PAGE_SIZE, PAGE_SIZE, PROT_READ]),
        0
    );
    let raw = UPtr::<u8>::new(pages + PAGE_SIZE - 20);
    raw.field::<u32>(QUERY_TARGET_FD).store(fd);
    raw.field::<u32>(QUERY_ATTACH_TYPE).store(BPF_CGROUP_DEVICE);
    raw.field::<u32>(QUERY_ATTACH_FLAGS).store(123);
    assert_eq!(query(raw, QUERY_INPUT_SIZE), -EFAULT);
    assert_eq!(raw.field::<u32>(QUERY_ATTACH_FLAGS).load(), 0);
    syscall(MUNMAP, &[pages, 2 * PAGE_SIZE]);
    syscall(CLOSE, &[fd as usize]);
}

fn other_commands_never_panic(m: &mut User) {
    let attr = zero_attr(m);
    assert_eq!(syscall(BPF, &[0x7fff_ffff, attr.0, ATTR_SIZE]), -EINVAL);
    assert!(syscall(BPF, &[BPF_PROG_ATTACH, attr.0, ATTR_SIZE]) < 0);
    assert!(syscall(BPF, &[BPF_MAP_LOOKUP_BATCH, attr.0, ATTR_SIZE]) < 0);
}

fn deleted_cgroup_directory_is_offline(m: &mut User) {
    if !has_net_admin(m) {
        skip("there is no CAP_NET_ADMIN");
        return;
    }
    let pid = syscall(GETPID, &[]);
    let path = m.room::<u8>(64);
    let len = put_text(path, format_args!("/sys/fs/cgroup/dkc004-{pid}"));
    path.at(len).store(0u8);
    if syscall(MKDIR, &[path.0, 0o755]) != 0 {
        skip("cannot create a test cgroup");
        return;
    }
    let fd = syscall(
        OPENAT,
        &[AT_FDCWD, path.0, O_RDONLY | O_DIRECTORY | O_CLOEXEC, 0],
    );
    if fd < 0 {
        syscall(RMDIR, &[path.0]);
        skip("cannot open the test cgroup");
        return;
    }
    if syscall(RMDIR, &[path.0]) != 0 {
        syscall(CLOSE, &[fd as usize]);
        skip("cannot remove the test cgroup");
        return;
    }
    let attr = invalid_device_query(m);
    attr.field::<u32>(QUERY_TARGET_FD).store(fd as u32);
    assert_eq!(query(attr, ATTR_SIZE), -ENOENT);
    syscall(CLOSE, &[fd as usize]);
}

fn existing_map_create_still_works(m: &mut User) {
    let attr = zero_attr(m);
    attr.field::<u32>(MAP_TYPE).store(BPF_MAP_TYPE_ARRAY);
    attr.field::<u32>(KEY_SIZE).store(4);
    attr.field::<u32>(VALUE_SIZE).store(8);
    attr.field::<u32>(MAX_ENTRIES).store(1);
    let fd = syscall(BPF, &[BPF_MAP_CREATE, attr.0, ATTR_SIZE]);
    if fd < 0 && (fd == -EPERM || fd == -EACCES) {
        skip("the host policy denied BPF map creation");
        return;
    }
    assert!(fd >= 0);
    syscall(CLOSE, &[fd as usize]);
}

fn unsupported_map_types_return_errors_without_panic(m: &mut User) {
    assert_eq!(syscall(BPF, &[BPF_MAP_CREATE, 0, 0]), -EINVAL);

    let attr = zero_attr(m);
    attr.field::<u32>(MAP_TYPE).store(BPF_MAP_TYPE_RINGBUF);
    // A zero `max_entries` is invalid on Linux and also reaches the fallback
    // of the map types that are not supported.
    assert_eq!(syscall(BPF, &[BPF_MAP_CREATE, attr.0, ATTR_SIZE]), -EINVAL);
}

pub fn main() {
    let mut m = User::new(0x8000);
    invalid_fd_with_native_and_extended_size(&mut m);
    unknown_tail_must_be_zero(&mut m);
    zero_sized_null_attribute_does_not_fault_kernel();
    invalid_and_non_cgroup_file_descriptors(&mut m);
    empty_cgroup_query_and_flags_validation(&mut m);
    short_input_still_writes_fixed_output_fields(&mut m);
    other_commands_never_panic(&mut m);
    deleted_cgroup_directory_is_offline(&mut m);
    existing_map_create_still_works(&mut m);
    unsupported_map_types_return_errors_without_panic(&mut m);
    exit_group(0)
}
