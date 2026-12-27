// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::mix`.

use super::*;
use alloc::vec;

#[test]
fn conversions() {
    assert_eq!(f32_to_i16(0.0), 0);
    assert_eq!(f32_to_i16(1.0), 32767);
    assert_eq!(f32_to_i16(-1.0), -32768);
    assert_eq!(f32_to_i16(-2.0), -32768);
    assert_eq!(f32_to_i16(0.5), 16384);
    assert!((slider_to_gain(0.5) - 0.125).abs() < 1e-6);
    assert_eq!(slider_to_gain(2.0), 1.0);
    assert_eq!(gain_q15(1.0), UNITY_Q15);
    assert_eq!(gain_q15(2.0), UNITY_Q15);
    assert_eq!(gain_q15(-1.0), 0);
}

#[test]
fn surround_folds_into_stereo() {
    let d = Downmix::new(6);
    // Front left on its own stays left; the centre goes to both sides
    // alike; the low frequency effects are left out.
    let [l, r] = d.frame([0.5, 0.0, 0.0, 0.0, 0.0, 0.0].into_iter());
    assert!(l > 6_000 && r == 0, "{l} {r}");
    let [l, r] = d.frame([0.0, 0.0, 0.5, 0.0, 0.0, 0.0].into_iter());
    assert!(l == r && l > 4_000, "{l} {r}");
    assert_eq!(d.frame([0.0, 0.0, 0.0, 0.9, 0.0, 0.0].into_iter()), [0, 0]);
    // Full scale on every channel does not overflow.
    assert!(d.frame([1.0; 8].into_iter()).iter().all(|&s| s >= 32_000));
}

#[test]
fn mixing_sums_and_clamps() {
    let mut acc = vec![0i32; 4];
    mix_into(&mut acc, &[30_000, -30_000, 100, 0], 2, UNITY_Q15, UNITY_Q15);
    mix_into(&mut acc, &[30_000, -30_000, 100, 0], 2, UNITY_Q15 / 2, UNITY_Q15 / 2);
    assert_eq!(acc, vec![45_000, -45_000, 150, 0]);
    let mut out = vec![0i16; 4];
    finish_mix(&acc, &mut out, UNITY_Q15);
    assert_eq!(out, vec![32767, -32768, 150, 0]);
    finish_mix(&acc, &mut out, UNITY_Q15 / 2);
    assert_eq!(out, vec![22_500, -22_500, 75, 0]);
}

#[test]
fn gain_ramps_are_monotonic() {
    let mut acc = vec![0i32; 200];
    let src = vec![10_000i16; 200];
    mix_into(&mut acc, &src, 2, 0, UNITY_Q15);
    assert_eq!(acc[0], 0);
    assert!(acc.windows(2).all(|w| w[1] >= w[0]));
    assert!(acc[199] > 9_800);
}

#[test]
fn channel_conversion() {
    let mut out = vec![0i16; 4];
    assert_eq!(convert_channels(&[1, 3, 5, 7], 2, &mut out, 1), 2);
    assert_eq!(&out[..2], &[2, 6]);
    assert_eq!(convert_channels(&[4, 8], 1, &mut out, 2), 2);
    assert_eq!(out, vec![4, 4, 8, 8]);
}
