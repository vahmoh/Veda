// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::sight`.

use alloc::vec::Vec;

use image::Image;

use super::*;

/// What a model would see: the JPEG decoded again.
fn seen(picture: &Picture) -> Image {
    let jpeg = Base64::decode_vec(&picture.jpeg).expect("base64");
    assert_eq!(image::detect(&jpeg), Some(image::Format::Jpeg));
    let image = image::decode(&jpeg).expect("a JPEG");
    assert_eq!((image.width, image.height), (picture.width, picture.height));
    image
}

fn rgb(pixel: u32) -> (i32, i32, i32) {
    ((pixel >> 16 & 0xFF) as i32, (pixel >> 8 & 0xFF) as i32, (pixel & 0xFF) as i32)
}

fn near(pixel: u32, want: (i32, i32, i32)) -> bool {
    let (r, g, b) = rgb(pixel);
    (r - want.0).abs() < 24 && (g - want.1).abs() < 24 && (b - want.2).abs() < 24
}

#[test]
fn a_picture_is_scaled_to_its_longer_side() {
    // Red on the left half, blue on the right.
    let wide = Image::from_fn(2000, 500, |x, _| if x < 1000 { 0xFFD0_2020 } else { 0xFF20_20D0 });
    let file = image::encode_png(&wide).unwrap();
    let shown = show("~/Pictures/Wide.png", &file, MANY).unwrap();
    assert_eq!((shown.width, shown.height), (2000, 500));
    assert_eq!(shown.picture.name, "~/Pictures/Wide.png");
    assert_eq!((shown.picture.width, shown.picture.height), (512, 128));
    let small = seen(&shown.picture);
    assert!(near(small.get(100, 64).unwrap(), (0xD0, 0x20, 0x20)));
    assert!(near(small.get(400, 64).unwrap(), (0x20, 0x20, 0xD0)));
    // Alone, it is shown larger; a small one is never enlarged.
    assert_eq!(show("w", &file, side(1)).unwrap().picture.width, 1024);
    assert_eq!((side(1), side(2), side(MOST)), (ALONE, MANY, MANY));
    let little = image::encode_png(&Image::filled(40, 30, 0xFF10_8010)).unwrap();
    let shown = show("l", &little, MANY).unwrap();
    assert_eq!((shown.picture.width, shown.picture.height), (40, 30));
}

#[test]
fn what_lets_the_background_through_is_laid_on_white() {
    // Clear on the left, half-clear black in the middle, green on the right.
    let picture = Image::from_fn(300, 100, |x, _| match x / 100 {
        0 => 0x0000_0000,
        1 => 0x8000_0000,
        _ => 0xFF00_C000,
    });
    let shown = show("orb", &image::encode_png(&picture).unwrap(), MANY).unwrap();
    let small = seen(&shown.picture);
    assert!(near(small.get(50, 50).unwrap(), (255, 255, 255)));
    assert!(near(small.get(150, 50).unwrap(), (127, 127, 127)));
    assert!(near(small.get(250, 50).unwrap(), (0, 0xC0, 0)));
}

#[test]
fn a_picture_is_shown_turned_as_its_file_says() {
    // Stored lying on its side, with the tag that says so: 60 × 40 in
    // the file, 40 × 60 as people see it.
    let stored = Image::from_fn(60, 40, |x, _| if x < 30 { 0xFFE0_E0E0 } else { 0xFF20_2020 });
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II*\0\x08\0\0\0\x01\0");
    tiff.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
    tiff.extend_from_slice(&[0, 0, 0, 0]);
    let options = JpegOptions { exif: Some(tiff), quality: 95, ..JpegOptions::default() };
    let file = image::encode_jpeg(&stored, &options).unwrap();
    let shown = show("turned", &file, MANY).unwrap();
    assert_eq!((shown.width, shown.height), (40, 60));
    assert_eq!((shown.picture.width, shown.picture.height), (40, 60));
    // Turned a quarter clockwise: the file's left is the top.
    let small = seen(&shown.picture);
    assert!(near(small.get(20, 8).unwrap(), (0xE0, 0xE0, 0xE0)));
    assert!(near(small.get(20, 52).unwrap(), (0x20, 0x20, 0x20)));
}

#[test]
fn what_cannot_be_shown_is_said_in_words() {
    let said = show("notes", b"These are notes, not a picture.", MANY).unwrap_err();
    assert!(said.contains("not a picture that can be shown"), "{said}");
    // Too many pixels: said from the file's head, without decoding it
    // (a bitmap's head, which says 6000 × 6000 of an 8 × 8 picture).
    let mut huge = image::encode_bmp(&Image::filled(8, 8, 0xFF00_0000)).unwrap();
    huge[18..22].copy_from_slice(&6000u32.to_le_bytes());
    huge[22..26].copy_from_slice(&6000u32.to_le_bytes());
    let said = show("huge", &huge, MANY).unwrap_err();
    assert!(said.contains("too large to be shown (6000 × 6000 pixels)"), "{said}");
    // Cut short.
    let whole = image::encode_png(&Image::filled(64, 64, 0xFF33_6699)).unwrap();
    let said = show("cut", &whole[..whole.len() / 2], MANY).unwrap_err();
    assert!(said.contains("could not be read as a picture"), "{said}");
}
