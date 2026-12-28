// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::font`.

use super::*;

#[test]
fn every_capital_has_strokes_on_its_grid() {
    for c in 'A'..='Z' {
        let s = strokes(c);
        assert!(!s.is_empty(), "{c}");
        for &(x0, y0, x1, y1) in s {
            for v in [x0, x1] {
                assert!((-0.5..=4.5).contains(&v), "{c}");
            }
            for v in [y0, y1] {
                assert!((-0.5..=6.0).contains(&v), "{c}");
            }
        }
    }
    assert_eq!(width("VEDA"), 4.0 * ADVANCE - (ADVANCE - 4.0));
    assert_eq!(layout("V A", 12.0).len(), 5);
}
