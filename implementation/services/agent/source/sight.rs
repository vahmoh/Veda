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
#[path = "../../../../verification/unit/services/agent/sight/tests.rs"]
mod tests;
