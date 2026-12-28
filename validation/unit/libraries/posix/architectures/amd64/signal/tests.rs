// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::architecture::signal` (AMD64).

use super::*;

/// Registers that say where a thread is.
pub fn registers() -> ThreadState {
    ThreadState { rip: 0x5000, rsp: 0x7000, ..ThreadState::default() }
}

#[test]
fn contexts_go_to_and_from_musls_mcontext() {
    let s = ThreadState {
        rax: 1,
        rbx: 2,
        rcx: 3,
        rdx: 4,
        rsi: 5,
        rdi: 6,
        rbp: 7,
        rsp: 8,
        r8: 9,
        r9: 10,
        r10: 11,
        r11: 12,
        r12: 13,
        r13: 14,
        r14: 15,
        r15: 16,
        rip: 17,
        rflags: 18,
        fs_base: 19,
    };
    let mut m = [0u64; 32];
    // SAFETY: 256 bytes, read back as written.
    unsafe { store_mcontext(&s, m.as_mut_ptr().cast()) };
    // musl's REG_RIP is 16, REG_RSP 15, REG_RAX 13, REG_RDI 8.
    assert_eq!((m[16], m[15], m[13], m[8]), (17, 8, 1, 6));
    let mut back = ThreadState { fs_base: 19, ..ThreadState::default() };
    // SAFETY: as above.
    unsafe { load_mcontext(m.as_ptr().cast(), &mut back) };
    assert_eq!(back, s);
}

#[test]
fn a_caller_resumes_as_its_handlers_leave_it() {
    let c = Caller { rbx: 1, rbp: 2, r12: 3, r13: 4, r14: 5, r15: 6, rsp: 0x7000_0010, rip: 0x5000, rax: 7 };
    let mut s = c.state();
    assert_eq!((s.rsp, s.rip, s.rax, s.rdi), (0x7000_0010, 0x5000, 7, 0));
    s.rip = 0x6000;
    s.r12 = 9;
    let mut back = c;
    back.resume(&s);
    assert_eq!((back.rip, back.r12, back.rsp), (0x6000, 9, 0x7000_0010));
}

#[test]
fn a_thread_sent_elsewhere_resumes_as_at_a_functions_entry() {
    let before = ThreadState { rip: 0x5000, rsp: 0x7000_0010, ..ThreadState::default() };
    // Sent elsewhere from just after `__veda_syscall`'s call, with its
    // seventh argument still on the stack: that word is left behind.
    let mut after = ThreadState { rip: 0x6000, ..before };
    redirected(&before, &mut after);
    assert_eq!(after.rsp, 0x7000_0018);
    // Already as on entry to a function: as it is.
    let before = ThreadState { rsp: 0x7000_0008, ..before };
    let mut after = ThreadState { rip: 0x6000, ..before };
    redirected(&before, &mut after);
    assert_eq!(after.rsp, 0x7000_0008);
    // Not sent elsewhere, or given a stack too: as the handler left it.
    let before = ThreadState { rsp: 0x7000_0010, ..before };
    let mut same = before;
    redirected(&before, &mut same);
    assert_eq!(same.rsp, 0x7000_0010);
    let mut moved = ThreadState { rip: 0x6000, rsp: 0x9000_0000, ..before };
    redirected(&before, &mut moved);
    assert_eq!(moved.rsp, 0x9000_0000);
}
