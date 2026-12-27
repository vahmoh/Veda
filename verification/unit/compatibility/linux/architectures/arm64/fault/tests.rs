// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `linux_compatibility::architecture::fault` (ARM64).

use super::*;

/// A syndrome of class `class` and status code (or other syndrome bits)
/// `iss`, of a 32-bit instruction.
fn esr(class: u64, iss: u64) -> u64 {
    class << 26 | 1 << 25 | iss
}

const PC: u64 = 0x40_1000;
const SP: u64 = 0x7fff_f000;

fn raise(syndrome: u64, far: u64) -> Raised {
    raised(syndrome, far, PC, SP, |at| (0x10_0000..0x20_0000).contains(&at))
}

#[test]
fn bad_accesses_are_sigsegv_where_they_were() {
    // A write where nothing is (a translation fault of level 3), and
    // where the program's area does not allow it (a permission fault).
    let write = esr(class::DATA_ABORT, 1 << 6 | 0x07);
    assert_eq!(raise(write, 0x7000), Raised { signal: 11, code: 1, addr: 0x7000, syndrome: write, address: 0x7000 });
    let denied = esr(class::DATA_ABORT, 1 << 6 | 0x0F);
    assert_eq!(raise(denied, 0x10_0008).code, 2);
    // A translation fault in an area (one mapped with no access at
    // all) is one of access, as Linux finds the area.
    assert_eq!(raise(write, 0x10_0008).code, 2);
    // Code that is not there, or not executable.
    let fetch = raise(esr(class::INSTRUCTION_ABORT, 0x06), 0x9000);
    assert_eq!((fetch.signal, fetch.code, fetch.addr), (11, 1, 0x9000));
}

#[test]
fn the_kernel_s_addresses_say_nothing() {
    // Whatever is there, a translation fault of level 0, the access's
    // direction kept.
    let denied = esr(class::DATA_ABORT, 1 << 24 | 0x1F << 16 | 1 << 6 | 0x0D);
    let r = raise(denied, 0xffff_8000_0000_1000);
    assert_eq!((r.signal, r.code, r.addr), (11, 1, 0xffff_8000_0000_1000));
    assert_eq!(r.syndrome, esr(class::DATA_ABORT, 1 << 6 | 0x04));
    let fetch = esr(class::INSTRUCTION_ABORT, 0x0F);
    assert_eq!(raise(fetch, 0xffff_0000_0000_0000).syndrome, esr(class::INSTRUCTION_ABORT, 0x04));
}

#[test]
fn misalignment_is_sigbus() {
    // An exclusive access to a misaligned address.
    let r = raise(esr(class::DATA_ABORT, 0x21), 0x10_0003);
    assert_eq!((r.signal, r.code, r.addr, r.address), (7, 1, 0x10_0003, 0x10_0003));
    // The program counter and the stack pointer: where they are, and
    // no address in the context.
    let r = raise(esr(class::PC_ALIGNMENT, 0), 0x40_1002);
    assert_eq!((r.signal, r.code, r.addr, r.address), (7, 1, 0x40_1002, 0));
    let r = raise(esr(class::SP_ALIGNMENT, 0), 0);
    assert_eq!((r.signal, r.code, r.addr), (7, 1, SP));
    // A synchronous external abort.
    assert_eq!(raise(esr(class::DATA_ABORT, 0x10), 0x10_0000).code, 3);
}

#[test]
fn instructions_are_sigill_and_breakpoints_sigtrap() {
    // `UDF`, at the instruction, its syndrome reported.
    let udf = esr(0x00, 0);
    assert_eq!(raise(udf, 0), Raised { signal: 4, code: 1, addr: PC, syndrome: udf, address: 0 });
    // What user code may not do: `WFI` trapped, a system register.
    for class in [0x01, 0x0E, 0x18, 0x19] {
        let r = raise(esr(class, 0), 0);
        assert_eq!((r.signal, r.code), (4, 1), "{class:#x}");
    }
    assert_eq!(raise(esr(class::FPAC, 0), 0).code, 2);
    // `BRK`, whatever its number.
    let brk = esr(class::BRK, 0x3E8);
    assert_eq!(raise(brk, 0), Raised { signal: 5, code: 1, addr: PC, syndrome: brk, address: 0 });
    let watched = raise(esr(class::WATCHPOINT, 0), 0x5000);
    assert_eq!((watched.code, watched.addr), (4, 0x5000));
}

#[test]
fn floating_point_exceptions_say_which() {
    let fpe = |iss| raise(esr(class::FP_EXCEPTION, iss), 0);
    let by_zero = fpe(1 << 23 | 1 << 1);
    assert_eq!((by_zero.signal, by_zero.code, by_zero.addr), (8, 3, PC));
    assert_eq!(fpe(1 << 23 | 1).code, 7);
    assert_eq!(fpe(1 << 23 | 1 << 4).code, 6);
    assert_eq!(fpe(1 << 1).code, 14);
}

#[test]
fn what_cannot_be_recovered_from_ends_the_process() {
    for status in [0x00, 0x03, 0x13, 0x14, 0x17, 0x30, 0x31] {
        assert_eq!(raise(esr(class::DATA_ABORT, status), 0x10_0000).signal, 9, "{status:#x}");
    }
}
