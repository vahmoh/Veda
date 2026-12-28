// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `alsa::recorder`.

use super::*;

#[test]
fn frames_are_made_stereo() {
    let mut out = Vec::new();
    // Four microphones: the even ones' mean on the left, the odd ones'.
    stereo(&[100, -100, 300, -300, 0, 8, 4, 0], 4, &mut out);
    assert_eq!(out, [200, -200, 2, 4]);
    // One: on both sides.
    stereo(&[7, -9], 1, &mut out);
    assert_eq!(out, [7, 7, -9, -9]);
    // Three: the first and third left, the second right.
    stereo(&[i16::MAX, 5, i16::MAX], 3, &mut out);
    assert_eq!(out, [i16::MAX, 5]);
}
