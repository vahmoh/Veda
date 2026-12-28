// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `image::image`.

use super::*;

#[test]
fn conveniences() {
    let mut img = Image::from_fn(3, 2, |x, y| 0xFF00_0000 | (x << 8) | y);
    assert_eq!(img.get(2, 1), Some(0xFF00_0201));
    assert_eq!(img.get(3, 0), None);
    assert!(img.set(0, 0, 0x1234_5678));
    assert!(!img.set(0, 2, 0));
    assert_eq!(img.row(0)[0], 0x1234_5678);
    assert!(img.has_alpha());
    let bytes = img.to_rgba8();
    assert_eq!(&bytes[..4], &[0x34, 0x56, 0x78, 0x12]);
    assert_eq!(Image::from_rgba8(3, 2, &bytes).unwrap(), img);
    assert!(Image::from_pixels(2, 2, alloc::vec![0; 3]).is_err());
    assert_eq!(Image::try_new(4, 4).unwrap().pixels.len(), 16);
    for v in 1..=8 {
        assert_eq!(Orientation::from_exif(v).unwrap().exif_value(), v);
    }
    assert_eq!(Orientation::from_exif(9), None);
}
