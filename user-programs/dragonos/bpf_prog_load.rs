//! What `bpf()` does with the `union bpf_attr` that `bpf_prog_load.cc` gives
//! it: `BPF_PROG_LOAD` applies the instruction-layout and map-reference rules
//! of Linux (a malformed `LD_DW_IMM` pair, an unknown opcode, an invalid map
//! descriptor and an out-of-range direct value offset all fail with the Linux
//! errno instead of publishing a program fd; the name and the license are
//! checked as Linux checks them; and a program keeps every map it references
//! alive), and `BPF_MAP_CREATE` caps the `value_size` of an array with
//! `E2BIG`.
//! From `bpf_prog_load.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const CAPGET: usize = 125;
const OPENAT: usize = 257;
const PRLIMIT64: usize = 302;
const BPF: usize = 321;

// The `errno`s.
const ENOENT: isize = 2;
const EINTR: isize = 4;
const E2BIG: isize = 7;
const EBADF: isize = 9;
const EFAULT: isize = 14;
const EINVAL: isize = 22;
const EMFILE: isize = 24;
const EPROTO: isize = 71;
/// `ENOTSUPP` (524) is not in libc's errno list, so it is spelled out here.
const ENOTSUPP: isize = 524;

// The flags of `open` (`fcntl.h`).
const O_RDONLY: usize = 0;
const O_CLOEXEC: usize = 0x80000;
const AT_FDCWD: usize = -100isize as usize;

// The flags of `mmap` and `mprotect` (`sys/mman.h`).
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 2;
const MAP_ANONYMOUS: usize = 0x20;
const PAGE_SIZE: usize = 4096;

// `getrlimit`'s and `setrlimit`'s resource (`sys/resource.h`).
const RLIMIT_NOFILE: usize = 7;

// `capget`'s `__user_cap_header_struct` and its two `__user_cap_data_struct`s.
const CAP_VERSION_3: u32 = 0x2008_0522;
const CAP_DATA_SIZE: usize = 24;
const CAP_NET_ADMIN: u32 = 12;
const CAP_SYS_ADMIN: u32 = 21;
const CAP_BPF: u32 = 39;

// `enum bpf_cmd`.
const BPF_MAP_CREATE: usize = 0;
const BPF_PROG_LOAD: usize = 5;
const BPF_PROG_GET_FD_BY_ID: usize = 13;
const BPF_OBJ_GET_INFO_BY_FD: usize = 15;

// `enum bpf_prog_type` and `enum bpf_map_type`.
const BPF_PROG_TYPE_SOCKET_FILTER: u32 = 1;
const BPF_MAP_TYPE_HASH: u32 = 1;
const BPF_MAP_TYPE_ARRAY: u32 = 2;

// The opcodes of `struct bpf_insn` (`linux/bpf.h`).
const BPF_LD: u8 = 0x00;
const BPF_LDX: u8 = 0x01;
const BPF_ST: u8 = 0x02;
const BPF_JMP: u8 = 0x05;
const BPF_ALU64: u8 = 0x07;
const BPF_W: u8 = 0x00;
const BPF_DW: u8 = 0x18;
const BPF_IMM: u8 = 0x00;
const BPF_ABS: u8 = 0x20;
const BPF_MEM: u8 = 0x60;
const BPF_MEMSX: u8 = 0x80;
const BPF_MOV: u8 = 0xb0;
const BPF_EXIT: u8 = 0x90;
const BPF_K: u8 = 0x00;

// The pseudo registers of an `LD_IMM64` load.
const BPF_PSEUDO_MAP_FD: u8 = 1;
const BPF_PSEUDO_MAP_VALUE: u8 = 2;
const BPF_PSEUDO_MAP_IDX: u8 = 5;
const BPF_PSEUDO_MAP_IDX_VALUE: u8 = 6;

/// `union bpf_attr`: 168 bytes as the binding that the test is built with has
/// it.
const ATTR_SIZE: usize = 168;

// The offsets of the fields of `union bpf_attr` that the test sets.
const PROG_TYPE: usize = 0;
const INSN_CNT: usize = 4;
const INSNS: usize = 8;
const LICENSE: usize = 16;
const PROG_NAME: usize = 48;

const MAP_TYPE: usize = 0;
const KEY_SIZE: usize = 4;
const VALUE_SIZE: usize = 8;
const MAX_ENTRIES: usize = 12;

const INFO_BPF_FD: usize = 0;
const INFO_LEN: usize = 4;
const INFO: usize = 8;

const PROG_ID: usize = 0;

// `struct bpf_prog_info`: 232 bytes as the test's binding has it, with `id`
// behind `type`.
const PROG_INFO_SIZE: usize = 232;
const PROG_INFO_ID: usize = 4;

// The bytes of `struct bpf_insn`.
const INSN_CODE: usize = 0;
const INSN_REGS: usize = 1;
const INSN_OFF: usize = 2;
const INSN_IMM: usize = 4;

/// `1 << 29`: the direct value offset that Linux rejects.
const VAR_OFF_LIMIT: i32 = 1 << 29;

/// The largest program that the test loads: 65 maps, two slots each, and the
/// two instructions that end it.
const MAX_INSNS: usize = 132;

/// The user memory that every `bpf()` call fills: the attribute and the
/// instructions, reused as the stack of the C program is.
#[derive(Clone, Copy)]
struct Scratch {
    attr: UPtr<u8>,
    insns: UPtr<[u8; 8]>,
    gpl: usize,
}

/// A zeroed `union bpf_attr`.
fn clear_attr(attr: UPtr<u8>) {
    attr.put(&[0u8; ATTR_SIZE]);
}

/// `Insn(code, dst, src, off, imm)`: the code, the two registers in one byte,
/// the signed offset and the signed immediate.
fn insn(code: u8, dst: u8, src: u8, off: i16, imm: i32) -> [u8; 8] {
    let mut bytes = [0u8; 8];
    bytes[INSN_CODE] = code;
    bytes[INSN_REGS] = dst | (src << 4);
    bytes[INSN_OFF..INSN_OFF + 2].copy_from_slice(&off.to_le_bytes());
    bytes[INSN_IMM..INSN_IMM + 4].copy_from_slice(&imm.to_le_bytes());
    bytes
}

/// The first half of a pseudo `BPF_LD | BPF_IMM | BPF_DW` load.
fn ld_dw_imm(src: u8, imm: i32, off: i16) -> [u8; 8] {
    insn(BPF_LD | BPF_IMM | BPF_DW, 1, src, off, imm)
}

/// The reserved second half of the same instruction.
fn ld_dw_imm_high(imm: i32) -> [u8; 8] {
    insn(0, 0, 0, 0, imm)
}

fn exit() -> [u8; 8] {
    insn(BPF_JMP | BPF_EXIT, 0, 0, 0, 0)
}

fn mov_r0(imm: i32) -> [u8; 8] {
    insn(BPF_ALU64 | BPF_MOV | BPF_K, 0, 0, 0, imm)
}

/// `instructions`, in user memory.
fn put_insns(at: UPtr<[u8; 8]>, instructions: &[[u8; 8]]) {
    for (i, instruction) in instructions.iter().enumerate() {
        at.at(i).store(*instruction);
    }
}

/// `BPF_PROG_LOAD` of the `count` instructions that are in `s.insns`.
fn load_insns(s: Scratch, count: usize) -> isize {
    clear_attr(s.attr);
    s.attr
        .field::<u32>(PROG_TYPE)
        .store(BPF_PROG_TYPE_SOCKET_FILTER);
    s.attr.field::<u32>(INSN_CNT).store(count as u32);
    s.attr.field::<u64>(INSNS).store(s.insns.0 as u64);
    s.attr.field::<u64>(LICENSE).store(s.gpl as u64);
    syscall(BPF, &[BPF_PROG_LOAD, s.attr.0, ATTR_SIZE])
}

/// `LoadedProgram(instructions)`: `BPF_PROG_LOAD` with the license "GPL".
fn load(s: Scratch, instructions: &[[u8; 8]]) -> isize {
    put_insns(s.insns, instructions);
    load_insns(s, instructions.len())
}

/// `LoadNamedProgram(name, license)`: `MovR0(0)`, `Exit()`, and `name` in
/// `prog_name`, copied with its end as far as the field reaches.
fn load_named(s: Scratch, name: &[u8], license: usize) -> isize {
    put_insns(s.insns, &[mov_r0(0), exit()]);
    clear_attr(s.attr);
    s.attr
        .field::<u32>(PROG_TYPE)
        .store(BPF_PROG_TYPE_SOCKET_FILTER);
    s.attr.field::<u32>(INSN_CNT).store(2);
    s.attr.field::<u64>(INSNS).store(s.insns.0 as u64);
    s.attr.field::<u64>(LICENSE).store(license as u64);
    let n = (name.len() + 1).min(16);
    for i in 0..n {
        s.attr
            .at(PROG_NAME + i)
            .store(if i < name.len() { name[i] } else { 0 });
    }
    syscall(BPF, &[BPF_PROG_LOAD, s.attr.0, ATTR_SIZE])
}

/// `CreateMap(type, key_size, value_size, max_entries)`.
fn create_map(s: Scratch, map_type: u32, value_size: u32, max_entries: u32) -> isize {
    clear_attr(s.attr);
    s.attr.field::<u32>(MAP_TYPE).store(map_type);
    s.attr.field::<u32>(KEY_SIZE).store(4);
    s.attr.field::<u32>(VALUE_SIZE).store(value_size);
    s.attr.field::<u32>(MAX_ENTRIES).store(max_entries);
    syscall(BPF, &[BPF_MAP_CREATE, s.attr.0, ATTR_SIZE])
}

/// `CreateArrayMap(value_size, max_entries)`.
fn create_array_map(s: Scratch, value_size: u32, max_entries: u32) -> isize {
    create_map(s, BPF_MAP_TYPE_ARRAY, value_size, max_entries)
}

/// `CreateHashMap(value_size, max_entries)`.
fn create_hash_map(s: Scratch, value_size: u32, max_entries: u32) -> isize {
    create_map(s, BPF_MAP_TYPE_HASH, value_size, max_entries)
}

/// `HasCapability(capability)`.
fn has_capability(m: &mut User, capability: u32) -> bool {
    let header = m.value([CAP_VERSION_3, 0u32]);
    let data = m.bytes(&[0u8; CAP_DATA_SIZE]);
    if syscall(CAPGET, &[header.0, data.0]) != 0 {
        return false;
    }
    let effective = data.field::<u32>((capability / 32) as usize * 12).load();
    effective & (1 << (capability % 32)) != 0
}

/// `CanLoadBpfPrograms()`.
fn can_load_bpf_programs(m: &mut User) -> bool {
    has_capability(m, CAP_BPF)
        || has_capability(m, CAP_SYS_ADMIN)
        || has_capability(m, CAP_NET_ADMIN)
}

/// `load_with_offset(offset)` of `MapValueOffsetBounds`, which is also
/// `load_value(fd, offset)` of `MapValueRequiresDirectValueSupport`.
fn load_value(s: Scratch, fd: isize, offset: i32) -> isize {
    load(
        s,
        &[
            ld_dw_imm(BPF_PSEUDO_MAP_VALUE, fd as i32, 0),
            ld_dw_imm_high(offset),
            mov_r0(0),
            exit(),
        ],
    )
}

fn program_name_uses_linux_identifier_alphabet(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    for name in ["a_b.c1", "", "abcdefghijklmno"] {
        let fd = load_named(s, name.as_bytes(), s.gpl);
        assert!(fd >= 0);
        syscall(CLOSE, &[fd as usize]);
    }
    for name in ["space name", "slash/name", "\u{00e9}", "abcdefghijklmnop"] {
        let fd = load_named(s, name.as_bytes(), s.gpl);
        assert_eq!(fd, -EINVAL);
    }
}

fn license_is_bounded_raw_bytes(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    let raw_license = m.bytes(&[0xff, 0]);
    let raw = load_named(s, b"", raw_license.0);
    assert!(raw >= 0);
    let invalid = load_named(s, b"", 0);
    assert_eq!(invalid, -EFAULT);
    syscall(CLOSE, &[raw as usize]);
}

/// The page size is a constant of the program, so the check of `sysconf` is
/// left out.
fn license_truncates_before_inaccessible_page(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    let region = ok(syscall(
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
    let boundary = region + PAGE_SIZE;
    let protected = syscall(MPROTECT, &[boundary, PAGE_SIZE, PROT_NONE]);
    if protected == 0 {
        for i in 0..127 {
            UPtr::<u8>::new(boundary - 127 + i).store(b'X');
        }
        let truncated = load_named(s, b"", boundary - 127);
        assert!(truncated >= 0);
        UPtr::<u8>::new(boundary - 1).store(0);
        let early_nul = load_named(s, b"", boundary - 1);
        assert!(early_nul >= 0);
        syscall(CLOSE, &[early_nul as usize]);
        syscall(CLOSE, &[truncated as usize]);
    }
    assert_eq!(syscall(MUNMAP, &[region, 2 * PAGE_SIZE]), 0);
    assert_eq!(protected, 0);
}

fn descriptor_limit_failure_can_retry_and_retire_identity(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    let original = m.value([0u64; 2]);
    assert_eq!(syscall(PRLIMIT64, &[0, RLIMIT_NOFILE, 0, original.0]), 0);
    let [_, max] = original.load();
    let limited = m.value([0u64, max]);
    assert_eq!(syscall(PRLIMIT64, &[0, RLIMIT_NOFILE, limited.0, 0]), 0);
    let fd = load_named(s, b"retry", s.gpl);
    let restored = syscall(PRLIMIT64, &[0, RLIMIT_NOFILE, original.0, 0]);
    assert_eq!(restored, 0);
    assert_eq!(fd, -EMFILE);
    let loaded = load_named(s, b"retry", s.gpl);
    assert!(loaded >= 0);
    let info = m.room::<u8>(PROG_INFO_SIZE);
    info.put(&[0u8; PROG_INFO_SIZE]);
    clear_attr(s.attr);
    s.attr.field::<u32>(INFO_BPF_FD).store(loaded as u32);
    s.attr.field::<u32>(INFO_LEN).store(PROG_INFO_SIZE as u32);
    s.attr.field::<u64>(INFO).store(info.0 as u64);
    assert_eq!(
        syscall(BPF, &[BPF_OBJ_GET_INFO_BY_FD, s.attr.0, ATTR_SIZE]),
        0
    );
    let id = info.field::<u32>(PROG_INFO_ID).load();
    assert!(id > 0);
    if !has_capability(m, CAP_SYS_ADMIN) {
        syscall(CLOSE, &[loaded as usize]);
        return;
    }
    clear_attr(s.attr);
    s.attr.field::<u32>(PROG_ID).store(id);
    let observer = syscall(BPF, &[BPF_PROG_GET_FD_BY_ID, s.attr.0, ATTR_SIZE]);
    assert!(observer >= 0);
    syscall(CLOSE, &[loaded as usize]);
    let second = syscall(BPF, &[BPF_PROG_GET_FD_BY_ID, s.attr.0, ATTR_SIZE]);
    assert!(second >= 0);
    syscall(CLOSE, &[second as usize]);
    syscall(CLOSE, &[observer as usize]);
    let retired = syscall(BPF, &[BPF_PROG_GET_FD_BY_ID, s.attr.0, ATTR_SIZE]);
    assert_eq!(retired, -ENOENT);
}

fn trailing_ld_imm64_fails_closed(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    // The original DKC-005 reproducer: a single half instruction used to walk
    // one slot past the end of the program.
    assert_eq!(load(s, &[ld_dw_imm(0, 0, 0)]), -EINVAL);
    // A trailing half instruction after a valid one is equally malformed.
    assert_eq!(load(s, &[mov_r0(1), ld_dw_imm(0, 0x1122_3344, 0)]), -EINVAL);
}

fn malformed_second_slot_is_rejected(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    assert_eq!(
        load(s, &[ld_dw_imm(0, 0, 0), insn(0x95, 0, 0, 0, 0), exit()]),
        -EINVAL
    );
    assert_eq!(
        load(s, &[ld_dw_imm(0, 0, 0), insn(0, 1, 0, 0, 0), exit()]),
        -EINVAL
    );
    assert_eq!(
        load(s, &[ld_dw_imm(0, 0, 0), insn(0, 0, 1, 0, 0), exit()]),
        -EINVAL
    );
    assert_eq!(
        load(s, &[ld_dw_imm(0, 0, 0), insn(0, 0, 0, 4, 0), exit()]),
        -EINVAL
    );
    // A reserved offset in the first slot is invalid too (`check_ld_imm()`).
    assert_eq!(
        load(s, &[ld_dw_imm(0, 0, 7), ld_dw_imm_high(0), exit()]),
        -EINVAL
    );
}

fn generic_imm64_is_accepted(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    let program = load(
        s,
        &[
            ld_dw_imm(0, 0x1122_3344, 0),
            ld_dw_imm_high(0x5566_7788),
            mov_r0(0),
            exit(),
        ],
    );
    assert!(program >= 0);
    syscall(CLOSE, &[program as usize]);
}

fn unknown_pseudo_register_is_rejected(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    assert_eq!(
        load(
            s,
            &[ld_dw_imm(7, 0, 0), ld_dw_imm_high(0), mov_r0(0), exit(),]
        ),
        -EINVAL
    );
}

fn unknown_opcodes_are_rejected(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    // `0x00` is the cBPF `LD | IMM | W` form; eBPF only defines `DW`.
    assert_eq!(load(s, &[insn(0x00, 0, 0, 0, 0), exit()]), -EINVAL);
    // `ST` without a memory-mode address is not an eBPF instruction.
    assert_eq!(load(s, &[insn(BPF_ST, 0, 0, 0, 0), exit()]), -EINVAL);
}

fn ldx_reserved_fields_are_rejected(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    // `LDX` with a non-zero immediate.
    assert_eq!(
        load(
            s,
            &[
                insn(BPF_LDX | BPF_MEM | BPF_W, 0, 0, 0, 1),
                mov_r0(0),
                exit(),
            ]
        ),
        -EINVAL
    );
    // `LDX` with a mode other than `MEM`/`MEMSX`.
    assert_eq!(
        load(
            s,
            &[
                insn(BPF_LDX | BPF_ABS | BPF_W, 0, 0, 0, 0),
                mov_r0(0),
                exit(),
            ]
        ),
        -EINVAL
    );
    // The two legal forms are still accepted.
    let mem = load(
        s,
        &[
            insn(BPF_LDX | BPF_MEM | BPF_W, 0, 1, 0, 0),
            mov_r0(0),
            exit(),
        ],
    );
    assert!(mem >= 0);
    let memsx = load(
        s,
        &[
            insn(BPF_LDX | BPF_MEMSX | BPF_W, 0, 1, 0, 0),
            mov_r0(0),
            exit(),
        ],
    );
    assert!(memsx >= 0);
    syscall(CLOSE, &[memsx as usize]);
    syscall(CLOSE, &[mem as usize]);
}

fn map_fd_resolution(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    let map = create_array_map(s, 8, 1);
    assert!(map >= 0);
    let good = load(
        s,
        &[
            ld_dw_imm(BPF_PSEUDO_MAP_FD, map as i32, 0),
            ld_dw_imm_high(0),
            mov_r0(0),
            exit(),
        ],
    );
    assert!(good >= 0);
    // An unopened descriptor is reported before anything else.
    assert_eq!(
        load(
            s,
            &[
                ld_dw_imm(BPF_PSEUDO_MAP_FD, 0x7ffffff, 0),
                ld_dw_imm_high(0),
                mov_r0(0),
                exit(),
            ]
        ),
        -EBADF
    );
    // A descriptor that does not refer to a map.
    let not_a_map = syscall(
        OPENAT,
        &[AT_FDCWD, m.str("/dev/null"), O_RDONLY | O_CLOEXEC, 0],
    );
    assert!(not_a_map >= 0);
    assert_eq!(
        load(
            s,
            &[
                ld_dw_imm(BPF_PSEUDO_MAP_FD, not_a_map as i32, 0),
                ld_dw_imm_high(0),
                mov_r0(0),
                exit(),
            ]
        ),
        -EINVAL
    );
    // A non-zero high immediate is a malformed `MAP_FD` load, even for a good fd.
    assert_eq!(
        load(
            s,
            &[
                ld_dw_imm(BPF_PSEUDO_MAP_FD, map as i32, 0),
                ld_dw_imm_high(1),
                mov_r0(0),
                exit(),
            ]
        ),
        -EINVAL
    );
    syscall(CLOSE, &[not_a_map as usize]);
    syscall(CLOSE, &[good as usize]);
    syscall(CLOSE, &[map as usize]);
}

fn map_value_offset_bounds(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    let map = create_array_map(s, 8, 1);
    assert!(map >= 0);
    let zero = load_value(s, map, 0);
    assert!(zero >= 0);
    syscall(CLOSE, &[zero as usize]);
    let seven = load_value(s, map, 7);
    assert!(seven >= 0);
    syscall(CLOSE, &[seven as usize]);
    // `value_size` is the unrounded request, not the slot-aligned element size.
    assert_eq!(load_value(s, map, 8), -EINVAL);
    assert_eq!(load_value(s, map, -1), -EINVAL);
    assert_eq!(load_value(s, map, VAR_OFF_LIMIT), -EINVAL);
    syscall(CLOSE, &[map as usize]);
}

fn map_value_requires_direct_value_support(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    let one_entry = create_array_map(s, 8, 1);
    let two_entries = create_array_map(s, 8, 2);
    let hash_one = create_hash_map(s, 8, 1);
    let hash_two = create_hash_map(s, 8, 2);
    assert!(one_entry >= 0);
    assert!(two_entries >= 0);
    assert!(hash_one >= 0);
    assert!(hash_two >= 0);
    let direct = load_value(s, one_entry, 0);
    assert!(direct >= 0);
    syscall(CLOSE, &[direct as usize]);
    // Multi-entry arrays report `ENOTSUPP` before the offset is even looked at.
    assert_eq!(load_value(s, two_entries, 1), -ENOTSUPP);
    assert_eq!(load_value(s, two_entries, VAR_OFF_LIMIT), -EINVAL);
    // Hash maps have no direct value address at all, for any entry count.
    assert_eq!(load_value(s, hash_one, 0), -EINVAL);
    assert_eq!(load_value(s, hash_two, 0), -EINVAL);
    syscall(CLOSE, &[hash_two as usize]);
    syscall(CLOSE, &[hash_one as usize]);
    syscall(CLOSE, &[two_entries as usize]);
    syscall(CLOSE, &[one_entry as usize]);
}

fn map_value_resolves_descriptor_before_offset(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    // Linux resolves the map descriptor first, so a bad fd wins over a bad
    // offset and the errno stays `EBADF`.
    assert_eq!(load_value(s, 0x7ffffff, VAR_OFF_LIMIT), -EBADF);
    assert_eq!(load_value(s, 0x7ffffff, 5), -EBADF);
}

fn map_idx_without_fd_array_is_protocol_error(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    let map = create_array_map(s, 8, 1);
    assert!(map >= 0);
    assert_eq!(
        load(
            s,
            &[
                ld_dw_imm(BPF_PSEUDO_MAP_IDX, map as i32, 0),
                ld_dw_imm_high(0),
                mov_r0(0),
                exit(),
            ]
        ),
        -EPROTO
    );
    assert_eq!(
        load(
            s,
            &[
                ld_dw_imm(BPF_PSEUDO_MAP_IDX_VALUE, map as i32, 0),
                ld_dw_imm_high(0),
                mov_r0(0),
                exit(),
            ]
        ),
        -EPROTO
    );
    // A non-zero high immediate is malformed before the fd_array check.
    assert_eq!(
        load(
            s,
            &[
                ld_dw_imm(BPF_PSEUDO_MAP_IDX, map as i32, 0),
                ld_dw_imm_high(5),
                mov_r0(0),
                exit(),
            ]
        ),
        -EINVAL
    );
    syscall(CLOSE, &[map as usize]);
}

fn used_maps_are_deduplicated_and_bounded(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    let map = create_array_map(s, 8, 1);
    assert!(map >= 0);
    let dedup = load(
        s,
        &[
            ld_dw_imm(BPF_PSEUDO_MAP_FD, map as i32, 0),
            ld_dw_imm_high(0),
            ld_dw_imm(BPF_PSEUDO_MAP_FD, map as i32, 0),
            ld_dw_imm_high(0),
            mov_r0(0),
            exit(),
        ],
    );
    assert!(dedup >= 0);
    for count in [64usize, 65] {
        let mut maps = [0isize; 65];
        for i in 0..count {
            let fd = create_array_map(s, 8, 1);
            assert!(fd >= 0);
            maps[i] = fd;
            s.insns
                .at(2 * i)
                .store(ld_dw_imm(BPF_PSEUDO_MAP_FD, fd as i32, 0));
            s.insns.at(2 * i + 1).store(ld_dw_imm_high(0));
        }
        s.insns.at(2 * count).store(mov_r0(0));
        s.insns.at(2 * count + 1).store(exit());
        let loaded = load_insns(s, 2 * count + 2);
        if count == 64 {
            assert!(loaded >= 0);
            syscall(CLOSE, &[loaded as usize]);
        } else {
            // `MAX_USED_MAPS` is 64; the 65th distinct map is `E2BIG`.
            assert_eq!(loaded, -E2BIG);
        }
        for fd in &maps[..count] {
            syscall(CLOSE, &[*fd as usize]);
        }
    }
    syscall(CLOSE, &[dedup as usize]);
    syscall(CLOSE, &[map as usize]);
}

fn array_map_allocation_bounds(m: &mut User, s: Scratch) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    // Linux `array_map_alloc_check()` caps `value_size` at `INT_MAX` with
    // `E2BIG`; a larger request must not be reported as an allocation failure.
    assert_eq!(create_array_map(s, 0xffff_ffff, 1), -E2BIG);
    assert_eq!(create_array_map(s, 0x8000_0000, 1), -E2BIG);
}

/// Whether `bytes` has `needle` in it.
fn contains(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.len() >= needle.len() && bytes.windows(needle.len()).any(|at| at == needle)
}

fn map_ownership_and_verifier_rollback(m: &mut User) {
    if !can_load_bpf_programs(m) {
        skip("BPF_PROG_LOAD needs CAP_BPF, CAP_SYS_ADMIN or CAP_NET_ADMIN");
        return;
    }
    let path = m.str("/sys/kernel/debug/bpf/map_lifetime_selftest");
    let report_fd = syscall(OPENAT, &[AT_FDCWD, path, O_RDONLY | O_CLOEXEC, 0]);
    if report_fd == -ENOENT {
        skip("there is no map ownership diagnostic");
        return;
    }
    assert!(report_fd >= 0);
    let buffer = m.room::<u8>(64);
    let mut chunk = [0u8; 64];
    // The report is at most 4096 bytes, as the C program asserts; the extra 64
    // let the last append be made before that is checked.
    let mut report = [0u8; 4096 + 64];
    let mut len = 0;
    loop {
        let count = syscall(READ, &[report_fd as usize, buffer.0, 64]);
        if count == -EINTR {
            continue;
        }
        assert!(count >= 0);
        if count == 0 {
            break;
        }
        buffer.get(&mut chunk);
        report[len..len + count as usize].copy_from_slice(&chunk[..count as usize]);
        len += count as usize;
        assert!(len <= 4096);
    }
    assert!(contains(&report[..len], b"status=ok failures=0\n"));
    for name in [
        "map_fd_ownership",
        "map_value_ownership",
        "map_fd_rollback",
        "map_value_rollback",
    ] {
        let mut line = [0u8; 32];
        line[..name.len()].copy_from_slice(name.as_bytes());
        line[name.len()..name.len() + 4].copy_from_slice(b"=ok\n");
        assert!(contains(&report[..len], &line[..name.len() + 4]));
    }
    syscall(CLOSE, &[report_fd as usize]);
}

pub fn main() {
    let mut m = User::new(0x8000);
    let attr = m.room::<u8>(ATTR_SIZE);
    let insns = m.room::<[u8; 8]>(MAX_INSNS);
    let gpl = m.bytes(b"GPL\0");
    let s = Scratch {
        attr,
        insns,
        gpl: gpl.0,
    };
    program_name_uses_linux_identifier_alphabet(&mut m, s);
    license_is_bounded_raw_bytes(&mut m, s);
    license_truncates_before_inaccessible_page(&mut m, s);
    descriptor_limit_failure_can_retry_and_retire_identity(&mut m, s);
    trailing_ld_imm64_fails_closed(&mut m, s);
    malformed_second_slot_is_rejected(&mut m, s);
    generic_imm64_is_accepted(&mut m, s);
    unknown_pseudo_register_is_rejected(&mut m, s);
    unknown_opcodes_are_rejected(&mut m, s);
    ldx_reserved_fields_are_rejected(&mut m, s);
    map_fd_resolution(&mut m, s);
    map_value_offset_bounds(&mut m, s);
    map_value_requires_direct_value_support(&mut m, s);
    map_value_resolves_descriptor_before_offset(&mut m, s);
    map_idx_without_fd_array_is_protocol_error(&mut m, s);
    used_maps_are_deduplicated_and_bounded(&mut m, s);
    array_map_allocation_bounds(&mut m, s);
    map_ownership_and_verifier_rollback(&mut m);
    exit_group(0)
}
