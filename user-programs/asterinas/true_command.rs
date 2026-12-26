//! `/bin/true`, for the tests that exec it: it exits with 0.
#![forbid(unsafe_code)]

use kmiri_user::*;

pub fn main() {
    exit_group(0)
}
