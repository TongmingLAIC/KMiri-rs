//! Asterinas, `security/capability/capabilities.c`: a process sets its
//! capabilities to `CAP_NET_RAW` and `CAP_NET_ADMIN` with `capset`, and finds
//! both with `capget`. From `capabilities.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const GETPID: usize = 39;
const CAPGET: usize = 125;
const CAPSET: usize = 126;

// Capabilities.
const CAPABILITY_VERSION_3: u32 = 0x2008_0522;
const CAP_NET_ADMIN: u32 = 12;
const CAP_NET_RAW: u32 = 13;

/// The user memory of `capget` and `capset`, and of the text that is printed. A
/// header is the version and the pid; the data are two structures of the
/// effective, permitted and inheritable sets.
#[derive(Clone, Copy)]
struct Memory {
    header: UPtr<[u32; 2]>,
    data: UPtr<[u32; 6]>,
    text: UPtr<u8>,
}

/// `set_caps`: makes `capabilities` the effective and permitted sets.
fn set_caps(mem: Memory, target_pid: u32, capabilities: u32) {
    mem.header.store([CAPABILITY_VERSION_3, target_pid]);
    mem.data.store([capabilities, capabilities, 0, 0, 0, 0]);
    let r = syscall(CAPSET, &[mem.header.0, mem.data.0]);
    assert!(r >= 0, "capset failed: errno={}", -r);
    print(mem.text, "Process capabilities set successfully.\n");
}

/// `check_caps`: whether `capabilities` are permitted and effective.
fn check_caps(mem: Memory, target_pid: u32, capabilities: u32) -> bool {
    mem.header.store([CAPABILITY_VERSION_3, target_pid]);
    mem.data.store([0; 6]);
    let r = syscall(CAPGET, &[mem.header.0, mem.data.0]);
    assert!(r >= 0, "capget failed: errno={}", -r);
    print(mem.text, "Process capabilities retrieved successfully.\n");
    let [effective, permitted, ..] = mem.data.load();
    permitted & capabilities != 0 && effective & capabilities != 0
}

pub fn main() {
    let mut m = User::new(0x8000);
    let mem = Memory {
        header: m.room(1),
        data: m.room(1),
        text: m.room(64),
    };
    let target_pid = syscall(GETPID, &[]) as u32;
    print(mem.text, format_args!("Process Pid: {target_pid}.\n"));

    let caps_to_set = (1 << CAP_NET_RAW) | (1 << CAP_NET_ADMIN);

    // Try setting the specified capabilities.
    set_caps(mem, target_pid, caps_to_set);

    // Check for CAP_NET_RAW among the process's capabilities.
    assert!(
        check_caps(mem, target_pid, 1 << CAP_NET_RAW),
        "Process does NOT have CAP_NET_RAW capability."
    );
    print(mem.text, "Process has CAP_NET_RAW capability.\n");

    // Check for CAP_NET_ADMIN among the process's capabilities.
    assert!(
        check_caps(mem, target_pid, 1 << CAP_NET_ADMIN),
        "Process does NOT have CAP_NET_ADMIN capability."
    );
    print(mem.text, "Process has CAP_NET_ADMIN capability.\n");

    exit_group(0)
}
