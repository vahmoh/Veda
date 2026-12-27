// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gfx::color`.

use super::*;

/// Channel `s` (bit offset) of `px`.
fn ch(px: u32, s: u32) -> u32 {
    (px >> s) & 0xFF
}

#[test]
fn blending_is_exact_at_extremes() {
    assert_eq!(over(0xFF11_2233, 0xFF44_5566), 0xFF11_2233);
    assert_eq!(over(0, 0xFF44_5566), 0xFF44_5566);
    // 50% black over white is mid grey.
    let half_black = premultiply(0x8000_0000);
    let r = over(half_black, 0xFFFF_FFFF);
    assert_eq!(r >> 24, 0xFF);
    assert!(((r >> 16) & 0xFF).abs_diff(127) <= 1);
}

#[test]
fn premultiplying_rounds_each_channel() {
    for a in 0..=255u32 {
        for c in [0u32, 1, 2, 77, 128, 200, 254, 255] {
            let px = a << 24 | c << 16 | (255 - c) << 8 | (c / 2);
            let p = premultiply(px);
            assert_eq!(p >> 24, a);
            for s in [0, 8, 16] {
                assert_eq!(ch(p, s), (ch(px, s) * a + 127) / 255, "{px:08x} -> {p:08x}");
            }
        }
    }
}

#[test]
fn scale_rounds_every_channel_to_the_nearest() {
    for a in 0..=255u32 {
        for c in 0..=255u32 {
            // Every channel differs, so that lanes cannot leak into each other unseen.
            let px = c << 24 | (255 - c) << 16 | (c ^ 0x5A) << 8 | (c / 3);
            let got = scale(px, a);
            for s in [0, 8, 16, 24] {
                assert_eq!(ch(got, s), (ch(px, s) * a + 127) / 255, "c={c} a={a} channel {s}");
            }
        }
    }
}

#[test]
fn lerp_mixes_every_channel() {
    let (a, b) = (0x80FF_4010u32, 0xFF00_C0F0u32);
    for t in 0..=256u32 {
        let got = lerp_px(a, b, t);
        for s in [0, 8, 16, 24] {
            assert_eq!(ch(got, s), (ch(a, s) * (256 - t) + ch(b, s) * t) >> 8, "t={t} channel {s}");
        }
    }
}

#[test]
fn runs_blend_like_single_pixels() {
    let row: [u32; 9] = [0xFF10_2030, 0xFF10_2030, 0, 0x8040_4040, 0x8040_4040, 0xFFFF_FFFF, 0, 0, 0x0102_0304];
    for px in [0x8000_0000u32, premultiply(0x40FF_8000), 0xFF12_3456, 0, 0x0101_0101] {
        let mut run = row;
        blend_run(&mut run, px);
        let want = row.map(|d| over(px, d));
        assert_eq!(run, want, "{px:08x}");
    }
    blend_run(&mut [], 0x8000_0000);
}
