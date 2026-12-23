//! DragonOS, `slab_memory_accounting.cc`: `/proc/meminfo` reports the whole
//! slab as unreclaimable (`SReclaimable` is 0 and `SUnreclaim` is `Slab`),
//! `/proc/vmstat` reports no reclaimable slab pages, and `sysinfo` reports a
//! `freeram` that agrees with `MemFree`, within the churn that two snapshots
//! allow. From `slab_memory_accounting.cc`.
#![forbid(unsafe_code)]

use kmiri_user::*;

const READ: usize = 0;
const CLOSE: usize = 3;
const SYSINFO: usize = 99;
const OPENAT: usize = 257;

const AT_FDCWD: isize = -100;
const O_RDONLY: usize = 0;

/// The two files that the test reads.
const MEMINFO: &str = "/proc/meminfo";
const VMSTAT: &str = "/proc/vmstat";

/// The buffer of the `std::ifstream`, which holds the whole of either file.
const READ_CAP: usize = 8191;

/// How many entries the map of `/proc/meminfo` can hold; the file has a few
/// dozen lines.
const MEMINFO_CAP: usize = 256;

/// `struct sysinfo` of `<sys/sysinfo.h>`: 112 bytes, of which the test reads
/// `totalram`, `freeram` and `mem_unit`.
const SYSINFO_SIZE: usize = 112;
const SYSINFO_TOTALRAM: usize = 32;
const SYSINFO_FREERAM: usize = 40;
const SYSINFO_MEM_UNIT: usize = 104;

/// What a `std::ifstream` has read: the bytes of the file, and how many.
#[derive(Clone, Copy)]
struct Text {
    bytes: UPtr<u8>,
    len: usize,
}

/// The whitespace that `operator>>` skips.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

impl Text {
    /// `input >> word`: where the word begins and how many bytes it has, or
    /// `None` at the end of the file.
    fn word(&self, at: &mut usize) -> Option<(usize, usize)> {
        while *at < self.len && is_space(self.bytes.at(*at).load()) {
            *at += 1;
        }
        let start = *at;
        while *at < self.len && !is_space(self.bytes.at(*at).load()) {
            *at += 1;
        }
        (*at > start).then_some((start, *at - start))
    }

    /// `input >> value`: the number, or `None` where the extraction fails.
    fn number(&self, at: &mut usize) -> Option<u64> {
        while *at < self.len && is_space(self.bytes.at(*at).load()) {
            *at += 1;
        }
        let start = *at;
        let mut value = 0u64;
        while *at < self.len && self.bytes.at(*at).load().is_ascii_digit() {
            value = value
                .wrapping_mul(10)
                .wrapping_add((self.bytes.at(*at).load() - b'0') as u64);
            *at += 1;
        }
        (*at > start).then_some(value)
    }

    /// Whether the `len` bytes at `at` are `bytes`.
    fn holds(&self, at: usize, len: usize, bytes: &[u8]) -> bool {
        len == bytes.len()
            && bytes
                .iter()
                .enumerate()
                .all(|(i, &byte)| self.bytes.at(at + i).load() == byte)
    }
}

/// One entry of the map: where its key is in the text, and its value.
#[derive(Clone, Copy)]
struct Entry {
    at: usize,
    len: usize,
    value: u64,
}

/// The `std::unordered_map<std::string, uint64_t>` that the C program fills
/// from `/proc/meminfo`: its keys are words of the file.
struct Meminfo {
    text: Text,
    entries: [Entry; MEMINFO_CAP],
    len: usize,
}

/// Whether the `a` bytes at `a_at` are the `b` bytes at `b_at`.
fn same(text: UPtr<u8>, a_at: usize, a: usize, b_at: usize, b: usize) -> bool {
    a == b && (0..a).all(|i| text.at(a_at + i).load() == text.at(b_at + i).load())
}

impl Meminfo {
    /// `values`, empty.
    fn new(text: Text) -> Self {
        Meminfo {
            text,
            entries: [Entry {
                at: 0,
                len: 0,
                value: 0,
            }; MEMINFO_CAP],
            len: 0,
        }
    }

    /// `values.empty()`.
    fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// `values.count(key) != 0`.
    fn count(&self, key: &[u8]) -> bool {
        self.get(key).is_some()
    }

    /// `values[key]`, where it is.
    fn get(&self, key: &[u8]) -> Option<u64> {
        self.entries[..self.len]
            .iter()
            .find(|entry| self.text.holds(entry.at, entry.len, key))
            .map(|entry| entry.value)
    }

    /// `(*values)[key] = value`.
    fn insert(&mut self, key: (usize, usize), value: u64) {
        let text = self.text.bytes;
        let found = self.entries[..self.len]
            .iter_mut()
            .find(|entry| same(text, entry.at, entry.len, key.0, key.1));
        match found {
            Some(entry) => entry.value = value,
            None => {
                assert!(
                    self.len < MEMINFO_CAP,
                    "the map of the C program holds more than {MEMINFO_CAP} entries"
                );
                self.entries[self.len] = Entry {
                    at: key.0,
                    len: key.1,
                    value,
                };
                self.len += 1;
            }
        }
    }
}

/// `std::ifstream input(path)`: the whole file, in the buffer of the stream.
fn read_file(m: &mut User, path: &str) -> Option<Text> {
    let path = m.str(path);
    let fd = syscall(OPENAT, &[AT_FDCWD as usize, path, O_RDONLY, 0]);
    if fd < 0 {
        return None;
    }
    let bytes = m.room::<u8>(READ_CAP);
    let count = syscall(READ, &[fd as usize, bytes.0, READ_CAP]);
    syscall(CLOSE, &[fd as usize]);
    if count <= 0 {
        return None;
    }
    Some(Text {
        bytes,
        len: count as usize,
    })
}

/// `ReadMeminfo`: the map that `/proc/meminfo` fills, or `None` where the C
/// returns `false`.
fn read_meminfo(m: &mut User) -> Option<Meminfo> {
    let text = read_file(m, MEMINFO)?;
    let mut values = Meminfo::new(text);
    let mut at = 0;
    while let Some((key_at, key_len)) = text.word(&mut at) {
        let value = match text.number(&mut at) {
            Some(value) => value,
            None => break,
        };
        if text.word(&mut at).is_none() {
            break;
        }
        // `if (!key.empty() && key.back() == ':') key.pop_back();`
        let mut len = key_len;
        if len > 0 && text.bytes.at(key_at + len - 1).load() == b':' {
            len -= 1;
        }
        values.insert((key_at, len), value);
    }
    (!values.is_empty()).then_some(values)
}

/// `ReadVmstat`: the value of `wanted` in `/proc/vmstat`, or `None` where the C
/// returns `false`.
fn read_vmstat(m: &mut User, wanted: &[u8]) -> Option<u64> {
    let text = read_file(m, VMSTAT)?;
    let mut at = 0;
    while let Some((key_at, key_len)) = text.word(&mut at) {
        let current = match text.number(&mut at) {
            Some(current) => current,
            None => break,
        };
        if text.holds(key_at, key_len, wanted) {
            return Some(current);
        }
    }
    None
}

/// `struct sysinfo`, as the kernel fills it: the three fields of the test.
#[derive(Clone, Copy)]
struct Sysinfo {
    totalram: u64,
    freeram: u64,
    mem_unit: u32,
}

impl Sysinfo {
    /// The fields of the structure at `at`.
    fn load(at: UPtr<u8>) -> Self {
        Sysinfo {
            totalram: at.field::<u64>(SYSINFO_TOTALRAM).load(),
            freeram: at.field::<u64>(SYSINFO_FREERAM).load(),
            mem_unit: at.field::<u32>(SYSINFO_MEM_UNIT).load(),
        }
    }
}

/// `SysinfoFreeKilobytes`: `freeram * mem_unit >> 10`, in 128 bits.
fn sysinfo_free_kilobytes(info: &Sysinfo) -> u64 {
    ((info.freeram as u128 * info.mem_unit as u128) >> 10) as u64
}

/// `AbsoluteDifference`.
fn absolute_difference(left: u64, right: u64) -> u64 {
    if left > right {
        left - right
    } else {
        right - left
    }
}

/// `SlabMemoryAccounting.MeminfoReportsResidentSlabAsUnreclaimable`.
fn meminfo_reports_resident_slab_as_unreclaimable(m: &mut User) {
    let values = read_meminfo(m);
    assert!(values.is_some(), "ReadMeminfo failed");
    let values = values.unwrap();
    assert!(values.count(b"Slab"), "no Slab in /proc/meminfo");
    assert!(
        values.count(b"SReclaimable"),
        "no SReclaimable in /proc/meminfo"
    );
    assert!(
        values.count(b"SUnreclaim"),
        "no SUnreclaim in /proc/meminfo"
    );

    let slab = values.get(b"Slab").unwrap();
    assert!(slab > 0, "Slab is {slab}");
    assert_eq!(slab % 4, 0, "Slab is {slab}");
    assert_eq!(values.get(b"SReclaimable"), Some(0));
    assert_eq!(values.get(b"SUnreclaim"), Some(slab));
}

/// `SlabMemoryAccounting.VmstatReportsResidentSlabPages`.
fn vmstat_reports_resident_slab_pages(m: &mut User) {
    let reclaimable = read_vmstat(m, b"nr_slab_reclaimable");
    assert!(
        reclaimable.is_some(),
        "no nr_slab_reclaimable in /proc/vmstat"
    );
    let unreclaimable = read_vmstat(m, b"nr_slab_unreclaimable");
    assert!(
        unreclaimable.is_some(),
        "no nr_slab_unreclaimable in /proc/vmstat"
    );

    let reclaimable = reclaimable.unwrap();
    let unreclaimable = unreclaimable.unwrap();
    assert_eq!(reclaimable, 0, "nr_slab_reclaimable is {reclaimable}");
    assert!(
        unreclaimable > 0,
        "nr_slab_unreclaimable is {unreclaimable}"
    );
}

/// `SlabMemoryAccounting.SysinfoReportsSaneBuddyMemory`.
fn sysinfo_reports_sane_buddy_memory(m: &mut User) {
    let before = m.room::<u8>(SYSINFO_SIZE);
    let after = m.room::<u8>(SYSINFO_SIZE);
    assert_eq!(syscall(SYSINFO, &[before.0]), 0);

    let values = read_meminfo(m);
    assert!(values.is_some(), "ReadMeminfo failed");
    let values = values.unwrap();
    assert!(values.count(b"MemFree"), "no MemFree in /proc/meminfo");
    assert!(values.count(b"MemTotal"), "no MemTotal in /proc/meminfo");
    assert!(
        values.count(b"MemAvailable"),
        "no MemAvailable in /proc/meminfo"
    );
    let mem_available = values.get(b"MemAvailable").unwrap();
    let mem_total = values.get(b"MemTotal").unwrap();
    assert!(
        mem_available <= mem_total,
        "MemAvailable is {mem_available}, MemTotal is {mem_total}"
    );
    assert_eq!(syscall(SYSINFO, &[after.0]), 0);

    let before = Sysinfo::load(before);
    let after = Sysinfo::load(after);
    assert!(before.mem_unit > 0, "mem_unit is {}", before.mem_unit);
    assert!(before.totalram > 0, "totalram is {}", before.totalram);
    assert!(
        before.freeram <= before.totalram,
        "freeram is {}, totalram is {}",
        before.freeram,
        before.totalram
    );
    assert_eq!(after.mem_unit, before.mem_unit);

    let memfree_kb = values.get(b"MemFree").unwrap();
    let delta_before = absolute_difference(sysinfo_free_kilobytes(&before), memfree_kb);
    let delta_after = absolute_difference(sysinfo_free_kilobytes(&after), memfree_kb);
    // These are independent snapshots: bounded allocator/scheduler churn is
    // allowed, while the old multi-megabyte slab-free overcount is not.
    assert!(
        delta_before.min(delta_after) <= 256,
        "MemFree is {memfree_kb} kB, sysinfo gives {} or {} kB",
        sysinfo_free_kilobytes(&before),
        sysinfo_free_kilobytes(&after)
    );
}

pub fn main() {
    let mut m = User::new(0x10000);
    meminfo_reports_resident_slab_as_unreclaimable(&mut m);
    vmstat_reports_resident_slab_pages(&mut m);
    sysinfo_reports_sane_buddy_memory(&mut m);
    exit_group(0)
}
