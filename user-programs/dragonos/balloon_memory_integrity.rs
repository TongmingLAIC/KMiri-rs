//! DragonOS, `balloon_memory_integrity.cc`: an anonymous mapping, of 32 MiB
//! natively and of 1 MiB under KMiri, is filled with a pattern and every word of
//! it, page interiors included, is read back, so that a misplaced host discard
//! cannot hide behind touching only each page's first byte.
//! From `balloon_memory_integrity.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const MMAP: usize = 9;
const MUNMAP: usize = 11;
const CLOCK_GETTIME: usize = 228;
const CLOCK_NANOSLEEP: usize = 230;

// `mmap`, `clock_nanosleep`, and errors.
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_PRIVATE: usize = 2;
const MAP_ANONYMOUS: usize = 0x20;
const CLOCK_REALTIME: usize = 0;
const CLOCK_MONOTONIC: usize = 1;
const EINTR: isize = 4;

/// `kMiB`.
const MIB: usize = 1024 * 1024;
/// `DUNITEST_BALLOON_MIB`, how much memory the test checks: from 1 to 512, 32 if
/// it is unset. KMiri interprets the loop over every word, so there it is 1.
const MIB_COUNT: usize = if cfg!(miri) { 1 } else { 32 };
/// `DUNITEST_BALLOON_SECONDS` is unset in the run, so `seconds` keeps its
/// default, and the loop verifies the mapping once.
const SECONDS: i64 = 0;
/// The 20 ms `nanosleep` of the loop.
const DELAY_NS: i64 = 20_000_000;

/// `Pattern(index)`.
fn pattern(index: usize) -> u64 {
    (index as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0xd09a_60ba_bb1e_9876
}

/// The C `Mapping`: an anonymous `PROT_READ | PROT_WRITE` mapping that is
/// unmapped when it goes out of scope.
struct Mapping {
    address: usize,
    bytes: usize,
}

impl Mapping {
    /// `Mapping(bytes)`: `mmap(NULL, bytes, ..)`; a failing call ends the
    /// program, as `ASSERT_NE(MAP_FAILED, mapping.address())` does.
    fn new(bytes: usize) -> Self {
        let address = ok(syscall(
            MMAP,
            &[
                0,
                bytes,
                PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANONYMOUS,
                usize::MAX,
                0,
            ],
        ));
        Mapping { address, bytes }
    }

    /// `mapping.address()`, as the `uint64_t` words that the test fills.
    fn words(&self) -> UPtr<u64> {
        UPtr::new(self.address)
    }
}

impl Drop for Mapping {
    /// `~Mapping`.
    fn drop(&mut self) {
        syscall(MUNMAP, &[self.address, self.bytes]);
    }
}

/// `BalloonMemoryIntegrity.AllocatedContentsSurviveReclamation`.
fn allocated_contents_survive_reclamation(m: &mut User) {
    let bytes = MIB_COUNT * MIB;
    let mapping = Mapping::new(bytes);
    let words = mapping.words();
    for i in 0..bytes / core::mem::size_of::<u64>() {
        words.at(i).store(pattern(i));
    }

    let start = m.value([0i64; 2]);
    assert_eq!(syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, start.0]), 0);
    let out = m.room::<u8>(32);
    print(out, "balloon integrity ready\n");

    loop {
        for i in 0..bytes / core::mem::size_of::<u64>() {
            assert_eq!(
                words.at(i).load(),
                pattern(i),
                "allocated memory discarded/corrupted at byte {}",
                i * core::mem::size_of::<u64>()
            );
        }

        let now = m.value([0i64; 2]);
        assert_eq!(syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, now.0]), 0);
        let [start_sec, start_nsec] = start.load();
        let [now_sec, now_nsec] = now.load();
        let elapsed_seconds = now_sec - start_sec;
        if elapsed_seconds > SECONDS || (elapsed_seconds == SECONDS && now_nsec >= start_nsec) {
            break;
        }

        let delay = m.value([0i64, DELAY_NS]);
        loop {
            let result = syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, delay.0, delay.0]);
            if result >= 0 {
                break;
            }
            assert_eq!(-result, EINTR);
        }
    }
}

pub fn main() {
    let mut m = User::new(0x8000);
    allocated_contents_survive_reclamation(&mut m);
    exit_group(0)
}
