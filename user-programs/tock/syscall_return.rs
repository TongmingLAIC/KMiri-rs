//! libtock-c's `examples/tests/syscall-return`: every variant of what a system
//! call returns, from the kernel's test driver, and what the kernel refuses.
#![forbid(unsafe_code)]

use kmiri_user::tock::*;
use kmiri_user::UPtr;

const DRIVER: usize = 0xb0000;
const NON_EXISTENT: usize = 0xf987_6101;
/// `(void*)(UINTPTR_MAX - 1)`
const MAX_MINUS_ONE: usize = usize::MAX - 1;

struct Test {
    app: App,
    run: usize,
    passed: usize,
}

impl Test {
    /// `CHECK`: whether the kernel returned `want`, of which a variant uses the
    /// first words.
    #[track_caller]
    fn returned<const N: usize>(&mut self, ret: Ret, want: [usize; N]) {
        self.check(ret[..N] == want, format_args!("{ret:#x?}"));
    }

    #[track_caller]
    fn check(&mut self, test: bool, what: core::fmt::Arguments) {
        assert!(test, "{what}");
        self.run += 1;
        self.passed += 1;
        self.app.print("  SUCCESS\n");
    }

    /// Three calls of an `allow`, whose buffer is `buffer`.
    #[track_caller]
    fn allow(
        &mut self,
        name: &str,
        buffer: usize,
        invalid: usize,
        allow: fn(usize, usize, usize, usize) -> Ret,
    ) {
        self.app.print(format_args!(
            "allow_{name} success (first call, expect prev ptr=0 len=0)\n"
        ));
        self.returned(allow(DRIVER, 0, buffer, 16), [SUCCESS_PTR_LEN, 0, 0]);
        self.app.print(format_args!(
            "allow_{name} success (second call, expect prev ptr={name}_buf len=16)\n"
        ));
        self.returned(allow(DRIVER, 0, buffer, 16), [SUCCESS_PTR_LEN, buffer, 16]);
        for at in [0x90, invalid] {
            self.app.print(format_args!(
                "allow_{name} failure (invalid ptr {at:#x}, expect INVAL ptr={at:#x} size=4)\n"
            ));
            self.returned(allow(DRIVER, 0, at, 4), [FAILURE_PTR_LEN, INVAL, at, 4]);
        }
    }
}

pub fn main(app: App) {
    app.start(0xb20);
    let (flash, memory) = (app.flash, app.memory);
    // `static uint8_t ur_buf[16]`, `rw_buf` and `ro_buf`.
    let [ur_buf, rw_buf, ro_buf] = [0x8b0, 0x8c0, 0x8d0].map(|at| memory + at);
    let mut t = Test {
        app,
        run: 0,
        passed: 0,
    };
    t.app.print("syscall-return test\n");

    // Each command of the driver returns another variant.
    t.app.print("cmd 0: success()\n");
    t.returned(command(DRIVER, 0, 0, 0), [SUCCESS]);
    t.app.print("cmd 1: failure(FAIL)\n");
    t.returned(command(DRIVER, 1, 0, 0), [FAILURE, FAIL]);
    t.app.print("cmd 2: failure_u32(BUSY, 0x20000001)\n");
    t.returned(command(DRIVER, 2, 0, 0), [FAILURE_U32, BUSY, 0x2000_0001]);
    t.app
        .print("cmd 3: failure_u32_u32(NOMEM, 0x30000001, 0x30000002)\n");
    t.returned(
        command(DRIVER, 3, 0, 0),
        [FAILURE_2_U32, NOMEM, 0x3000_0001, 0x3000_0002],
    );
    t.app
        .print("cmd 4: failure_u64(INVAL, 0x4000000000000001)\n");
    t.returned(
        command(DRIVER, 4, 0, 0),
        [FAILURE_U64, INVAL, 0x4000_0000_0000_0001],
    );
    t.app.print("cmd 5: success()\n");
    t.returned(command(DRIVER, 5, 0, 0), [SUCCESS]);
    t.app.print("cmd 6: success_u32(0x60000001)\n");
    t.returned(command(DRIVER, 6, 0, 0), [SUCCESS_U32, 0x6000_0001]);
    t.app
        .print("cmd 7: success_u32_u32(0x70000001, 0x70000002)\n");
    t.returned(
        command(DRIVER, 7, 0, 0),
        [SUCCESS_2_U32, 0x7000_0001, 0x7000_0002],
    );
    t.app.print("cmd 8: success_u64(0x8000000000000001)\n");
    t.returned(
        command(DRIVER, 8, 0, 0),
        [SUCCESS_U64, 0x8000_0000_0000_0001],
    );
    t.app
        .print("cmd 9: success_u32_u32_u32(0x90000001, 0x90000002, 0x90000003)\n");
    t.returned(
        command(DRIVER, 9, 0, 0),
        [SUCCESS_3_U32, 0x9000_0001, 0x9000_0002, 0x9000_0003],
    );
    t.app
        .print("cmd 10: success_u32_u64(0xA0000001, 0xA000000000000002)\n");
    t.returned(
        command(DRIVER, 10, 0, 0),
        [SUCCESS_U32_U64, 0xa000_0001, 0xa000_0000_0000_0002],
    );

    t.allow("ro", ro_buf, 0x9000_0000_0000_0000, allow_readonly);
    t.allow("rw", rw_buf, 0xa000_0000_0000_0000, allow_readwrite);
    t.allow("ur", ur_buf, 0xb000_0000_0000_0000, allow_userspace_read);

    let dummy_upcall = upcall(flash + 0x7c, |_| {});
    t.app
        .print("subscribe success (first call, expect prev cb=NULL data=NULL)\n");
    t.returned(subscribe(DRIVER, 0, dummy_upcall, 0), [SUCCESS_FNPTR, 0, 0]);
    t.app
        .print("subscribe success (second call, expect prev cb=dummy_upcall data=NULL)\n");
    t.returned(
        subscribe(DRIVER, 0, dummy_upcall, 0),
        [SUCCESS_FNPTR, dummy_upcall, 0],
    );
    for at in [0x90, 0xc000_0000_0000_0000] {
        t.app.print(format_args!("subscribe failure (invalid fn ptr {at:#x}, expect INVAL cb={at:#x} data={MAX_MINUS_ONE:#x})\n"));
        t.returned(
            subscribe(DRIVER, 0, at, MAX_MINUS_ONE),
            [FAILURE_FNPTR, INVAL, at, MAX_MINUS_ONE],
        );
    }

    t.app.print("command: non-existent driver\n");
    t.returned(command(NON_EXISTENT, 0, 0, 0), [FAILURE, NODEVICE]);
    t.app.print("allow_ro: non-existent driver\n");
    t.returned(
        allow_readonly(NON_EXISTENT, 0, 0, 0),
        [FAILURE_PTR_LEN, NODEVICE, 0, 0],
    );
    t.app.print("allow_rw: non-existent driver\n");
    t.returned(
        allow_readwrite(NON_EXISTENT, 0, 0, 0),
        [FAILURE_PTR_LEN, NODEVICE, 0, 0],
    );
    t.app.print("allow_ur: non-existent driver\n");
    t.returned(
        allow_userspace_read(NON_EXISTENT, 0, 0, 0),
        [FAILURE_PTR_LEN, NODEVICE, 0, 0],
    );
    t.app.print("subscribe: non-existent driver\n");
    t.returned(
        subscribe(NON_EXISTENT, 0, 0, 0),
        [FAILURE_FNPTR, NODEVICE, 0, 0],
    );

    t.app
        .print("command: unknown command number 99 (expect NOSUPPORT)\n");
    t.returned(command(DRIVER, 99, 0, 0), [FAILURE, NOSUPPORT]);
    t.app.print(
        "subscribe: unknown subscribe number 9 (expect NOSUPPORT cb=dummy_upcall data=0x1234)\n",
    );
    t.returned(
        subscribe(DRIVER, 9, dummy_upcall, 0x1234),
        [FAILURE_FNPTR, NOSUPPORT, dummy_upcall, 0x1234],
    );
    t.app
        .print("allow_ro: unknown allow number 9 (expect NOSUPPORT ptr=ro_buf size=16)\n");
    t.returned(
        allow_readonly(DRIVER, 9, ro_buf, 16),
        [FAILURE_PTR_LEN, NOSUPPORT, ro_buf, 16],
    );
    t.app
        .print("allow_rw: unknown allow number 9 (expect NOSUPPORT ptr=rw_buf size=16)\n");
    t.returned(
        allow_readwrite(DRIVER, 9, rw_buf, 16),
        [FAILURE_PTR_LEN, NOSUPPORT, rw_buf, 16],
    );
    t.app
        .print("allow_ur: unsupported which 9 (expect NOSUPPORT ptr=ur_buf size=16)\n");
    t.returned(
        allow_userspace_read(DRIVER, 9, ur_buf, 16),
        [FAILURE_PTR_LEN, NOSUPPORT, ur_buf, 16],
    );

    t.app
        .print("memop 2: app RAM start (expect success, nonzero)\n");
    let ret @ [variant, ram_start, ..] = memop(2, 0);
    t.check(
        variant == SUCCESS_PTR && ram_start == memory,
        format_args!("{ret:#x?}"),
    );
    t.app
        .print("memop 3: app RAM end (expect success, > RAM start)\n");
    let ret @ [variant, ram_end, ..] = memop(3, 0);
    t.check(
        variant == SUCCESS_PTR && ram_end > ram_start,
        format_args!("{ret:#x?}"),
    );
    t.app
        .print("memop 1: sbrk(0) current break (expect success, RAM start <= brk <= RAM end)\n");
    let ret @ [variant, cur_brk, ..] = memop(1, 0);
    t.check(
        variant == SUCCESS_PTR && cur_brk >= ram_start && cur_brk <= ram_end,
        format_args!("{ret:#x?}"),
    );
    t.app
        .print("memop 0: brk(current break) no-op (expect success, no value)\n");
    t.returned(memop(0, cur_brk), [SUCCESS]);
    t.app
        .print("memop 6: grant region start (expect success, brk <= grant start <= RAM end)\n");
    let ret @ [variant, grant_start, ..] = memop(6, 0);
    t.check(
        variant < 256 && variant >= SUCCESS && grant_start >= cur_brk && grant_start <= ram_end,
        format_args!("{ret:#x?}"),
    );
    t.app
        .print("memop 4: app flash start (expect success, nonzero)\n");
    let ret @ [variant, flash_start, ..] = memop(4, 0);
    t.check(
        variant == SUCCESS_PTR && flash_start != 0,
        format_args!("{ret:#x?}"),
    );
    t.app
        .print("memop 5: app flash end (expect success, > flash start)\n");
    let ret @ [variant, flash_end, ..] = memop(5, 0);
    t.check(
        variant == SUCCESS_PTR && flash_end > flash_start,
        format_args!("{ret:#x?}"),
    );
    t.app
        .print("memop 7: number of writeable flash regions (expect success)\n");
    let ret @ [variant, regions, ..] = memop(7, 0);
    t.check(variant == SUCCESS_U32, format_args!("{ret:#x?}"));
    t.app.print(format_args!(
        "memop 8: writeable flash region start, bad index {regions} (expect FAIL)\n"
    ));
    t.returned(memop(8, regions), [FAILURE, FAIL]);
    t.app.print(format_args!(
        "memop 9: writeable flash region end, bad index {regions} (expect FAIL)\n"
    ));
    t.returned(memop(9, regions), [FAILURE, FAIL]);
    t.app
        .print("memop 0: brk(0) below app RAM (expect NOMEM)\n");
    t.returned(memop(0, 0), [FAILURE, NOMEM]);
    t.app
        .print("memop 1: sbrk(0x70000000) past end of app RAM (expect NOMEM)\n");
    t.returned(memop(1, 0x7000_0000), [FAILURE, NOMEM]);
    t.app
        .print("memop 99: unknown operation (expect NOSUPPORT)\n");
    t.returned(memop(99, 0), [FAILURE, NOSUPPORT]);

    t.app
        .print("yield-no-wait: no upcall pending (expect return 0)\n");
    // The flag is a local of the C function, on the stack.
    let ran = yield_no_wait(UPtr::new(memory + 0x7f0));
    t.check(ran == 0, format_args!("{ran}"));

    t.app.print("done\n");
    let (passed, run) = (t.passed, t.run);
    t.app.print(format_args!("{passed}/{run} tests passed\n"));
    t.app.print("All tests succeeded\n");
    exit(0)
}
