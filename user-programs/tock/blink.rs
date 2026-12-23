//! libtock-c's `examples/blink`: counts on the LEDs in binary. The C application
//! goes on for ever; this one stops at the count of 4, a second on, and waits,
//! so that the kernel comes to rest.
#![forbid(unsafe_code)]

use kmiri_user::tock::*;

pub fn main(app: App) {
    app.start(0xb00);
    let leds = led_count().unwrap();
    for count in 0.. {
        for led in 0..leds {
            led_set(led, count & (1 << led) != 0);
        }
        if count == 4 {
            break;
        }
        app.delay_ms(250, 0x1496);
    }
    yield_wait();
    unreachable!("no alarm is set");
}
