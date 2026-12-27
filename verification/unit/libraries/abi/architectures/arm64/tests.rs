// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `abi::arm64`.

use super::*;

#[test]
fn a_resumed_thread_keeps_only_the_flags_user_code_may_change() {
    // The condition flags stay.
    assert_eq!(resumed_flags(0x6000_0000), 0x6000_0000);
    // Another exception level, masked interrupts and single-stepping
    // do not.
    assert_eq!(resumed_flags(0x3C5), 0);
    assert_eq!(resumed_flags(1 << 21), 0);
}

#[test]
fn signal_frames_are_below_the_stack_pointer_and_aligned() {
    for sp in [0x7fff_0000_1000, 0x7fff_0000_1010, 0x7fff_0000_0ff0, 0x5555_0000_0120] {
        let frame = signal_frame(sp);
        assert_eq!(frame % 64, 0, "{sp:#x}");
        let end = frame + core::mem::size_of::<ThreadState>();
        assert!(end <= sp && sp - end < 64, "{sp:#x}");
        assert_eq!(entry_stack_pointer(frame) % 16, 0);
    }
}
