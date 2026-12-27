// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `linux_compatibility::architecture::frame` (ARM64).

use super::*;

/// Registers and vector registers that are each other's, and a fault.
fn interrupted() -> (ThreadState, Fpsimd, [u8; 128]) {
    let mut r = ThreadState { sp: 0x7fff_0000, pc: 0x40_1000, pstate: 0x6000_0000, tpidr: 0x5555, x: [0; 31] };
    for (n, x) in r.x.iter_mut().enumerate() {
        *x = 0x100 + n as u64;
    }
    let mut v = Fpsimd { fpsr: 0x0800_0010, fpcr: 0x0300_0000, ..Fpsimd::default() };
    for (n, reg) in v.v.iter_mut().enumerate() {
        *reg = (n as u128) << 64 | (0xa000 + n as u128);
    }
    let mut info = [0u8; 128];
    info[0] = 11;
    (r, v, info)
}

fn frame(fault: Option<(u64, u64)>) -> [u8; SIZE + RECORD] {
    let (r, v, info) = interrupted();
    let i =
        Interrupted { registers: &r, vector: &v, mask: 0x8000_0001, stack: (0x9000, 4, 0x2000), info: &info, fault };
    lay_out(&i)
}

fn frame_only(b: &[u8; SIZE + RECORD]) -> [u8; SIZE] {
    b[..SIZE].try_into().unwrap()
}

#[test]
fn the_frame_is_linux_s() {
    let b = frame(Some((0x9200_0046, 0x7000)));
    assert_eq!(b[0], 11);
    // `ucontext`: no flags or link, the signal stack, the mask.
    assert_eq!((get(&b, 128), get(&b, 136)), (0, 0));
    assert_eq!((get(&b, 144), get32(&b, 152), get(&b, 160)), (0x9000, 4, 0x2000));
    assert_eq!(get(&b, 168), 0x8000_0001);
    // `sigcontext`: the fault's address, the registers, `sp`, `pc`,
    // `pstate`.
    assert_eq!(get(&b, 304), 0x7000);
    assert_eq!((get(&b, 312), get(&b, 312 + 8 * 30)), (0x100, 0x100 + 30));
    assert_eq!((get(&b, 560), get(&b, 568), get(&b, 576)), (0x7fff_0000, 0x40_1000, 0x6000_0000));
    // The records, from 592: the vector registers, the syndrome, the end.
    assert_eq!((get32(&b, 592), get32(&b, 596)), (0x4650_8001, 528));
    assert_eq!((get32(&b, 600), get32(&b, 604)), (0x0800_0010, 0x0300_0000));
    assert_eq!((get(&b, 608), get(&b, 616)), (0xa000, 0));
    assert_eq!((get(&b, 608 + 16 * 31), get(&b, 616 + 16 * 31)), (0xa000 + 31, 31));
    assert_eq!((get32(&b, 1120), get32(&b, 1124), get(&b, 1128)), (0x4553_5201, 16, 0x9200_0046));
    assert_eq!(get(&b, 1136), 0);
    // The frame record: the code's frame pointer and link register.
    assert_eq!((get(&b, 4688), get(&b, 4696)), (0x100 + 29, 0x100 + 30));
    // A signal no fault raised has no syndrome to report.
    let b = frame(None);
    assert_eq!((get(&b, 304), get(&b, 1120)), (0, 0));
}

#[test]
fn a_frame_gives_back_what_it_kept() {
    let (r, v, _) = interrupted();
    let back = take_back(&frame_only(&frame(Some((0x9200_0046, 0x7000))))).unwrap();
    assert_eq!(back.registers, ThreadState { tpidr: 0, ..r });
    assert_eq!(back.vector, v);
    assert_eq!((back.mask, back.stack), (0x8000_0001, (0x9000, 4, 0x2000)));
    // As a handler changed it.
    let mut b = frame_only(&frame(None));
    put(&mut b, PC, 0x40_1004);
    put(&mut b, REGS, 7);
    put32(&mut b, RESERVED + 12, 0x0040_0000);
    let back = take_back(&b).unwrap();
    assert_eq!((back.registers.pc, back.registers.x[0], back.vector.fpcr), (0x40_1004, 7, 0x0040_0000));
}

#[test]
fn a_frame_linux_refuses_is_refused() {
    let good = frame_only(&frame(Some((0x9200_0046, 0x7000))));
    let changed = |at: usize, v: u32| {
        let mut b = good;
        put32(&mut b, at, v);
        take_back(&b)
    };
    // Another exception level, AArch32, masked interrupts.
    for pstate in [0x4, 0x5, 0x10, 0x80, 0x3C0] {
        assert_eq!(changed(PSTATE, pstate), None, "{pstate:#x}");
    }
    // The flags user code changes are its own.
    assert!(changed(PSTATE, 0xF000_0000).is_some());
    // No vector registers, or theirs of another size.
    assert_eq!(changed(RESERVED, 0), None);
    assert_eq!(changed(RESERVED + 4, 512), None);
    // A record no one knows, one that runs past the frame, one that
    // leaves the next misaligned, and a terminator with a size.
    assert_eq!(changed(1120, 0x5356_4501), None);
    assert_eq!(changed(1124, 4096), None);
    assert_eq!(changed(1124, 20), None);
    assert_eq!(changed(1124, 4), None);
    assert_eq!(changed(1136 + 4, 16), None);
    // Two of the vector registers.
    let mut b = good;
    b.copy_within(RESERVED..RESERVED + FPSIMD_SIZE, 1120);
    put(&mut b, 1120 + FPSIMD_SIZE, 0);
    assert_eq!(take_back(&b), None);
    // Records that fill the space, with no end, are refused; ending
    // right at its end is no end either.
    let mut b = good;
    for at in (1120..SIZE).step_by(ESR_SIZE) {
        put32(&mut b, at, ESR_MAGIC);
        put32(&mut b, at + 4, ESR_SIZE as u32);
    }
    assert_eq!(take_back(&b), None);
}
