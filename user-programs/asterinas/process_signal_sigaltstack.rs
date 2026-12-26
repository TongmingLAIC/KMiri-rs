//! Asterinas, `process/signal/sigaltstack.c`: a handler that runs on an
//! alternate stack (`sigaltstack`), raises its own signal again, and checks
//! the `ucontext` that the kernel gives it: the stack bottom, its size and the
//! saved `rsp`, with `SS_DISABLE` and `SS_AUTODISARM`.
//! From `process/signal/sigaltstack.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

// System calls, by number.
const GETPID: usize = 39;
const SIGALTSTACK: usize = 131;
const GETTID: usize = 186;
const TGKILL: usize = 234;

// The signals.
const SIGUSR1: usize = 10;
const SIGUSR2: usize = 12;

// The flags of `sigaction`.
const SA_SIGINFO: usize = 4;
const SA_ONSTACK: usize = 0x0800_0000;
const SA_RESTART: usize = 0x1000_0000;
const SA_NODEFER: usize = 0x4000_0000;

// The flags of `stack_t.ss_flags`, as the C test defines them.
const SS_ONSTACK: i32 = 1;
const SS_DISABLE: i32 = 2;
const SS_AUTODISARM: i32 = 1 << 31;

// The error of a stack that is too small.
const ENOMEM: isize = 12;

/// `SIGSTKSZ + 40960`, with the `SIGSTKSZ` of the C test (13504 bytes).
const ALT_STACK_SIZE: usize = 54464;

// The `ucontext_t` of x86-64: `uc_stack` and the saved `rsp`.
const UC_STACK: usize = 16;
const UC_MCONTEXT: usize = 40;
const REG_RSP: usize = 15;

/// The globals of the C program, which its handlers find at constant
/// addresses: a handler captures nothing.
const GLOBALS: usize = 0x1000_0000;
const G_ALT_STACK_BASE: UPtr<usize> = UPtr::new(GLOBALS);
const RECURSION_LEVEL: UPtr<i32> = UPtr::new(GLOBALS + 0x08);
const SIGSTACK_ENABLED: UPtr<u8> = UPtr::new(GLOBALS + 0x0c);
const STACK_FLAGS: UPtr<i32> = UPtr::new(GLOBALS + 0x10);
const OLD_STACK: UPtr<[usize; 3]> = UPtr::new(GLOBALS + 0x18);
const CURRENT_STACK: UPtr<[usize; 3]> = UPtr::new(GLOBALS + 0x30);
/// The `stack_t` into which the handler's `sigaltstack` writes, before it is
/// copied to `OLD_STACK`.
const OLD_STACK_TMP: UPtr<[usize; 3]> = UPtr::new(GLOBALS + 0x48);

/// `raise`: the C library sends the signal to the calling thread.
fn raise(sig: usize) -> isize {
    let tid = syscall(GETTID, &[]) as usize;
    let pid = syscall(GETPID, &[]) as usize;
    syscall(TGKILL, &[pid, tid, sig])
}

/// `on_sig_stack`: checks the `uc_stack` and the saved `rsp` that the kernel
/// put into the `ucontext` of the handler.
fn on_sig_stack(uc: UPtr<u8>) -> i32 {
    let current_stack_flags = uc.field::<i32>(UC_STACK + 8).load();
    if RECURSION_LEVEL.load() > 1 && STACK_FLAGS.load() == SS_AUTODISARM {
        if current_stack_flags != SS_DISABLE {
            return -1;
        }
    } else if current_stack_flags != STACK_FLAGS.load() {
        return -1;
    }

    let stack_bottom = uc.field::<usize>(UC_STACK).load();
    let stack_size = uc.field::<usize>(UC_STACK + 16).load();
    let current_rsp = uc.field::<usize>(UC_MCONTEXT + REG_RSP * 8).load();

    if SIGSTACK_ENABLED.load() == 0 || (current_stack_flags & SS_DISABLE) != 0 {
        return if stack_bottom == 0 && stack_size == 0 {
            0
        } else {
            -1
        };
    }

    if RECURSION_LEVEL.load() > 1
        && (current_rsp < stack_bottom || current_rsp > stack_bottom + stack_size)
    {
        return -1;
    }

    if stack_bottom == G_ALT_STACK_BASE.load() && stack_size == ALT_STACK_SIZE {
        0
    } else {
        -1
    }
}

/// `signal_handler`: checks the stack that it runs on, records the alternate
/// stack at the first level, and raises `SIGUSR1` again up to the third level.
fn signal_handler(s: Signal) {
    RECURSION_LEVEL.store(RECURSION_LEVEL.load() + 1);

    assert_eq!(on_sig_stack(s.context), 0);

    if RECURSION_LEVEL.load() == 1 {
        assert_eq!(syscall(SIGALTSTACK, &[0, OLD_STACK_TMP.0]), 0);
        OLD_STACK.store(OLD_STACK_TMP.load());
    }

    if RECURSION_LEVEL.load() <= 3 {
        raise(SIGUSR1);
    }

    RECURSION_LEVEL.store(RECURSION_LEVEL.load() - 1);
}

/// `signal_handler2`: records the `uc_stack` that the kernel gives it.
fn signal_handler2(s: Signal) {
    let uc = s.context;
    CURRENT_STACK
        .field::<usize>(0)
        .store(uc.field::<usize>(UC_STACK).load());
    CURRENT_STACK
        .field::<i32>(8)
        .store(uc.field::<i32>(UC_STACK + 8).load());
    CURRENT_STACK
        .field::<usize>(16)
        .store(uc.field::<usize>(UC_STACK + 16).load());
}

/// `setup_malloc_stack`: the memory of the alternate stack. `malloc` is not
/// available here, so the stack is user memory of the program.
fn setup_malloc_stack(m: &mut User) {
    let stack = m.room::<u8>(ALT_STACK_SIZE);
    assert_ne!(stack.0, 0);
    G_ALT_STACK_BASE.store(stack.0);
}

/// `test_default_stack`: without an alternate stack, `sigaltstack` reports
/// `SS_DISABLE` and no stack.
fn test_default_stack(m: &mut User) {
    let default_stack = m.room::<[usize; 3]>(1);
    default_stack.store([0; 3]);

    assert_eq!(syscall(SIGALTSTACK, &[0, default_stack.0]), 0);
    assert_eq!(default_stack.field::<usize>(16).load(), 0);
    assert_eq!(default_stack.field::<usize>(0).load(), 0);
    assert_eq!(default_stack.field::<i32>(8).load(), SS_DISABLE);
}

/// `setup_sig_action`: the handler of `SIGUSR1`, which runs on the alternate
/// stack and may raise its own signal again.
fn setup_sig_action(m: &mut User) {
    let sa = m.room::<[usize; 4]>(1);
    assert_eq!(
        sigaction(
            SIGUSR1,
            sa,
            handler(signal_handler),
            SA_SIGINFO | SA_ONSTACK | SA_RESTART | SA_NODEFER,
            0,
            0
        ),
        0
    );
}

/// `test_raise_with_sigstack_disabled`: the handler runs without an alternate
/// stack, and must see `ss_flags` 0 (not `SS_DISABLE`, which Linux gives) and an
/// empty stack.
fn test_raise_with_sigstack_disabled(_m: &mut User) {
    assert_eq!(raise(SIGUSR1), 0);
}

/// `test_alt_stack`: sets the alternate stack.
fn test_alt_stack(m: &mut User) {
    let alt_stack = m.room::<[usize; 3]>(1);
    alt_stack.field::<usize>(0).store(G_ALT_STACK_BASE.load());
    alt_stack.field::<usize>(16).store(ALT_STACK_SIZE);
    alt_stack.field::<i32>(8).store(0);

    assert_eq!(syscall(SIGALTSTACK, &[alt_stack.0, 0]), 0);
    SIGSTACK_ENABLED.store(1);
}

/// `test_raise_with_sigstack_enabled`: the handler runs on the alternate
/// stack, and the `sigaltstack` that it makes reports it.
fn test_raise_with_sigstack_enabled(_m: &mut User) {
    assert_eq!(raise(SIGUSR1), 0);
    assert_eq!(OLD_STACK.field::<i32>(8).load(), SS_ONSTACK);
    assert_eq!(OLD_STACK.field::<usize>(0).load(), G_ALT_STACK_BASE.load());
    assert_eq!(OLD_STACK.field::<usize>(16).load(), ALT_STACK_SIZE);
}

/// `test_flag_ss_disable`: `SS_DISABLE` takes the alternate stack away, and the
/// handler sees `SS_DISABLE`.
fn test_flag_ss_disable(m: &mut User) {
    let alt_stack = m.room::<[usize; 3]>(1);
    alt_stack.store([0; 3]);
    assert_eq!(syscall(SIGALTSTACK, &[0, alt_stack.0]), 0);

    alt_stack.field::<i32>(8).store(SS_DISABLE);
    assert_eq!(syscall(SIGALTSTACK, &[alt_stack.0, 0]), 0);
    STACK_FLAGS.store(SS_DISABLE);

    assert_eq!(raise(SIGUSR1), 0);
    assert_eq!(OLD_STACK.field::<i32>(8).load(), SS_DISABLE);

    alt_stack.store([0; 3]);
    assert_eq!(syscall(SIGALTSTACK, &[0, alt_stack.0]), 0);
    // The C condition is an assignment (`=`), so it checks the size and the
    // bottom; the flags are not compared.
    assert_eq!(alt_stack.field::<usize>(16).load(), 0);
    assert_eq!(alt_stack.field::<usize>(0).load(), 0);
}

/// `test_flag_ss_autodisarm`: `SS_AUTODISARM` disarms the alternate stack when
/// the first handler runs; the nested ones see `SS_DISABLE`, and `sigaltstack`
/// still reports the bottom and the size of the stack that was set (its flags
/// are not checked).
fn test_flag_ss_autodisarm(m: &mut User) {
    let alt_stack = m.room::<[usize; 3]>(1);
    alt_stack.store([0; 3]);

    alt_stack.field::<usize>(0).store(G_ALT_STACK_BASE.load());
    alt_stack.field::<usize>(16).store(ALT_STACK_SIZE);
    alt_stack.field::<i32>(8).store(SS_AUTODISARM);

    assert_eq!(syscall(SIGALTSTACK, &[alt_stack.0, 0]), 0);
    STACK_FLAGS.store(SS_AUTODISARM);

    assert_eq!(raise(SIGUSR1), 0);
    assert_eq!(OLD_STACK.field::<i32>(8).load(), SS_DISABLE);
    alt_stack.store([0; 3]);
    assert_eq!(syscall(SIGALTSTACK, &[0, alt_stack.0]), 0);
    // The same: the C assigns to `ss_flags` and checks the size and the bottom.
    assert_eq!(alt_stack.field::<usize>(16).load(), ALT_STACK_SIZE);
    assert_eq!(alt_stack.field::<usize>(0).load(), G_ALT_STACK_BASE.load());
}

/// `test_stack_flags_in_uc_context`: the `uc_stack` that the kernel gives a
/// handler has the flags that `sigaltstack` set, in every combination.
fn test_stack_flags_in_uc_context(m: &mut User) {
    let sa = m.room::<[usize; 4]>(1);
    assert_eq!(
        sigaction(
            SIGUSR2,
            sa,
            handler(signal_handler2),
            SA_SIGINFO | SA_RESTART | SA_NODEFER,
            0,
            0
        ),
        0
    );

    let alt_stack = m.room::<[usize; 3]>(1);
    alt_stack.store([0; 3]);

    alt_stack.field::<i32>(8).store(SS_ONSTACK);
    assert_eq!(syscall(SIGALTSTACK, &[alt_stack.0, 0]), -ENOMEM);
    alt_stack.field::<usize>(0).store(G_ALT_STACK_BASE.load());
    alt_stack.field::<usize>(16).store(ALT_STACK_SIZE);
    assert_eq!(syscall(SIGALTSTACK, &[alt_stack.0, 0]), 0);
    assert_eq!(raise(SIGUSR2), 0);
    assert_eq!(CURRENT_STACK.field::<i32>(8).load(), SS_ONSTACK);

    alt_stack.field::<i32>(8).store(SS_AUTODISARM);
    assert_eq!(syscall(SIGALTSTACK, &[alt_stack.0, 0]), 0);
    assert_eq!(raise(SIGUSR2), 0);
    assert_eq!(CURRENT_STACK.field::<i32>(8).load(), SS_AUTODISARM);

    alt_stack.field::<i32>(8).store(SS_DISABLE);
    assert_eq!(syscall(SIGALTSTACK, &[alt_stack.0, 0]), 0);
    assert_eq!(raise(SIGUSR2), 0);
    assert_eq!(CURRENT_STACK.field::<i32>(8).load(), SS_DISABLE);

    alt_stack.field::<i32>(8).store(SS_ONSTACK | SS_AUTODISARM);
    assert_eq!(syscall(SIGALTSTACK, &[alt_stack.0, 0]), 0);
    assert_eq!(raise(SIGUSR2), 0);
    assert_eq!(
        CURRENT_STACK.field::<i32>(8).load(),
        SS_ONSTACK | SS_AUTODISARM
    );

    alt_stack.field::<i32>(8).store(SS_DISABLE | SS_AUTODISARM);
    assert_eq!(syscall(SIGALTSTACK, &[alt_stack.0, 0]), 0);
    assert_eq!(raise(SIGUSR2), 0);
    assert_eq!(
        CURRENT_STACK.field::<i32>(8).load(),
        SS_DISABLE | SS_AUTODISARM
    );

    alt_stack.field::<i32>(8).store(0);
    assert_eq!(syscall(SIGALTSTACK, &[alt_stack.0, 0]), 0);
    assert_eq!(raise(SIGUSR2), 0);
    assert_eq!(CURRENT_STACK.field::<i32>(8).load(), 0);
}

pub fn main() {
    User::fixed(GLOBALS, 0x1000);
    let mut m = User::new(0x10000);
    setup_malloc_stack(&mut m);
    test_default_stack(&mut m);
    setup_sig_action(&mut m);
    test_raise_with_sigstack_disabled(&mut m);
    test_alt_stack(&mut m);
    test_raise_with_sigstack_enabled(&mut m);
    test_flag_ss_disable(&mut m);
    test_flag_ss_autodisarm(&mut m);
    test_stack_flags_in_uc_context(&mut m);
    exit_group(0)
}
