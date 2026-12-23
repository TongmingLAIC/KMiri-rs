//! libtock-c's `examples/c_hello`: writes "Hello World!" to the console.
#![forbid(unsafe_code)]

use kmiri_user::tock::*;
use kmiri_user::UPtr;

const TEXT: &[u8] = b"Hello World!\r\n";

pub fn main(app: App) {
    // `char hello[]`, the first of the application's variables.
    let hello = UPtr::new(app.memory + 0x800);
    app.start(0xaf8);

    // `libtock_console_write`, whose callback does nothing.
    let written = upcall(app.flash + 0x22e, |[written, _, _, _]| {
        assert_eq!(written, TEXT.len())
    });
    assert_eq!(
        subscribe(1, 1, written, app.flash + 0x7c)[..3],
        [SUCCESS_FNPTR, 0, 0]
    );
    hello.put(TEXT);
    assert_eq!(
        allow_readonly(1, 1, hello.0, TEXT.len())[..3],
        [SUCCESS_PTR_LEN, 0, 0]
    );
    assert_eq!(command(1, 1, TEXT.len(), 0)[0], SUCCESS);
    yield_wait();
    exit(0)
}
