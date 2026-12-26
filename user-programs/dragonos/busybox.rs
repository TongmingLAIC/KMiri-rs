//! `/bin/busybox`, for the tests that exec it: like the applets that they run,
//! `ls -a` and `uname -a`, it exits with 0, but it prints nothing.
#![forbid(unsafe_code)]

use kmiri_user::*;

pub fn main() {
    exit_group(0)
}
