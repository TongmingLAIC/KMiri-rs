#![feature(thread_local)]
#[path = "../../kmiri/dev/test_utils/user_step.rs"]
mod user_step;
#[path = "../../kmiri/dev/test_utils/user_flow.rs"]
mod user_flow;
use std::cell::Cell;
use user_flow::*;
use user_step::{next_syscall, start};

unsafe extern "Rust" {
    fn kern_miri_user_end(ctx: usize);
    fn kern_miri_user_thread(parent: usize, thread: usize);
    fn kern_miri_user_fork(parent: usize, child: usize);
    fn kern_miri_u_child(func: fn(*const u8), data: *const u8, size: usize);
    fn kern_miri_u_alloc(size: usize, align: usize) -> *mut u8;
    fn kern_miri_u_dealloc(ptr: *mut u8, size: usize, align: usize);
}

#[thread_local]
#[unsafe(link_section = ".kmiri_process")]
static PROCESS: Cell<*mut u8> = Cell::new(std::ptr::null_mut());
#[thread_local]
static PRIVATE: Cell<u8> = Cell::new(0);

const THREAD: usize = 56;

fn worker(data: *const u8) {
    let ptr = unsafe { data.cast::<*mut u8>().read() };
    assert_eq!(PROCESS.get(), ptr);
    assert_eq!(PRIVATE.get(), 0);
    PRIVATE.set(2);
    assert_eq!(unsafe { ptr.read() }, 11);
    unsafe { ptr.write(12) };
    let pid = syscall(FORK, &[]);
    assert_eq!(PRIVATE.get(), 2);
    assert_eq!(PROCESS.get(), ptr);
    assert_eq!(unsafe { PROCESS.get().read() }, 12);
    if pid == 0 {
        unsafe { ptr.write(13) };
        PROCESS.set(std::ptr::null_mut());
        PRIVATE.set(3);
        // _exit leaves the private allocation to process teardown.
        exit(3);
    }
    assert_eq!(pid, 3);
    exit(2)
}

fn program(_: *const u8) {
    PRIVATE.set(1);
    let ptr = unsafe { kern_miri_u_alloc(1, 1) };
    unsafe { ptr.write(11) };
    PROCESS.set(ptr);
    unsafe { kern_miri_u_child(worker, (&raw const ptr).cast(), size_of_val(&ptr)) };
    assert_eq!(syscall(THREAD, &[]), 2);
    assert_eq!(PRIVATE.get(), 1);
    assert_eq!(PROCESS.get(), ptr);
    assert_eq!(unsafe { ptr.read() }, 12);
    unsafe { kern_miri_u_dealloc(ptr, 1, 1) };
    exit(1)
}

fn main() {
    let mut leader = start(address_of(program), 0);
    assert_eq!(next_syscall(1, &mut leader).0, THREAD);
    unsafe { kern_miri_user_thread(1, 2) };
    let mut worker = leader;
    worker.values = [0; 4];
    leader.values[0] = 2;
    assert_eq!(next_syscall(2, &mut worker).0, FORK);
    unsafe { kern_miri_user_fork(2, 3) };
    let mut child = worker;
    child.values = [0; 4];
    worker.values[0] = 3;
    for (id, state) in [(3, &mut child), (2, &mut worker), (1, &mut leader)] {
        assert_eq!(next_syscall(id, state), (EXIT, [id, 0, 0, 0, 0, 0]));
        unsafe { kern_miri_user_end(id) };
    }
}
