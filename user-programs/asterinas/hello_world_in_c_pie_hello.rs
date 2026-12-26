//! Asterinas, `hello_world/in_c_pie/hello.c`: the program, built as a
//! position-independent executable, writes its greeting to standard output and
//! exits with 0.
//! From `hello_world/in_c_pie/hello.c`.
#![forbid(unsafe_code)]

use kmiri_user::*;

/// What `printf` writes: the greeting and its newline.
const GREETING: &str = "hello world from hello_pie!\n";

pub fn main() {
    let mut m = User::new(0x8000);
    let buffer = m.room::<u8>(GREETING.len());
    print(buffer, GREETING);
    exit_group(0)
}
