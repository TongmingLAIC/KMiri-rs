#![feature(thread_local)]
#[path = "../../kmiri/dev/test_utils/user_step.rs"]
mod user_step;
#[path = "../../kmiri/dev/test_utils/user_flow.rs"]
mod user_flow;
use user_flow::*;
use user_step::{next_syscall, start};
use std::cell::Cell;

unsafe extern "Rust" {
    fn kern_miri_user_fork(parent: usize, child: usize);
    fn kern_miri_u_alloc(size: usize, align: usize) -> *mut u8;
    fn kern_miri_u_dealloc(ptr: *mut u8, size: usize, align: usize);
}

#[thread_local]
static SLOT: Cell<*mut u8> = Cell::new(std::ptr::null_mut());

#[inline(never)]
fn nested(local: &mut u8, buffer: *mut u8, _alias: *mut u8) -> isize {
    let before = (local as *mut u8).addr();
    // The scalar has no address until after fork. Its previous write belongs
    // to the parent even when the child materializes it on its own stack.
    let mut delayed = 91u32;
    let pid = syscall(FORK, &[]);
    let delayed_ptr = &raw mut delayed;
    unsafe {
        assert_eq!(delayed_ptr.read(), 91);
        delayed_ptr.write(92);
    }
    assert_eq!(before, (local as *mut u8).addr());
    assert_eq!(SLOT.get(), buffer);
    assert_eq!(*local, 7);
    assert_eq!(unsafe { buffer.read() }, 11);
    if pid == 0 {
        #[cfg(check_protector)]
        unsafe {
            // This pointer predates the protected exclusive function argument.
            _alias.write(8);
        }
        #[cfg(check_uninit)]
        unsafe {
            // The copied allocation must still reject reads of its tail.
            std::hint::black_box(buffer.add(1).read());
        }
        *local += 1;
        unsafe { buffer.write(12) };
        SLOT.set(std::ptr::null_mut());
    }
    pid
}

fn program(_: *const u8) {
    let mut local = 7;
    let heap = unsafe { kern_miri_u_alloc(16, 8) };
    unsafe {
        heap.write(11);
        heap.add(8).cast::<*mut u8>().write(heap);
    }
    SLOT.set(heap);
    for _ in 0..5 {
        assert_eq!(syscall(123, &[]), 0);
    }
    let alias = &raw mut local;
    let pid = nested(&mut local, heap, alias);
    let value = unsafe { heap.read() };
    assert_eq!(unsafe { heap.add(8).cast::<*mut u8>().read() }, heap);
    assert_eq!(unsafe { heap.add(8).cast::<*mut u8>().read().read() }, value);
    if pid == 0 {
        assert_eq!((local, value), (8, 12));
        assert!(SLOT.get().is_null());
    } else {
        assert_eq!(pid, 2);
        assert_eq!((local, value), (7, 11));
        assert_eq!(SLOT.get(), heap);
    }
    unsafe { kern_miri_u_dealloc(heap, 16, 8) };
    exit(local as usize)
}

fn main() {
    let mut parent = start(address_of(program), 0);
    for _ in 0..5 {
        assert_eq!(next_syscall(1, &mut parent).0, 123);
    }
    assert_eq!(next_syscall(1, &mut parent).0, FORK);
    unsafe { kern_miri_user_fork(1, 2) };
    let mut child = parent;
    child.values = [0; 4];
    parent.values = [2, 0, 0, 0];
    #[cfg(first = "parent")]
    assert_eq!(next_syscall(1, &mut parent), (EXIT, [7, 0, 0, 0, 0, 0]));
    assert_eq!(next_syscall(2, &mut child), (EXIT, [8, 0, 0, 0, 0, 0]));
    #[cfg(not(first = "parent"))]
    assert_eq!(next_syscall(1, &mut parent), (EXIT, [7, 0, 0, 0, 0, 0]));
}
