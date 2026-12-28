// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::codec`.

use super::*;

fn picture() -> Bitmap {
    let mut b = Bitmap::new(16, 8);
    for (i, p) in b.pixels.iter_mut().enumerate() {
        let a = if i % 3 == 0 { 0x80 } else { 0xFF };
        *p = gfx::color::premultiply(a << 24 | (i as u32 * 16 % 256) << 16 | 0x4080);
    }
    b
}

#[test]
fn pictures_round_trip_through_files() {
    let b = picture();
    for format in [Format::Png, Format::Bmp, Format::Qoi] {
        let file = encode(&b, format, 90).unwrap();
        let back = decode(&file, 1 << 20).unwrap();
        assert_eq!(back.format, format);
        assert!(!back.damaged);
        // Premultiplying straight colours again loses nothing of what was premultiplied.
        assert_eq!(back.picture.pixels, b.pixels, "{format:?}");
    }
    // A JPEG is opaque: transparency goes over white.
    let jpeg = decode(&encode(&b, Format::Jpeg, 95).unwrap(), 1 << 20).unwrap();
    assert!(jpeg.picture.pixels.iter().all(|p| p >> 24 == 0xFF));
}

#[test]
fn limits_and_names() {
    let file = encode(&picture(), Format::Png, 90).unwrap();
    assert_eq!(decode(&file, 100).err(), Some(CodecError::TooLarge(100)));
    assert!(matches!(decode(b"not a picture", 1 << 20), Err(CodecError::Image(ImageError::UnknownFormat))));
    assert_eq!(format_of("/home/user/Pictures/Cat.JPEG"), Some(Format::Jpeg));
    assert_eq!(format_of("notes.txt"), None);
    assert_eq!(file_name(Some("/home/user/Pictures/Cat.jpg"), Format::Png), "Cat.png");
    assert_eq!(file_name(None, Format::Bmp), "Untitled.bmp");
    assert_eq!(file_name(Some(".hidden"), Format::Png), ".hidden.png");
}
