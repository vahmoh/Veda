// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a language model is shown of a picture.
//!
//! A model that sees is shown a picture as a small JPEG: the file is
//! decoded by Veda's `image` library (PNG, JPEG, BMP or QOI, within
//! limits), turned as its EXIF data says, laid on white where it lets
//! the background through, scaled down to at most [`ALONE`] pixels on its
//! longer side ([`MANY`] when it is one of several) and encoded again.
//! What a picture costs a model goes by its size in pixels, so this
//! bounds it, whatever the file: a picture shown alone is large enough to
//! read what is written in it, one of several to tell what it is of.
//!
//! Nothing here does I/O: the worker reads the files (`look_at_pictures`
//! in the agent's program), and the conversation keeps what [`show`]
//! makes of each ([`crate::local::History::result_shown`]).

use alloc::format;
use alloc::string::{String, ToString};

use base64ct::{Base64, Encoding};
use image::{DecodeOptions, Filter, ImageError, JpegOptions, Subsampling};

/// The most pictures one call shows.
pub const MOST: usize = 8;
/// The longer side of a picture shown alone, in pixels.
pub const ALONE: u32 = 1024;
/// The longer side of a picture shown with others.
pub const MANY: u32 = 512;
/// The largest file that is read to be shown.
pub const MAX_FILE: u64 = 32 * 1024 * 1024;
/// The most pixels a picture may have to be shown: decoded, each takes
/// four bytes of the agent's memory until the picture is scaled.
pub const MAX_PIXELS: u64 = 24_000_000;
/// The JPEG's quality: what a model is shown need not be kept.
const QUALITY: u8 = 80;

/// A picture as a model is shown it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// What it is of, as the result names it: its path.
    pub name: String,
    /// Its size as shown, in pixels.
    pub width: u32,
    pub height: u32,
    /// The JPEG file, in base64.
    pub jpeg: String,
}

/// A picture made ready to be shown, and the size of the file's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The size of the picture in the file, as people see it (turned as
    /// its EXIF data says).
    pub width: u32,
    pub height: u32,
    pub picture: Picture,
}

/// The longer side pictures are shown with, `count` of them at once.
pub fn side(count: usize) -> u32 {
    if count <= 1 { ALONE } else { MANY }
}

/// Makes the picture in `file` ready to be shown under `name`, at most
/// `side` pixels on its longer side. An error is in words for the model.
pub fn show(name: &str, file: &[u8], side: u32) -> Result<Shown, String> {
    let limits = DecodeOptions { max_pixels: MAX_PIXELS, ..DecodeOptions::DEFAULT };
    let problem = |e: ImageError| match e {
        ImageError::UnknownFormat => "it is not a picture that can be shown (PNG, JPEG, BMP or QOI)".to_string(),
        ImageError::TooLarge { width, height } => format!("it is too large to be shown ({width} × {height} pixels)"),
        ImageError::OutOfMemory => "there is not enough memory to show it".to_string(),
        other => format!("it could not be read as a picture ({other})"),
    };
    // Its size first, from the file's head: one too large is not decoded.
    let info = image::read_info(file).map_err(problem)?;
    limits.check_dimensions(info.width, info.height).map_err(problem)?;
    // A checksum that does not match is a tool's fault more often than the
    // picture's: it is shown all the same.
    let decoded = match image::decode_with(file, &limits) {
        Err(ImageError::ChecksumMismatch(_)) => {
            image::decode_with(file, &DecodeOptions { verify_checksums: false, ..limits })
        }
        other => other,
    };
    let full = decoded.map_err(problem)?;
    let (width, height) = (full.width, full.height);
    let mut small = image::thumbnail(&full, side, side, Filter::Box);
    drop(full);
    // A JPEG has no alpha: what lets the background through is laid on
    // white, as a page would show it.
    for pixel in &mut small.pixels {
        let (colour, alpha) = (*pixel, *pixel >> 24);
        if alpha < 255 {
            let over = |shift: u32| (((colour >> shift) & 0xFF) * alpha + 255 * (255 - alpha) + 127) / 255;
            *pixel = 0xFF00_0000 | over(16) << 16 | over(8) << 8 | over(0);
        }
    }
    let options = JpegOptions { quality: QUALITY, subsampling: Subsampling::Yuv420, ..JpegOptions::default() };
    let jpeg = image::encode_jpeg(&small, &options).map_err(problem)?;
    Ok(Shown {
        width,
        height,
        picture: Picture {
            name: name.to_string(),
            width: small.width,
            height: small.height,
            jpeg: Base64::encode_string(&jpeg),
        },
    })
}

#[cfg(test)]
mod tests {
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
}
