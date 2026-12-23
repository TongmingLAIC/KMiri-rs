//! libtock-c's `examples/tests/exit`: `tock_exit` ends the application.
#![forbid(unsafe_code)]

use kmiri_user::tock::*;

pub fn main(mut app: App) {
    app.start(0xb00);
    app.print("Testing exit.\n");
    app.delay_ms(1000, 0x1498);
    app.print("Exiting.\n");
    exit(0)
}
