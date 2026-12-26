//! Asterinas, `process/cpu_affinity/cpu_affinity.c`: a process reads its CPU
//! affinity, restricts itself to CPU 0, and reads that back. From
//! `cpu_affinity.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const WRITE: usize = 1;
const GETPID: usize = 39;
const SCHED_SETAFFINITY: usize = 203;
const SCHED_GETAFFINITY: usize = 204;

// `cpu_set_t`: its size, and the number of CPUs that it holds.
const SIZEOF_CPU_SET_T: usize = 128;
const CPU_SETSIZE: usize = 1024;

/// Room for the longest line of CPUs.
const LINE_SIZE: usize = 0x2000;

/// `CPU_ISSET`.
fn cpu_isset(mask: &[u64; SIZEOF_CPU_SET_T / 8], cpu: usize) -> bool {
    mask[cpu / 64] & (1 << (cpu % 64)) != 0
}

/// The line that several `printf`s make: it is written with one `write` when it
/// is complete.
struct Line {
    buffer: UPtr<u8>,
    len: usize,
}

impl Line {
    fn add(&mut self, text: core::fmt::Arguments) {
        self.len += put_text(self.buffer.at(self.len), text);
    }

    fn end(&mut self) {
        self.add(format_args!("\n"));
        syscall(WRITE, &[1, self.buffer.0, self.len]);
        self.len = 0;
    }
}

pub fn main() {
    let mut m = User::new(0x8000);
    let mut line = Line {
        buffer: m.room(LINE_SIZE),
        len: 0,
    };
    let text = m.room::<u8>(64);
    let pid = syscall(GETPID, &[]) as usize;
    let mask = m.room::<[u64; SIZEOF_CPU_SET_T / 8]>(1);

    // Get the current affinity mask.
    let r = syscall(SCHED_GETAFFINITY, &[pid, SIZEOF_CPU_SET_T, mask.0]);
    assert!(r >= 0, "sched_getaffinity: errno={}", -r);

    line.add(format_args!("Current CPU affinity:"));
    let mut cur_cpu_count = 0;
    let current = mask.load();
    for i in 0..CPU_SETSIZE {
        if cpu_isset(&current, i) {
            line.add(format_args!(" {i}"));
            cur_cpu_count += 1;
        }
    }
    line.end();
    assert_ne!(cur_cpu_count, 0, "Error: No CPU affinity set");

    // Set the process to run on CPU 0 only.
    let mut cpu0 = [0u64; SIZEOF_CPU_SET_T / 8];
    cpu0[0] = 1;
    mask.store(cpu0);
    let r = syscall(SCHED_SETAFFINITY, &[pid, SIZEOF_CPU_SET_T, mask.0]);
    assert!(r >= 0, "sched_setaffinity: errno={}", -r);
    print(text, "Set CPU affinity to CPU 0\n");

    // Verify the new CPU affinity.
    let r = syscall(SCHED_GETAFFINITY, &[pid, SIZEOF_CPU_SET_T, mask.0]);
    assert!(r >= 0, "sched_getaffinity: errno={}", -r);

    line.add(format_args!("New CPU affinity:"));
    let mut cur_cpu_count = 0;
    let new = mask.load();
    for i in 0..CPU_SETSIZE {
        if cpu_isset(&new, i) {
            line.add(format_args!(" {i}"));
            cur_cpu_count += 1;
            assert_eq!(i, 0, "Error: CPU affinity not set to CPU 0");
        }
    }
    line.end();
    assert_eq!(cur_cpu_count, 1, "Error: CPU affinity not set to CPU 0");

    exit_group(0)
}
