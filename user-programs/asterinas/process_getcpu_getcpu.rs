//! Asterinas, `process/getcpu/getcpu.c`: `getcpu` succeeds with NULL for both
//! of its pointers, and with the CPU and node numbers that it stores in the
//! two `struct int_pair`s: the CPU is one of the first four, the node is 0,
//! and the second field of each pair is left as it was.
//! From `process/getcpu/getcpu.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const GETCPU: usize = 309;

/// `test_getcpu`: `getcpu(NULL, NULL)` succeeds, and `getcpu(&cpu, &node)`
/// succeeds and writes only the first field of each pair.
fn test_getcpu(m: &mut User) {
    let cpu = m.value([0xdead_beefu32, 0xbeef_deadu32]);
    let node = m.value([0xbeef_deadu32, 0xdead_beefu32]);

    assert_eq!(syscall(GETCPU, &[0, 0]), 0);
    assert_eq!(syscall(GETCPU, &[cpu.0, node.0]), 0);

    let [cpu_first, cpu_second] = cpu.load();
    let [node_first, node_second] = node.load();
    assert!(
        cpu_first < 4 && cpu_second == 0xbeef_dead && node_first == 0 && node_second == 0xdead_beef
    );
}

pub fn main() {
    let mut m = User::new(0x8000);
    test_getcpu(&mut m);
    exit_group(0)
}
