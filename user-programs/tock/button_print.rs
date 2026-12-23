//! libtock-c's `examples/tests/button_print`: prints when a button is pressed.
#![forbid(unsafe_code)]

use kmiri_user::tock::*;

const BUTTON: usize = 3;

pub fn main(mut app: App) {
    app.start(0xae8);
    app.print("[TEST] Button Press\n");
    assert_eq!(command(BUTTON, 0, 0, 0)[..2], [SUCCESS_U32, 4]);
    // `libtock_button_notify_on_press`: the callback is the data of the upcall.
    let data = app.flash + 0x7c;
    let pressed = upcall(app.flash + 0x314, |[button, pressed, _, data]| {
        let mut app = App::started(data - 0x7c, 0x8030_0000, 0xaf0);
        if pressed == 1 {
            app.print(format_args!("Button Press! Button: {button} Status: 0\n"));
            let [variant, flash, ..] = memop(4, 0);
            assert_eq!(variant, SUCCESS_PTR);
            app.print(format_args!("App address: {flash:#x}\n"));
        }
    });
    assert_eq!(
        subscribe(BUTTON, 0, pressed, data)[..3],
        [SUCCESS_FNPTR, 0, 0]
    );
    assert_eq!(command(BUTTON, 1, 0, 0)[0], SUCCESS);
    loop {
        yield_wait();
    }
}
