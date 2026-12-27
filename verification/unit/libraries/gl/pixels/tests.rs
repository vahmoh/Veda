// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gl::pixels`.

use super::*;
use alloc::vec;

fn store(alignment: u32) -> PixelStore {
    PixelStore { alignment, ..PixelStore::default() }
}

#[test]
fn rows_are_aligned_as_the_specification_says() {
    // RGB bytes: 3 per pixel, rows padded to 4.
    let l = layout(Client::new(gl::RGB, gl::UNSIGNED_BYTE), 5, 3, 1, &store(4)).unwrap();
    assert_eq!((l.row, l.row_bytes, l.end), (16, 15, 16 * 2 + 15));
    // Elements at least as large as the alignment are not padded.
    let l = layout(Client::new(gl::RGB, gl::FLOAT), 5, 2, 1, &store(4)).unwrap();
    assert_eq!(l.row, 60);
    // ... but 4-byte floats are with an alignment of 8.
    let l = layout(Client::new(gl::RGB, gl::FLOAT), 5, 2, 1, &store(8)).unwrap();
    assert_eq!(l.row, 64);
    // Packed types count as one element.
    let l = layout(Client::new(gl::RGB, gl::UNSIGNED_SHORT_5_6_5), 3, 2, 1, &store(4)).unwrap();
    assert_eq!(l.row, 8);
}

#[test]
fn skips_row_length_and_image_height() {
    let s = PixelStore { alignment: 1, row_length: 10, image_height: 4, skip_pixels: 2, skip_rows: 1, skip_images: 1 };
    let l = layout(Client::new(gl::RGBA, gl::UNSIGNED_BYTE), 3, 2, 2, &s).unwrap();
    assert_eq!(l.row, 40);
    assert_eq!(l.image, 160);
    assert_eq!(l.start, 160 + 40 + 8);
    assert_eq!(l.end, l.start + 160 + 40 + 12);
}

#[test]
fn huge_boxes_do_not_overflow() {
    let s = PixelStore { row_length: u32::MAX, image_height: u32::MAX, skip_images: u32::MAX, ..store(1) };
    let l = layout(Client::new(gl::RGBA, gl::FLOAT), u32::MAX, u32::MAX, u32::MAX, &s);
    assert!(l.is_none() || l.unwrap().end > 0);
}

#[test]
fn unpack_converts_and_expands() {
    let src = [10u8, 20, 30, 40, 50, 60, 0, 0];
    let l = layout(Client::new(gl::RGB, gl::UNSIGNED_BYTE), 2, 1, 1, &store(4)).unwrap();
    let out = unpack(Client::new(gl::RGB, gl::UNSIGNED_BYTE), &src, &l, 2, 1, 1, Format::Rgbx8Unorm).unwrap();
    assert_eq!(out, [10, 20, 30, 255, 40, 50, 60, 255]);
    // sRGB values move unconverted.
    let l4 = layout(Client::new(gl::RGBA, gl::UNSIGNED_BYTE), 1, 1, 1, &store(4)).unwrap();
    let out = unpack(Client::new(gl::RGBA, gl::UNSIGNED_BYTE), &src, &l4, 1, 1, 1, Format::Rgba8Srgb).unwrap();
    assert_eq!(out, [10, 20, 30, 40]);
    // Bytes to 4-bit components round to nearest.
    let px = [0u8, 255, 136, 119];
    let l = layout(Client::new(gl::RGBA, gl::UNSIGNED_BYTE), 1, 1, 1, &store(4)).unwrap();
    let out = unpack(Client::new(gl::RGBA, gl::UNSIGNED_BYTE), &px, &l, 1, 1, 1, Format::Rgba4Unorm).unwrap();
    let v = u16::from_le_bytes([out[0], out[1]]);
    assert_eq!(v, (15 << 8) | (8 << 4) | 7);
}

#[test]
fn pack_round_trips_and_keeps_padding() {
    let texels = [1u8, 2, 3, 4, 5, 6, 7, 8];
    let client = Client::new(gl::RGBA, gl::UNSIGNED_BYTE);
    let s = PixelStore { row_length: 3, ..store(4) };
    let l = layout(client, 1, 2, 1, &s).unwrap();
    let mut dst = vec![0xAAu8; l.end];
    pack(Format::Rgba8Unorm, &texels, 1, 2, client, &l, &mut dst);
    assert_eq!(&dst[0..4], &[1, 2, 3, 4]);
    assert_eq!(&dst[4..12], &[0xAA; 8]);
    assert_eq!(&dst[12..16], &[5, 6, 7, 8]);
    // Float framebuffers read as floats.
    let f = 0.25f32.to_bits().to_le_bytes();
    let one = 1.0f32.to_bits().to_le_bytes();
    let half = [f, f, f, one].concat();
    let client = Client::new(gl::RGBA, gl::FLOAT);
    let l = layout(client, 1, 1, 1, &store(4)).unwrap();
    let mut dst = vec![0u8; 16];
    pack(Format::Rgba32Float, &half, 1, 1, client, &l, &mut dst);
    assert_eq!(dst, half);
}
