// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::sbc::tables`.

use super::*;

/// The windows are a symmetric prototype with every other block of 2M
/// coefficients negated: what a mistyped value would break.
#[test]
fn windows_are_the_prototypes_signed_by_block() {
    fn check(window: &[f32], m: usize) {
        let l = window.len();
        let proto = |i: usize| if (i / (2 * m)) % 2 == 1 { -window[i] } else { window[i] };
        for i in 1..l {
            assert_eq!(proto(i), proto(l - i), "coefficient {i} of {l}");
        }
    }
    check(&PROTO_4_40, 4);
    check(&PROTO_8_80, 8);
}
