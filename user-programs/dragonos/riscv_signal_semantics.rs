//! DragonOS' `riscv_signal_semantics.cc`: what a handler is given and what
//! `rt_sigreturn` gives back, what the kernel saves of the alternate stack, how
//! a mapping that ends, a page without permission and an unmapped page report
//! their faults, and how protection and resident data survive a fork. Every
//! case runs in a disposable child, as the test's `RunChild` makes it.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const READ: usize = 0;
const WRITE: usize = 1;
const CLOSE: usize = 3;
const MMAP: usize = 9;
const MPROTECT: usize = 10;
const MUNMAP: usize = 11;
const RT_SIGACTION: usize = 13;
const RT_SIGPROCMASK: usize = 14;
const ALARM: usize = 37;
const GETPID: usize = 39;
const KILL: usize = 62;
const WAIT4: usize = 61;
const FTRUNCATE: usize = 77;
const UNLINK: usize = 87;
const SIGALTSTACK: usize = 131;
const GETTID: usize = 186;
const CLOCK_GETTIME: usize = 228;
const CLOCK_NANOSLEEP: usize = 230;
const TGKILL: usize = 234;
const OPENAT: usize = 257;
const PIPE2: usize = 293;
const PRLIMIT64: usize = 302;

// Signals, and what a fault reports.
const SIG_DFL: usize = 0;
const SIGBUS: i32 = 7;
const SIGUSR1: i32 = 10;
const SIGSEGV: i32 = 11;
const SIGUSR2: i32 = 12;
const SIGALRM: i32 = 14;
const SIGKILL: usize = 9;
const BUS_ADRERR: i32 = 2;
const SEGV_MAPERR: i32 = 1;
const SEGV_ACCERR: i32 = 2;

// `sigaction` flags, `sigprocmask` how, and `sigaltstack` flags.
const SA_SIGINFO: usize = 4;
const SA_ONSTACK: usize = 0x0800_0000;
/// An `int` in C, which the C library extends with its sign.
const SA_RESETHAND: usize = i32::MIN as usize;
const SIG_SETMASK: usize = 2;
const SS_ONSTACK: i32 = 1;

// `mmap`, `open`, `wait`, and errors.
const PROT_NONE: usize = 0;
const PROT_READ: usize = 1;
const PROT_WRITE: usize = 2;
const MAP_SHARED: usize = 1;
const MAP_PRIVATE: usize = 2;
const MAP_ANONYMOUS: usize = 0x20;
const O_RDWR: usize = 2;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const AT_FDCWD: isize = -100;
const WNOHANG: usize = 1;
const RLIMIT_CORE: usize = 4;
const EINTR: isize = 4;
const EIO: i32 = 5;
const ETIMEDOUT: i32 = 110;
const CLOCK_REALTIME: usize = 0;
const CLOCK_MONOTONIC: usize = 1;
const PAGE: usize = 4096;

// `ucontext_t` begins with `uc_flags`, `uc_link` and `uc_stack`.
const UC_STACK_SP: usize = 16;
const UC_STACK_FLAGS: usize = 24;
const UC_STACK_SIZE: usize = 32;
// `siginfo_t` begins with `si_signo`, `si_errno`, `si_code`, then the union.
const SI_SIGNO: usize = 0;
const SI_CODE: usize = 8;
const SI_ADDR: usize = 16;
// `stack_t`.
const SS_SP: usize = 0;
const SS_FLAGS: usize = 8;
const SS_SIZE: usize = 16;

// The cases of `Fault`.
const TRUNCATED_READ: i32 = 0;
const TRUNCATED_WRITE: i32 = 1;
const UNPOPULATED_TRUNCATED_READ: i32 = 2;
const UNPOPULATED_TRUNCATED_WRITE: i32 = 3;
const PROTECTION: i32 = 4;
const READ_ONLY_WRITE: i32 = 5;
const UNMAPPED: i32 = 6;

/// The C program's globals, which its handlers read and write: user memory at
/// a constant address, because a handler captures nothing.
const GLOBALS: usize = 0x1000_0000;
const HANDLED: UPtr<i32> = UPtr::new(GLOBALS);
const INNER_HANDLED: UPtr<i32> = UPtr::new(GLOBALS + 4);
const ALT_BEGIN: UPtr<usize> = UPtr::new(GLOBALS + 8);
const ALT_SIZE: UPtr<usize> = UPtr::new(GLOBALS + 16);
const EXPECTED_SIGNAL: UPtr<i32> = UPtr::new(GLOBALS + 24);
const EXPECTED_CODE: UPtr<i32> = UPtr::new(GLOBALS + 28);
const EXPECTED_ADDRESS: UPtr<usize> = UPtr::new(GLOBALS + 32);
/// Room that a handler gives the kernel for what it fills in.
const SCRATCH: usize = GLOBALS + 0x100;

/// `raise`: the C library sends the signal to the calling thread.
fn raise(signal: i32) -> isize {
    let tid = syscall(GETTID, &[]);
    let pid = syscall(GETPID, &[]);
    syscall(TGKILL, &[pid as usize, tid as usize, signal as usize])
}

fn wifexited(status: i32) -> bool {
    status & 0x7f == 0
}

fn wexitstatus(status: i32) -> i32 {
    (status >> 8) & 0xff
}

fn wifsignaled(status: i32) -> bool {
    !matches!(status & 0x7f, 0 | 0x7f)
}

fn wtermsig(status: i32) -> i32 {
    status & 0x7f
}

/// `ExpectSuccess`: the child ended by exiting, with 0.
fn expect_success(status: i32) {
    assert!(status >= 0);
    assert!(wifexited(status));
    assert_eq!(wexitstatus(status), 0);
}

/// What `RunChild` does before the body: no core dump, SIGALRM at its
/// default, no blocked signal, and an alarm that bounds a broken signal
/// return.
fn child_setup(m: &mut User) {
    let limit = m.value([0u64; 2]);
    syscall(PRLIMIT64, &[0, RLIMIT_CORE, limit.0, 0]);
    let action = m.room::<[usize; 4]>(1);
    sigaction(SIGALRM as usize, action, SIG_DFL, 0, 0, 0);
    let empty = m.value(0u64);
    syscall(RT_SIGPROCMASK, &[SIG_SETMASK, empty.0, 0, 8]);
    syscall(ALARM, &[5]);
}

/// `kill(child, SIGKILL)`, then `waitpid` for it.
fn reap(child: usize, status: usize) {
    syscall(KILL, &[child, SIGKILL]);
    loop {
        let result = syscall(WAIT4, &[child, status, 0, 0]);
        if !(result < 0 && result == -EINTR) {
            return;
        }
    }
}

/// `RunChild`: the body runs in a child of this process, and the parent waits
/// for it, polling and sleeping, until it has ended; a child that takes too
/// long is killed.
fn run_child(m: &mut User, body: fn(&mut User, i32) -> usize, argument: i32) -> i32 {
    let mut memory = *m;
    let child = fork_tid(m.room(1), move || {
        child_setup(&mut memory);
        body(&mut memory, argument)
    });
    if child < 0 {
        return child as i32;
    }
    let child = child as usize;
    let start = m.room::<i64>(2);
    if syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, start.0]) != 0 {
        reap(child, 0);
        return -EIO;
    }
    let status = m.value(0i32);
    let now = m.room::<i64>(2);
    let pause = m.room::<i64>(2);
    pause.at(0).store(0);
    pause.at(1).store(10_000_000);
    loop {
        let result = syscall(WAIT4, &[child, status.0, WNOHANG, 0]);
        if result == child as isize {
            return status.load();
        }
        if result < 0 && result != -EINTR {
            return result as i32;
        }
        if syscall(CLOCK_GETTIME, &[CLOCK_MONOTONIC, now.0]) != 0
            || now.at(0).load() - start.at(0).load() >= 10
        {
            reap(child, status.0);
            return -ETIMEDOUT;
        }
        syscall(CLOCK_NANOSLEEP, &[CLOCK_REALTIME, 0, pause.0, 0]);
    }
}

/// `ReturningHandler`: SIGUSR1, with its `siginfo` and its context.
fn returning_handler(signal: Signal) {
    assert_eq!(signal.number, SIGUSR1);
    assert!(signal.info.0 != 0);
    assert_eq!(signal.info.field::<i32>(SI_SIGNO).load(), SIGUSR1);
    assert!(signal.context.0 != 0);
    HANDLED.store(1);
}

/// `LibcDelivery`: a handler that returns, and the mask that `rt_sigreturn`
/// restores for the next delivery.
fn libc_delivery(m: &mut User, _: i32) -> usize {
    HANDLED.store(0);
    let action = m.room::<[usize; 4]>(1);
    let returning = handler(returning_handler);
    assert_eq!(
        sigaction(SIGUSR1 as usize, action, returning, SA_SIGINFO, 0, 0),
        0
    );
    assert_eq!(raise(SIGUSR1), 0);
    assert_eq!(HANDLED.load(), 1);
    // A second delivery checks that rt_sigreturn restored the blocked mask.
    HANDLED.store(0);
    assert_eq!(raise(SIGUSR1), 0);
    assert_eq!(HANDLED.load(), 1);
    0
}

/// `ResetHandler`: SA_RESETHAND has made the disposition the default one.
fn reset_handler(_: Signal) {
    let current = UPtr::<[usize; 4]>::new(SCRATCH);
    assert_eq!(
        syscall(RT_SIGACTION, &[SIGUSR1 as usize, 0, current.0, 8]),
        0
    );
    assert_eq!(current.field::<usize>(0).load(), SIG_DFL);
    HANDLED.store(1);
}

/// `ResetHand`: with SA_RESETHAND a second delivery takes the default
/// disposition, which ends the process.
fn reset_hand(m: &mut User, second_delivery: i32) -> usize {
    HANDLED.store(0);
    let action = m.room::<[usize; 4]>(1);
    let resetting = handler(reset_handler);
    assert_eq!(
        sigaction(SIGUSR1 as usize, action, resetting, SA_RESETHAND, 0, 0),
        0
    );
    assert_eq!(raise(SIGUSR1), 0);
    assert_eq!(HANDLED.load(), 1);
    if second_delivery != 0 {
        raise(SIGUSR1);
        exit_group(23);
    }
    0
}

/// `AltstackHandler`: the kernel saves the configured `uc_stack` flags, while
/// `sigaltstack` reports that the process is on the stack.
fn altstack_handler(signal: Signal) {
    let alt_begin = ALT_BEGIN.load();
    let alt_size = ALT_SIZE.load();
    let context = signal.context;
    // The C checks the address of a local. The signal frame, which the kernel
    // puts on the stack of the handler, stands for it.
    assert!(context.0 >= alt_begin && context.0 - alt_begin < alt_size);
    assert_eq!(context.field::<usize>(UC_STACK_SP).load(), alt_begin);
    assert_eq!(context.field::<usize>(UC_STACK_SIZE).load(), alt_size);
    assert_eq!(context.field::<i32>(UC_STACK_FLAGS).load(), 0);
    let queried = UPtr::<[usize; 3]>::new(SCRATCH);
    // The handler that this one interrupts has used the same memory.
    queried.store([0; 3]);
    assert_eq!(syscall(SIGALTSTACK, &[0, queried.0]), 0);
    assert_eq!(queried.field::<i32>(SS_FLAGS).load(), SS_ONSTACK);
    assert_eq!(queried.field::<usize>(SS_SP).load(), alt_begin);
    assert_eq!(queried.field::<usize>(SS_SIZE).load(), alt_size);
    if signal.number == SIGUSR2 {
        INNER_HANDLED.store(1);
        return;
    }
    assert_eq!(signal.number, SIGUSR1);
    assert_eq!(raise(SIGUSR2), 0);
    assert_eq!(INNER_HANDLED.load(), 1);
}

/// `NestedAltstack`: a nested delivery on the same alternate stack, and what
/// `sigaltstack` reports from inside it and after it.
fn nested_altstack(m: &mut User, _: i32) -> usize {
    ALT_SIZE.store(128 * 1024);
    let memory = ok(syscall(
        MMAP,
        &[
            0,
            ALT_SIZE.load(),
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    ALT_BEGIN.store(memory);
    let alternate = m.room::<[usize; 3]>(1);
    alternate.field::<usize>(SS_SP).store(memory);
    alternate.field::<i32>(SS_FLAGS).store(0);
    alternate.field::<usize>(SS_SIZE).store(ALT_SIZE.load());
    assert_eq!(syscall(SIGALTSTACK, &[alternate.0, 0]), 0);
    let action = m.room::<[usize; 4]>(1);
    let altstack = handler(altstack_handler);
    assert_eq!(
        sigaction(
            SIGUSR1 as usize,
            action,
            altstack,
            SA_SIGINFO | SA_ONSTACK,
            0,
            0
        ),
        0
    );
    assert_eq!(
        sigaction(
            SIGUSR2 as usize,
            action,
            altstack,
            SA_SIGINFO | SA_ONSTACK,
            0,
            0
        ),
        0
    );
    INNER_HANDLED.store(0);
    assert_eq!(raise(SIGUSR1), 0);
    assert_eq!(INNER_HANDLED.load(), 1);
    let queried = m.room::<[usize; 3]>(1);
    assert_eq!(syscall(SIGALTSTACK, &[0, queried.0]), 0);
    assert_eq!(queried.field::<i32>(SS_FLAGS).load(), 0);
    0
}

/// `FaultHandler`: the signal, the code and the address that the kernel
/// reports, then a clean exit.
fn fault_handler(signal: Signal) {
    assert_eq!(signal.number, EXPECTED_SIGNAL.load());
    assert!(signal.info.0 != 0);
    assert_eq!(
        signal.info.field::<i32>(SI_SIGNO).load(),
        EXPECTED_SIGNAL.load()
    );
    assert_eq!(
        signal.info.field::<i32>(SI_CODE).load(),
        EXPECTED_CODE.load()
    );
    assert_eq!(
        signal.info.field::<usize>(SI_ADDR).load(),
        EXPECTED_ADDRESS.load()
    );
    exit_group(0);
}

/// Whether `Fault` maps a file and truncates it.
fn truncates(kind: i32) -> bool {
    kind == TRUNCATED_READ
        || kind == TRUNCATED_WRITE
        || kind == UNPOPULATED_TRUNCATED_READ
        || kind == UNPOPULATED_TRUNCATED_WRITE
}

/// Whether `Fault` stores to the address that must fault.
fn stores(kind: i32) -> bool {
    kind == TRUNCATED_WRITE || kind == UNPOPULATED_TRUNCATED_WRITE || kind == READ_ONLY_WRITE
}

/// `Fault`: a mapping that ends, a page that was never populated, a page with
/// no permission, a read-only page and an unmapped page each report their own
/// signal, code and address.
fn fault(m: &mut User, kind: i32) -> usize {
    if truncates(kind) {
        let path = m.str("/tmp/dunitest-signal-AAAAAA");
        let fd = ok(syscall(
            OPENAT,
            &[AT_FDCWD as usize, path, O_RDWR | O_CREAT | O_EXCL, 0o600],
        ));
        syscall(UNLINK, &[path]);
        assert_eq!(syscall(FTRUNCATE, &[fd, 2 * PAGE]), 0);
        let mapped = ok(syscall(
            MMAP,
            &[0, 2 * PAGE, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0],
        ));
        // Exercise both first fault beyond the new EOF and invalidation of a
        // PTE installed before truncation. Neither access may extend the
        // backing file.
        if kind == TRUNCATED_READ || kind == TRUNCATED_WRITE {
            UPtr::<u8>::new(mapped + PAGE).store(0x5a);
        }
        assert_eq!(syscall(FTRUNCATE, &[fd, PAGE]), 0);
        syscall(CLOSE, &[fd]);
        EXPECTED_SIGNAL.store(SIGBUS);
        EXPECTED_CODE.store(BUS_ADRERR);
        // Use an interior byte to detect accidental page-rounding of si_addr.
        EXPECTED_ADDRESS.store(mapped + PAGE + 37);
    } else {
        let protection = if kind == READ_ONLY_WRITE {
            PROT_READ
        } else {
            PROT_NONE
        };
        let mapped = ok(syscall(
            MMAP,
            &[
                0,
                PAGE,
                protection,
                MAP_PRIVATE | MAP_ANONYMOUS,
                usize::MAX,
                0,
            ],
        ));
        EXPECTED_SIGNAL.store(SIGSEGV);
        EXPECTED_CODE.store(if kind == UNMAPPED {
            SEGV_MAPERR
        } else {
            SEGV_ACCERR
        });
        EXPECTED_ADDRESS.store(mapped + 37);
        if kind == UNMAPPED {
            assert_eq!(syscall(MUNMAP, &[mapped, PAGE]), 0);
        }
    }
    let action = m.room::<[usize; 4]>(1);
    let faulting = handler(fault_handler);
    assert_eq!(
        sigaction(
            EXPECTED_SIGNAL.load() as usize,
            action,
            faulting,
            SA_SIGINFO,
            0,
            0
        ),
        0
    );
    let address = UPtr::<u8>::new(EXPECTED_ADDRESS.load());
    if stores(kind) {
        address.store(0x33);
    } else {
        core::hint::black_box(address.load());
    }
    // The access must fault: a successful load or store is a failure.
    exit_group(51)
}

/// `ProtectionRoundTrip`: taking a page's permission away and giving it back
/// keeps what it held.
fn protection_round_trip(_m: &mut User, _: i32) -> usize {
    let memory = ok(syscall(
        MMAP,
        &[
            0,
            PAGE,
            PROT_NONE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    let bytes = UPtr::<u8>::new(memory);
    assert_eq!(
        syscall(MPROTECT, &[memory, PAGE, PROT_READ | PROT_WRITE]),
        0
    );
    assert_eq!(bytes.at(37).load(), 0);
    bytes.at(37).store(0xa5);
    bytes.at(PAGE - 1).store(0x5a);
    assert_eq!(syscall(MPROTECT, &[memory, PAGE, PROT_NONE]), 0);
    assert_eq!(
        syscall(MPROTECT, &[memory, PAGE, PROT_READ | PROT_WRITE]),
        0
    );
    assert_eq!(bytes.at(37).load(), 0xa5);
    assert_eq!(bytes.at(PAGE - 1).load(), 0x5a);
    bytes.at(37).store(0x33);
    assert_eq!(bytes.at(37).load(), 0x33);
    0
}

/// `InheritedProtection`: a child of `ForkProtection`, which inherits the page
/// with no permission and the data that its parent left on it.
fn inherited_protection(m: &mut User, restore: i32) -> usize {
    if restore != 0 {
        let page = EXPECTED_ADDRESS.load() - 37;
        assert_eq!(syscall(MPROTECT, &[page, PAGE, PROT_READ | PROT_WRITE]), 0);
        let byte = UPtr::<u8>::new(EXPECTED_ADDRESS.load());
        assert_eq!(byte.load(), 0xa5);
        if restore == 1 {
            byte.store(0x33);
            assert_eq!(byte.load(), 0x33);
        } else {
            // The first write comes from copy_to_user, before any user store
            // has broken COW in this child. It must also preserve the parent's
            // page.
            let descriptors = m.room::<i32>(2);
            assert_eq!(syscall(PIPE2, &[descriptors.0, 0]), 0);
            let replacement = m.value(0x66u8);
            let read_end = descriptors.at(0).load() as usize;
            let write_end = descriptors.at(1).load() as usize;
            assert_eq!(syscall(WRITE, &[write_end, replacement.0, 1]), 1);
            assert_eq!(syscall(READ, &[read_end, EXPECTED_ADDRESS.load(), 1]), 1);
            syscall(CLOSE, &[read_end]);
            syscall(CLOSE, &[write_end]);
            assert_eq!(byte.load(), replacement.load());
        }
        return 0;
    }
    let action = m.room::<[usize; 4]>(1);
    let faulting = handler(fault_handler);
    assert_eq!(
        sigaction(SIGSEGV as usize, action, faulting, SA_SIGINFO, 0, 0),
        0
    );
    let byte = UPtr::<u8>::new(EXPECTED_ADDRESS.load());
    core::hint::black_box(byte.load());
    // The load must fault: reaching this is a failure.
    exit_group(83)
}

/// `ForkProtection`: the page with no permission, and the data on it, are
/// inherited by children, which break COW independently.
fn fork_protection(m: &mut User, _: i32) -> usize {
    let memory = ok(syscall(
        MMAP,
        &[
            0,
            PAGE,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            usize::MAX,
            0,
        ],
    ));
    let bytes = UPtr::<u8>::new(memory);
    bytes.at(37).store(0xa5);
    assert_eq!(syscall(MPROTECT, &[memory, PAGE, PROT_NONE]), 0);
    EXPECTED_SIGNAL.store(SIGSEGV);
    EXPECTED_CODE.store(SEGV_ACCERR);
    EXPECTED_ADDRESS.store(memory + 37);
    // Check inherited protection, then independent user and kernel COW writes.
    for restore in 0..3 {
        let status = run_child(m, inherited_protection, restore);
        assert!(status >= 0);
        assert!(wifexited(status));
        assert_eq!(wexitstatus(status), 0);
        assert_eq!(
            syscall(MPROTECT, &[memory, PAGE, PROT_READ | PROT_WRITE]),
            0
        );
        assert_eq!(bytes.at(37).load(), 0xa5);
        assert_eq!(syscall(MPROTECT, &[memory, PAGE, PROT_NONE]), 0);
    }
    0
}

pub fn main() {
    User::fixed(GLOBALS, 0x1000);
    let mut m = User::new(0x8000);

    // LibcHandlerReturnsAndRestoresMask
    expect_success(run_child(&mut m, libc_delivery, 0));
    // ResetHandIsDefaultInsideHandler
    expect_success(run_child(&mut m, reset_hand, 0));
    // ResetHandSecondDeliveryUsesDefaultDisposition
    let status = run_child(&mut m, reset_hand, 1);
    assert!(status >= 0);
    assert!(wifsignaled(status));
    assert_eq!(wtermsig(status), SIGUSR1);
    // NestedAltstackSavesConfiguredFlags
    expect_success(run_child(&mut m, nested_altstack, 0));
    // TruncatedMappedReadReportsBusAddress
    expect_success(run_child(&mut m, fault, TRUNCATED_READ));
    // TruncatedMappedWriteReportsBusAddress
    expect_success(run_child(&mut m, fault, TRUNCATED_WRITE));
    // UnpopulatedTruncatedReadReportsBusAddress
    expect_success(run_child(&mut m, fault, UNPOPULATED_TRUNCATED_READ));
    // UnpopulatedTruncatedWriteReportsBusAddress
    expect_success(run_child(&mut m, fault, UNPOPULATED_TRUNCATED_WRITE));
    // ProtectionFaultReportsAccerrAndAddress
    expect_success(run_child(&mut m, fault, PROTECTION));
    // ReadOnlyWriteReportsAccerrAndAddress
    expect_success(run_child(&mut m, fault, READ_ONLY_WRITE));
    // ProtectionRoundTripPreservesResidentData
    expect_success(run_child(&mut m, protection_round_trip, 0));
    // ForkInheritsProtectionAndResidentData
    expect_success(run_child(&mut m, fork_protection, 0));
    // UnmappedFaultReportsMaperrAndAddress
    expect_success(run_child(&mut m, fault, UNMAPPED));

    // RawRtSigactionUsesRiscvLayout
    skip("the layout of rt_sigaction on 64-bit RISC-V, only there");
    exit_group(0)
}
