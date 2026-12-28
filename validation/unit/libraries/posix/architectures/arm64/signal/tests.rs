// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::architecture::signal` (ARM64).

use super::*;

/// Registers that say where a thread is.
pub fn registers() -> ThreadState {
    ThreadState { pc: 0x5000, sp: 0x7000, ..ThreadState::default() }
}

#[test]
fn contexts_go_to_and_from_musls_mcontext() {
    let mut s = ThreadState { sp: 8, pc: 17, pstate: 18, tpidr: 19, ..ThreadState::default() };
    s.x[0] = 1;
    s.x[30] = 31;
    let mut m = [0u64; 35];
    // SAFETY: 280 bytes, read back as written.
    unsafe { store_mcontext(&s, m.as_mut_ptr().cast()) };
    // `fault_address`, then `regs`, then `sp`, `pc` and `pstate`.
    assert_eq!((m[0], m[1], m[31], m[32], m[33], m[34]), (0, 1, 31, 8, 17, 18));
    let mut back = ThreadState { tpidr: 19, ..ThreadState::default() };
    // SAFETY: as above.
    unsafe { load_mcontext(m.as_ptr().cast(), &mut back) };
    assert_eq!(back, s);
}

#[test]
fn a_caller_resumes_as_its_handlers_leave_it() {
    let mut saved = [0; 10];
    saved[0] = 1;
    let c = Caller { saved, fp: 2, pc: 0x5000, sp: 0x7000_0010, x0: 7 };
    let mut s = c.state();
    assert_eq!((s.sp, s.pc, s.x[0], s.x[19], s.x[1]), (0x7000_0010, 0x5000, 7, 1, 0));
    s.pc = 0x6000;
    s.x[20] = 9;
    let mut back = c;
    back.resume(&s);
    assert_eq!((back.pc, back.saved[1], back.sp), (0x6000, 9, 0x7000_0010));
}
