// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `abi::amd64`.

use super::*;

#[test]
fn a_resumed_thread_keeps_only_the_flags_user_code_may_change() {
    // Carry, zero, sign, direction and overflow stay; interrupts come on.
    assert_eq!(resumed_flags(0x0001 | 0x0040 | 0x0080 | 0x0400 | 0x0800), 0x0cc1 | INTERRUPT_FLAG);
    // Single-stepping (TF), I/O privilege, nested tasks, resume,
    // virtual-8086 mode and alignment checks do not.
    assert_eq!(resumed_flags(0x0100 | 0x3000 | 0x4000 | 0x1_0000 | 0x2_0000 | 0x4_0000), INTERRUPT_FLAG);
    // Interrupts are on whatever is asked.
    assert_eq!(resumed_flags(0), INTERRUPT_FLAG);
}

#[test]
fn signal_frames_leave_the_red_zone_and_are_aligned() {
    for sp in [0x7fff_0000_1000, 0x7fff_0000_1008, 0x7fff_0000_0ff0, 0x5555_0000_0123] {
        let frame = signal_frame(sp);
        assert_eq!(frame % 64, 0, "{sp:#x}");
        // The frame ends below the 128 bytes the interrupted code may
        // use under its stack pointer, and not far below.
        let end = frame + core::mem::size_of::<ThreadState>();
        assert!(end <= sp - 128 && sp - 128 - end < 64, "{sp:#x}");
        // The entry's stack pointer is as on entry to a function.
        assert_eq!(entry_stack_pointer(frame) % 16, 8);
    }
}
