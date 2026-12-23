//! Tock's KMiri kernel-test board: calls `DriverA` of its `capsules/`, which
//! allocates its grant, and then waits for upcalls that never come.
#![forbid(unsafe_code)]

use kmiri_user::tock::*;

pub fn main(_: App) {
    command(0xa0001, 1, 0, 0);
    yield_wait();
}
