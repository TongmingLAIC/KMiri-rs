// Auto-generated from Redox/redox-os/tests/manifest.toml by sync_manifest.py.
// Do not edit by hand; re-run `python3 Redox/redox-os/scripts/sync_manifest.py --write`.
#![allow(dead_code)]

pub fn is_manifest_case(case: &str) -> bool {
    matches!(case, "relibc/fcntl/create" | "relibc/fcntl/fcntl" | "relibc/stdio/sprintf" | "relibc/string/strlen" | "relibc/sys_mman/mmap" | "relibc/sys_mman/posix_madvise" | "relibc/sys_uio/basic" | "relibc/time/gettimeofday" | "relibc/unistd/dup" | "relibc/unistd/fsync" | "relibc/unistd/ftruncate" | "relibc/unistd/pipe" | "relibc/unistd/write" | "relibc/pthread/thread_fork" | "acid/efault" | "os-test/basic/time/clock_gettime")
}

pub fn is_c2mir(case: &str) -> bool {
    matches!(case, "relibc/fcntl/fcntl" | "relibc/stdio/sprintf" | "relibc/string/strlen" | "relibc/sys_mman/posix_madvise" | "relibc/sys_uio/basic")
}

pub fn is_live(case: &str) -> bool {
    matches!(case, "relibc/fcntl/create" | "relibc/fcntl/fcntl" | "relibc/unistd/dup" | "relibc/unistd/fsync" | "relibc/unistd/ftruncate")
}

pub fn is_threaded(case: &str) -> bool {
    matches!(case, "relibc/pthread/thread_fork")
}

pub fn is_library_fork(case: &str) -> bool {
    matches!(case, "relibc/unistd/pipe" | "relibc/pthread/thread_fork")
}

pub fn client_count(case: &str) -> Option<usize> {
    match case {
        "relibc/fcntl/create" => Some(1),
        "relibc/fcntl/fcntl" => Some(1),
        "relibc/unistd/dup" => Some(1),
        "relibc/unistd/fsync" => Some(1),
        "relibc/unistd/ftruncate" => Some(1),
        "relibc/unistd/pipe" => Some(1),
        "relibc/pthread/thread_fork" => Some(16),
        _ if is_manifest_case(case) => Some(0),
        _ => None,
    }
}
