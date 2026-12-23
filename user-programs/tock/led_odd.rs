//! libtock-c's `examples/tests/led/led-odd`: turns the odd LEDs on and the even
//! ones off.
#![forbid(unsafe_code)]

use kmiri_user::tock::*;

pub fn main(app: App) {
    app.start(0xae8);
    let leds = match led_count() {
        Ok(leds) => leds,
        // `return err`: an `int`.
        Err(code) => exit((code as u32).wrapping_neg() as usize),
    };
    for led in 0..leds {
        led_set(led, led % 2 != 0);
    }
    exit(0)
}
