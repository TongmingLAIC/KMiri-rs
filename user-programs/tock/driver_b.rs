//! Tock's KMiri kernel-test board: calls `DriverB` of its `capsules/`, which
//! allocates its grant, and then waits for upcalls that never come.
#![forbid(unsafe_code)]

use kmiri_user::tock::*;

pub fn main(_: App) {
    command(0xa0002, 1, 0, 0);
    yield_wait();
}
