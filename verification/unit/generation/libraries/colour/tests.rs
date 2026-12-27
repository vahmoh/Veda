// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gencommon::colour`.

use super::*;

#[test]
fn colours_mix_and_step() {
    assert_eq!(hex(0xFF8000), [1.0, 128.0 / 255.0, 0.0]);
    assert_eq!(mix([0.0; 3], [1.0, 0.5, 0.0], 0.5), [0.5, 0.25, 0.0]);
    assert_eq!(add(scale([1.0, 0.5, 0.25], 2.0), [0.0, 0.0, 0.5]), [2.0, 1.0, 1.0]);
    assert_eq!((smoothstep(0.0, 1.0, -1.0), smoothstep(0.0, 1.0, 0.5), smoothstep(0.0, 1.0, 2.0)), (0.0, 0.5, 1.0));
    let stops = [(0.0, [0.0; 3]), (0.5, [1.0; 3]), (1.0, [0.0; 3])];
    assert_eq!(gradient(&stops, -1.0), [0.0; 3]);
    assert_eq!(gradient(&stops, 0.25), [0.5; 3]);
    assert_eq!(gradient(&stops, 0.5), [1.0; 3]);
    assert_eq!(gradient(&stops, 2.0), [0.0; 3]);
}
