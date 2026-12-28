// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `nvidia`.

use super::*;

#[test]
fn a_gpu_is_a_vga_or_3d_controller_of_nvidias() {
    // An RTX 3060 and the same chip in a laptop with no outputs.
    assert!(is_gpu(0x10DE, 0x2520, 0x03, 0x00));
    assert!(is_gpu(0x10DE, 0x2520, 0x03, 0x02));
    // The card's sound function, its USB controller, another maker's
    // display controller, and a display controller that is neither kind.
    assert!(!is_gpu(0x10DE, 0x228E, 0x04, 0x03));
    assert!(!is_gpu(0x10DE, 0x1ADA, 0x0C, 0x03));
    assert!(!is_gpu(0x8086, 0x2520, 0x03, 0x00));
    assert!(!is_gpu(0x10DE, 0x2520, 0x03, 0x80));
    assert!(!is_gpu(0x10DE, 0x0008, 0x03, 0x00));
}
