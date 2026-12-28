// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gl::etc`.

use super::*;
use alloc::vec;

fn block(v: u64) -> [u8; 8] {
    v.to_be_bytes()
}

#[test]
fn individual_mode_matches_the_specification_example() {
    // R1 = 14, G1 = 3, B1 = 8: base color (238, 51, 136); table 0;
    // every texel index 0 (+2).
    let v: u64 = (14 << 60) | (3 << 52) | (8 << 44);
    let f = compressed(gl::COMPRESSED_RGB8_ETC2).unwrap();
    let out = f.decode(&block(v), 4, 4, 1).unwrap();
    assert_eq!(&out[..4], &[240, 53, 138, 255]);
}

#[test]
fn differential_mode_extends_five_bits() {
    // R = 28 (231), dR = -4 → 24 (198); G = 4 (33), dG = 2 → 6 (49);
    // B = 3 (24), dB = 0. Flip: subblock 2 is the bottom half. Table 7,
    // index 1 (+183) for every texel.
    let mut v: u64 = (28 << 59) | (0b100 << 56) | (4 << 51) | (2 << 48) | (3 << 43);
    v |= 1 << 33; // differential
    v |= 1 << 32; // flip
    v |= (7 << 37) | (7 << 34);
    v |= 0xFFFF; // LSBs: index 1
    let f = compressed(gl::COMPRESSED_RGB8_ETC2).unwrap();
    let out = f.decode(&block(v), 4, 4, 1).unwrap();
    // Top-left texel: subblock 1.
    assert_eq!(&out[..4], &[255, 216, 207, 255]);
    // Bottom-left: subblock 2.
    let o = (3 * 4) * 4;
    assert_eq!(&out[o..o + 4], &[255, 232, 207, 255]);
}

#[test]
fn eac_matches_the_specification_examples() {
    // Base 103, table 13, multiplier 2, texel b (x 0, y 1) index 3:
    // R11 gives 668; alpha 83.
    let index_b = 3u64 << 42;
    let v = (103u64 << 56) | (2 << 52) | (13 << 48) | index_b;
    let e = eac(v);
    assert_eq!(eac11(&e, 4, false), 668.0 / 2047.0);
    assert_eq!(eac_alpha(&eac(v), 4), 83);
    // Multiplier 0: 818.
    let v = (103u64 << 56) | (13 << 48) | index_b;
    assert_eq!(eac11(&eac(v), 4, false), 818.0 / 2047.0);
    // Signed: base 60, multiplier 2 → 320; base -128 counts as -127.
    let v = (60u64 << 56) | (2 << 52) | (13 << 48) | index_b;
    assert_eq!(eac11(&eac(v), 4, true), 320.0 / 1023.0);
    let v = (0x80u64 << 56) | (13 << 48) | (4u64 << 45);
    assert_eq!(eac11(&eac(v), 0, true), (-127.0 * 8.0) / 1023.0);
}

#[test]
fn punchthrough_index_2_is_transparent_black() {
    // Differential (opaque bit clear), texel a index 2 (MSB set).
    let v: u64 = (16 << 59) | (16 << 51) | (16 << 43) | (1 << 16);
    let f = compressed(gl::COMPRESSED_RGB8_PUNCHTHROUGH_ALPHA1_ETC2).unwrap();
    let out = f.decode(&block(v), 4, 4, 1).unwrap();
    assert_eq!(&out[..4], &[0, 0, 0, 0]);
    // Index 0 is unmodified and opaque.
    assert_eq!(&out[4..8], &[132, 132, 132, 255]);
}

#[test]
fn planar_mode_interpolates() {
    // R + dR overflows... no: B + dB overflows (B = 31, dB = +1) with R
    // and G in range selects planar. O = (0, 0, 0) at the corner.
    let mut v: u64 = (31u64 << 43) | (1 << 40);
    v |= 1 << 33;
    let f = compressed(gl::COMPRESSED_RGB8_ETC2).unwrap();
    let out = f.decode(&block(v), 4, 4, 1).unwrap();
    assert_eq!(out.len(), 64);
    // All texels opaque.
    assert!(out.chunks(4).all(|t| t[3] == 255));
}

#[test]
fn partial_blocks_and_sizes() {
    let f = compressed(gl::COMPRESSED_RG11_EAC).unwrap();
    assert_eq!(f.image_size(5, 5, 1), Some(4 * 16));
    let data = vec![0u8; 64];
    let out = f.decode(&data, 5, 5, 1).unwrap();
    assert_eq!(out.len(), 5 * 5 * 8);
}
