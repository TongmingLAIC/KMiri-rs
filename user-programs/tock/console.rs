//! libtock-c's `examples/tests/console/console`: reads characters from the
//! console and prints them. The test types two; the application waits for the
//! third.
#![forbid(unsafe_code)]

use kmiri_user::tock::*;
use kmiri_user::UPtr;

/// `getch`, whose buffer is on the stack.
fn getch(app: &App) -> u8 {
    let buffer = UPtr::<u8>::new(app.memory + 0x7c8);
    assert_eq!(
        allow_readwrite(1, 1, buffer.0, 1)[..3],
        [SUCCESS_PTR_LEN, 0, 0]
    );
    assert_eq!(command(1, 2, 1, 0)[0], SUCCESS);
    // The status, and how many bytes came.
    assert_eq!(yield_wait_for(1, 2)[..2], [0, 1]);
    assert_eq!(
        allow_readwrite(1, 1, 0, 0)[..3],
        [SUCCESS_PTR_LEN, buffer.0, 1]
    );
    buffer.load()
}

pub fn main(mut app: App) {
    app.start(0xae8);
    loop {
        let c = getch(&app);
        app.print(format_args!("Got character: '{}'\n", c as char));
    }
}
