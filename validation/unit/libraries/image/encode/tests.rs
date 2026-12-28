// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `image::encode`.

use super::*;

#[test]
fn png_filters_predict_from_their_neighbours() {
    let prev = [10u8, 20, 30, 40, 50, 60];
    let row = [12u8, 25, 31, 49, 47, 70];
    let mut out = [0u8; 6];
    filter_row(0, &row, &prev, 3, &mut out);
    assert_eq!(out, row, "none");
    filter_row(1, &row, &prev, 3, &mut out);
    assert_eq!(out, [12, 25, 31, 37, 22, 39], "sub: minus the pixel on the left");
    filter_row(2, &row, &prev, 3, &mut out);
    assert_eq!(out, [2, 5, 1, 9, 253, 10], "up: minus the pixel above");
    filter_row(3, &row, &prev, 3, &mut out);
    assert_eq!(out, [7, 15, 16, 23, 10, 25], "average of left and above");
    assert_eq!(paeth(10, 20, 30), 10);
    assert_eq!(paeth(30, 20, 10), 30);
    assert_eq!(paeth(20, 30, 25), 25);
    // A flat row costs nothing with the filter that predicts it.
    let flat = [7u8; 9];
    assert_eq!(filter_row(1, &flat, &[0; 9], 3, &mut [0; 9]), 21);
    assert_eq!(filter_row(2, &flat, &flat, 3, &mut [0; 9]), 0);
}

#[test]
fn png_chunks_carry_their_crc() {
    let mut out = Vec::new();
    write_chunk(&mut out, b"IEND", &[]);
    // The CRC every PNG ends with.
    assert_eq!(out, [0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]);
}
