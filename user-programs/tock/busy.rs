//! `boards/kmiri/script/fixtures/busy.c` in Tock's tree: sets the alarm a second
//! ahead and computes, so that the alarm's interrupt comes while it runs, then
//! waits for the alarm's upcall. The C program computes for longer than a
//! second. Here the loop is short, and the machine's configuration names the
//! place in it where the interrupt comes (busy.toml).
#![forbid(unsafe_code)]

use kmiri_user::tock::*;
use kmiri_user::UPtr;

/// The body of `for (volatile uint32_t i = 0; i < 20000000; i++)`.
#[inline(never)]
fn compute(i: UPtr<u32>) {
    i.store(i.load() + 1);
}

pub fn main(mut app: App) {
    app.start(0xaf0);
    app.print("Busy.\n");
    let ask = |number| {
        let [variant, value, ..] = command(0, number, 0, 0);
        assert_eq!(variant, SUCCESS_U32);
        value
    };
    let (now, frequency) = (ask(2), ask(1));
    let fired = upcall(app.flash + 0x7c, |_| {});
    assert_eq!(subscribe(0, 0, fired, 0)[0], SUCCESS_FNPTR);
    assert_eq!(command(0, 6, now, frequency)[0], SUCCESS_U32);
    let i = UPtr::new(app.memory + 0x7e8);
    i.store(0);
    while i.load() < 20 {
        compute(i);
    }
    yield_wait();
    app.print("Done.\n");
    exit(0)
}
