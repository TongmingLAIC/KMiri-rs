//! Protocol-only test server, recording and response playback.
use super::*;
use ::syscall::schemev2::{Cqe, CqeOpcode, NewFdFlags};
use core::mem::size_of;

// Preserve the 64-byte packet and five bytes of input, never an address
// from the server's temporary mapping. Read buffers have no input.
fn record(op: Opcode, args: [u64; 6]) {
    let mut packet = UPtr::<[u8; 64]>::new(BUF).load();
    let mut input = [0; 5];
    let length = match op {
        Opcode::OpenAt => 4,
        Opcode::Write => 5,
        Opcode::Read | Opcode::CloseMsg => 0,
        _ => unreachable!(),
    };
    if length > 0 {
        assert_eq!(args[2], length as u64);
        let src = UPtr::<u8>::new(args[1] as usize);
        for (i, byte) in input[..length].iter_mut().enumerate() {
            *byte = src.at(i).load();
        }
    }
    let ptr = offset_of!(Sqe, args) + 8;
    packet[ptr..ptr + 8].fill(0);
    let hex = b"0123456789abcdef";
    let mut line = [0; 143];
    line[..4].copy_from_slice(b"SQE ");
    for (i, byte) in packet.into_iter().chain(input).enumerate() {
        line[4 + 2 * i] = hex[(byte >> 4) as usize];
        line[5 + 2 * i] = hex[(byte & 15) as usize];
    }
    line[142] = b'\n';
    UPtr::<[u8; 143]>::new(0x1700).store(line);
    assert_eq!(
        syscall(SYS_WRITE, &[4, 0x1700, line.len()]),
        line.len() as isize
    );
}

fn receive_any(op: Opcode) -> (u32, [u64; 6]) {
    let len = size_of::<Sqe>();
    assert_eq!(syscall(SYS_READ, &[SOCKET, BUF, len]), len as isize);
    let packet = UPtr::<u8>::new(BUF);
    assert_eq!(packet.field::<u8>(offset_of!(Sqe, opcode)).load(), op as u8);
    let args = packet.field::<[u64; 6]>(offset_of!(Sqe, args)).load();

    if recording() {
        record(op, args);
    }
    (packet.field::<u32>(offset_of!(Sqe, tag)).load(), args)
}

fn receive(op: Opcode, number: usize) -> (u32, [u64; 6]) {
    let request = receive_any(op);
    assert_eq!(request.1[0], number as u64);
    request
}

fn respond(tag: u32, result: u64, flags: u8) {
    let packet = UPtr::<u8>::new(BUF);
    UPtr::<[u8; size_of::<Cqe>()]>::new(BUF).store([0; size_of::<Cqe>()]);
    packet
        .field::<u8>(offset_of!(Cqe, flags))
        .store(CqeOpcode::RespondRegular as u8);
    packet.field::<u8>(offset_of!(Cqe, extra_raw)).store(flags);
    packet.field::<u32>(offset_of!(Cqe, tag)).store(tag);
    packet.field::<u64>(offset_of!(Cqe, result)).store(result);
    let len = size_of::<Cqe>();
    assert_eq!(syscall(SYS_WRITE, &[SOCKET, BUF, len]), len as isize);
}

pub fn serve() {
    if recording() {
        assert_eq!(
            syscall(
                SYS_OPENAT_INTO2,
                &[
                    crate::capability(::syscall::GlobalSchemes::Debug),
                    0x1000,
                    0,
                    O_RDWR,
                    4
                ]
            ),
            4
        );
    }
    assert_eq!(syscall(SYS_FCNTL, &[SOCKET, F_SETFL, 0]), 0);
    // The fixture transfers the root descriptor to the client after ENOSYS.
    assert_eq!(syscall(0xfffe, &[]), -(::syscall::ENOSYS as isize));
    if replaying() {
        return serve_replies(option_env!("REDOXFS_CQES").expect("missing RedoxFS completions"));
    }
    if crate::client_count() == 2 {
        return serve_offsets();
    }
    if disconnect() {
        let (_, args) = receive(Opcode::OpenAt, 37);
        assert_eq!(args[2], 4);
        assert_eq!(UPtr::<[u8; 4]>::new(args[1] as usize).load(), *b"note");
        assert_eq!(syscall(SYS_CLOSE, &[SOCKET]), 0);
        return;
    }
    let mut data = [0; 5];
    for (handle, op) in [(41, Opcode::Write), (42, Opcode::Read)] {
        let (tag, args) = receive(Opcode::OpenAt, 37);
        assert_eq!(args[2], 4);
        assert_eq!(UPtr::<[u8; 4]>::new(args[1] as usize).load(), *b"note");
        respond(tag, handle as u64, NewFdFlags::POSITIONED.bits());
        let (tag, args) = receive(op, handle);
        assert_eq!((args[2], args[3]), (5, 0));
        let bytes = UPtr::<[u8; 5]>::new(args[1] as usize);
        match op {
            Opcode::Write => {
                data = bytes.load();
                assert_eq!(data, *b"redox");
            }
            Opcode::Read => bytes.store(data),
            _ => unreachable!(),
        }
        respond(tag, 5, 0);
        receive(Opcode::CloseMsg, handle);
    }
    receive(Opcode::CloseMsg, 37);
    if recording() {
        assert_eq!(syscall(SYS_CLOSE, &[4]), 0);
    }
    assert_eq!(syscall(SYS_CLOSE, &[SOCKET]), 0);
}

// Hold both requests until both clients are blocked, then reply in reverse order.
fn serve_offsets() {
    for path in [*b"deny", *b"note"] {
        let mut tags = [0; 2];
        for tag in &mut tags {
            let (id, args) = receive(Opcode::OpenAt, 37);
            assert_eq!(args[2], 4);
            assert_eq!(UPtr::<[u8; 4]>::new(args[1] as usize).load(), path);
            *tag = id;
        }
        assert_ne!(tags[0], tags[1]);
        for (index, tag) in tags.into_iter().enumerate().rev() {
            if path == *b"deny" {
                respond(tag, -(::syscall::EACCES as i64) as u64, 0);
            } else {
                respond(tag, 41 + index as u64, NewFdFlags::POSITIONED.bits());
            }
        }
    }
    for (offset, bytes) in [(0, *b"re"), (2, *b"do")] {
        let requests = [receive_any(Opcode::Read), receive_any(Opcode::Read)];
        assert_ne!(requests[0].0, requests[1].0);
        assert_ne!(requests[0].1[0], requests[1].1[0]);
        for (tag, args) in requests.into_iter().rev() {
            assert!(matches!(args[0], 41 | 42));
            assert_eq!((args[2], args[3]), (2, offset));
            UPtr::<[u8; 2]>::new(args[1] as usize).store(bytes);
            respond(tag, 2, 0);
        }
    }
    let a = receive_any(Opcode::CloseMsg).1[0];
    let b = receive_any(Opcode::CloseMsg).1[0];
    assert!(matches!((a, b), (41, 42) | (42, 41)));
    receive(Opcode::CloseMsg, 37);
    assert_eq!(syscall(SYS_CLOSE, &[SOCKET]), 0);
}

// Replay completions from RedoxFS, not the original test server's handles.
// No file data is kept locally between Write and Read.
fn serve_replies(trace: &str) {
    assert_eq!(trace.len(), 168);
    let mut frames = trace.as_bytes().chunks_exact(42);
    for op in [Opcode::Write, Opcode::Read] {
        let (tag, args) = receive(Opcode::OpenAt, 37);
        assert_eq!(args[2], 4);
        assert_eq!(UPtr::<[u8; 4]>::new(args[1] as usize).load(), *b"note");
        let create = O_RDWR | ::syscall::O_CREAT | ::syscall::O_EXCL | 0o600;
        let flags = if matches!(op, Opcode::Write) {
            create
        } else {
            O_RDWR
        };
        assert_eq!(args[3] as usize, flags);
        let handle = reply(frames.next().unwrap(), tag, Opcode::OpenAt, 0);
        let (tag, args) = receive(op, handle);
        assert_eq!((args[2], args[3]), (5, 0));
        assert_eq!(reply(frames.next().unwrap(), tag, op, args[1] as usize), 5);
        receive(Opcode::CloseMsg, handle);
    }
    receive(Opcode::CloseMsg, 37);
    assert_eq!(syscall(SYS_CLOSE, &[SOCKET]), 0);
}

fn reply(frame: &[u8], tag: u32, op: Opcode, addr: usize) -> usize {
    let mut bytes = [0; 21];
    for (byte, pair) in bytes.iter_mut().zip(frame.chunks_exact(2)) {
        *byte = u8::from_str_radix(core::str::from_utf8(pair).unwrap(), 16).unwrap();
    }
    let mut cqe = Cqe::default();
    cqe.copy_from_slice(&bytes[..16]);
    assert_eq!(cqe.flags, CqeOpcode::RespondRegular as u8);
    assert_eq!(cqe.tag, tag);
    assert_eq!(
        cqe.extra_raw[0],
        if matches!(op, Opcode::OpenAt) {
            NewFdFlags::POSITIONED.bits()
        } else {
            0
        }
    );
    match op {
        Opcode::Read => UPtr::<[u8; 5]>::new(addr).store(bytes[16..].try_into().unwrap()),
        Opcode::Write => assert_eq!(UPtr::<[u8; 5]>::new(addr).load(), *b"redox"),
        Opcode::OpenAt => (),
        _ => unreachable!(),
    }
    UPtr::<[u8; 16]>::new(BUF).store(bytes[..16].try_into().unwrap());
    assert_eq!(syscall(SYS_WRITE, &[SOCKET, BUF, 16]), 16);
    cqe.result as usize
}
