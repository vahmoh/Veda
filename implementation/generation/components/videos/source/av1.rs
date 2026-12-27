// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! AV1 encoding with rav1e: the settings every sample shares, the packets
//! as Matroska stores them and the fingerprints of the pictures a decoder
//! makes of them.
//!
//! rav1e is built without assembly and without threads, so an encode gives
//! the same bytes on every run. Low latency mode makes every packet one
//! shown frame, in display order, and each packet carries the encoder's
//! reconstruction of its frame (`Packet::rec`, after the loop filters):
//! the very picture a decoder outputs, since AV1 decoding is exact and
//! there is no film grain to add on top.

use std::fmt;

use rav1e::prelude::{
    ChromaSampling, ColorDescription, ColorPrimaries, Config, Context, EncoderConfig, EncoderStatus, Frame, FrameType,
    InvalidConfig, MatrixCoefficients, PixelRange, Rational, SceneDetectionSpeed, TransferCharacteristics,
};

use crate::yuv::Yuv420;
use md5::{Digest, Md5};

/// OBU types (AV1 specification, section 6.2.2).
pub const OBU_SEQUENCE_HEADER: u8 = 1;
pub const OBU_TEMPORAL_DELIMITER: u8 = 2;

/// How to encode a video.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub width: usize,
    pub height: usize,
    /// Frames per second.
    pub fps: u64,
    /// Frames from one key frame to the next (fixed).
    pub key_interval: u64,
    /// The base quantizer index (0-255; rav1e gives key frames a finer one).
    pub quantizer: usize,
    /// rav1e's speed preset (0-10).
    pub speed: u8,
}

impl Settings {
    /// rav1e's configuration for these settings.
    pub fn encoder_config(&self) -> EncoderConfig {
        let mut enc = EncoderConfig::with_speed_preset(self.speed);
        enc.width = self.width;
        enc.height = self.height;
        enc.time_base = Rational::new(1, self.fps);
        enc.bit_depth = 8;
        enc.chroma_sampling = ChromaSampling::Cs420;
        enc.pixel_range = PixelRange::Limited;
        enc.color_description = Some(ColorDescription {
            color_primaries: ColorPrimaries::BT709,
            transfer_characteristics: TransferCharacteristics::BT709,
            matrix_coefficients: MatrixCoefficients::BT709,
        });
        enc.low_latency = true;
        enc.min_key_frame_interval = self.key_interval;
        enc.max_key_frame_interval = self.key_interval;
        enc.quantizer = self.quantizer;
        enc.bitrate = 0;
        enc.film_grain_params = None;
        // Key frames at the fixed interval only.
        enc.speed_settings.scene_detection_mode = SceneDetectionSpeed::None;
        enc
    }
}

/// One frame as Matroska stores it.
#[derive(Clone, Debug)]
pub struct Packet {
    /// The temporal unit without its temporal delimiter.
    pub data: Vec<u8>,
    pub key: bool,
}

/// An encoded video.
#[derive(Clone, Debug)]
pub struct Video {
    /// The AV1CodecConfigurationRecord, with the sequence header OBU as its
    /// `configOBUs` (Matroska's CodecPrivate).
    pub config: Vec<u8>,
    /// Every frame, in display order.
    pub packets: Vec<Packet>,
    /// The MD5 of every decoded picture's visible planes, in display order.
    pub md5: Vec<[u8; 16]>,
    /// The decoded pictures asked for with [`Encoder::keep`].
    pub kept: Vec<(u64, Yuv420)>,
}

/// What can go wrong while encoding.
#[derive(Debug)]
pub enum Error {
    /// rav1e refuses the settings.
    Config(InvalidConfig),
    /// rav1e failed.
    Encoder(EncoderStatus),
    /// A picture of the wrong size.
    Size { expected: (usize, usize), got: (usize, usize) },
    /// The stream is not as these videos need it.
    Stream(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Config(e) => write!(f, "rav1e refuses the settings: {e}"),
            Error::Encoder(e) => write!(f, "rav1e failed: {e}"),
            Error::Size { expected, got } => {
                write!(f, "a {}x{} picture for a {}x{} video", got.0, got.1, expected.0, expected.1)
            }
            Error::Stream(what) => write!(f, "the AV1 stream {what}"),
        }
    }
}

/// An encode in progress: pictures go in one by one.
pub struct Encoder {
    ctx: Context<u8>,
    settings: Settings,
    sent: u64,
    sequence_header: Option<Vec<u8>>,
    packets: Vec<Packet>,
    md5: Vec<[u8; 16]>,
    keep: Vec<u64>,
    kept: Vec<(u64, Yuv420)>,
}

impl Encoder {
    pub fn new(settings: Settings) -> Result<Encoder, Error> {
        if settings.key_interval == 0 {
            return Err(Error::Stream("needs key frames".into()));
        }
        let config = Config::new().with_encoder_config(settings.encoder_config());
        let ctx = config.new_context().map_err(Error::Config)?;
        Ok(Encoder {
            ctx,
            settings,
            sent: 0,
            sequence_header: None,
            packets: Vec::new(),
            md5: Vec::new(),
            keep: Vec::new(),
            kept: Vec::new(),
        })
    }

    /// Keeps the decoded pictures of these frames (for previews).
    pub fn keep(&mut self, frames: Vec<u64>) {
        self.keep = frames;
    }

    /// Encodes the next picture (packets come out as rav1e's look-ahead allows).
    pub fn push(&mut self, picture: &Yuv420) -> Result<(), Error> {
        let expected = (self.settings.width, self.settings.height);
        if (picture.width, picture.height) != expected {
            return Err(Error::Size { expected, got: (picture.width, picture.height) });
        }
        let mut frame = self.ctx.new_frame();
        let (cw, _) = picture.chroma_size();
        frame.planes[0].copy_from_raw_u8(&picture.y, picture.width, 1);
        frame.planes[1].copy_from_raw_u8(&picture.u, cw, 1);
        frame.planes[2].copy_from_raw_u8(&picture.v, cw, 1);
        self.ctx.send_frame(frame).map_err(Error::Encoder)?;
        self.sent += 1;
        self.receive()?;
        Ok(())
    }

    /// Takes the packets rav1e has ready; true once it has made them all.
    fn receive(&mut self) -> Result<bool, Error> {
        loop {
            match self.ctx.receive_packet() {
                Ok(p) => self.take(p)?,
                Err(EncoderStatus::Encoded) => {}
                Err(EncoderStatus::NeedMoreData) => return Ok(false),
                Err(EncoderStatus::LimitReached) => return Ok(true),
                Err(e) => return Err(Error::Encoder(e)),
            }
        }
    }

    fn take(&mut self, p: rav1e::Packet<u8>) -> Result<(), Error> {
        let n = self.packets.len() as u64;
        if p.input_frameno != n {
            return Err(Error::Stream(format!("has frame {} where frame {n} belongs", p.input_frameno)));
        }
        let key = p.frame_type == FrameType::KEY;
        if key != n.is_multiple_of(self.settings.key_interval) {
            let what = if key { "an unexpected key frame" } else { "no key frame" };
            return Err(Error::Stream(format!("has {what} at frame {n}")));
        }
        let rec = p.rec.as_ref().ok_or_else(|| Error::Stream(format!("frame {n} has no reconstruction")))?;
        self.md5.push(picture_md5(rec, self.settings.width, self.settings.height));
        if self.keep.contains(&n) {
            self.kept.push((n, picture(rec, self.settings.width, self.settings.height)));
        }
        let obus = split_obus(&p.data).map_err(|e| Error::Stream(format!("frame {n}: {e}")))?;
        if key && self.sequence_header.is_none() {
            let sh = obus.iter().find(|o| o.kind == OBU_SEQUENCE_HEADER);
            let sh = sh.ok_or_else(|| Error::Stream("starts without a sequence header".into()))?;
            self.sequence_header = Some(p.data[sh.bytes.clone()].to_vec());
        }
        let mut data = Vec::with_capacity(p.data.len());
        for o in obus.iter().filter(|o| o.kind != OBU_TEMPORAL_DELIMITER) {
            data.extend_from_slice(&p.data[o.bytes.clone()]);
        }
        self.packets.push(Packet { data, key });
        Ok(())
    }

    /// Encodes what is left and returns the video.
    pub fn finish(mut self) -> Result<Video, Error> {
        self.ctx.flush();
        if !self.receive()? {
            return Err(Error::Stream("ended early".into()));
        }
        if self.packets.len() as u64 != self.sent {
            return Err(Error::Stream(format!("has {} frames of {}", self.packets.len(), self.sent)));
        }
        let sequence_header = self.sequence_header.ok_or_else(|| Error::Stream("is empty".into()))?;
        let mut config = self.ctx.container_sequence_header();
        config.extend_from_slice(&sequence_header);
        Ok(Video { config, packets: self.packets, md5: self.md5, kept: self.kept })
    }
}

/// The MD5 of a picture's visible planes as a decoder hashes them: Y
/// (`width` bytes by `height` rows), then U and V (half of each, rounded up).
fn picture_md5(frame: &Frame<u8>, width: usize, height: usize) -> [u8; 16] {
    let mut md5 = Md5::new();
    for (i, plane) in frame.planes.iter().enumerate() {
        let (w, h) = if i == 0 { (width, height) } else { (width.div_ceil(2), height.div_ceil(2)) };
        let stride = plane.cfg.stride;
        let data = plane.data_origin();
        for y in 0..h {
            md5.update(&data[y * stride..y * stride + w]);
        }
    }
    md5.finalize().into()
}

/// The visible part of a frame.
fn picture(frame: &Frame<u8>, width: usize, height: usize) -> Yuv420 {
    let plane = |i: usize, w: usize, h: usize| {
        let p = &frame.planes[i];
        let data = p.data_origin();
        (0..h).flat_map(|y| data[y * p.cfg.stride..y * p.cfg.stride + w].iter().copied()).collect()
    };
    let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
    Yuv420 { width, height, y: plane(0, width, height), u: plane(1, cw, ch), v: plane(2, cw, ch) }
}

/// One OBU of a temporal unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Obu {
    pub kind: u8,
    /// The whole OBU (header, size and payload) within the temporal unit.
    pub bytes: std::ops::Range<usize>,
}

/// Splits a temporal unit in the low overhead format (section 5.2) into
/// OBUs. Only the last OBU may lack a size field.
pub fn split_obus(data: &[u8]) -> Result<Vec<Obu>, String> {
    let mut obus = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let start = at;
        let header = data[at];
        if header & 0x80 != 0 {
            return Err(format!("an OBU at {start} has its forbidden bit set"));
        }
        let kind = (header >> 3) & 0xF;
        let extension = header & 0x04 != 0;
        let has_size = header & 0x02 != 0;
        at += 1 + extension as usize;
        if at > data.len() {
            return Err(format!("an OBU header at {start} is cut short"));
        }
        let end = if has_size {
            let (size, len) = leb128(data.get(at..).unwrap_or(&[]))?;
            at += len;
            usize::try_from(size).ok().and_then(|s| at.checked_add(s)).ok_or("an OBU is too large")?
        } else {
            data.len()
        };
        if end > data.len() {
            return Err(format!("an OBU at {start} runs past the end"));
        }
        obus.push(Obu { kind, bytes: start..end });
        at = end;
    }
    Ok(obus)
}

/// Reads a `leb128()` number: (value, bytes read).
fn leb128(data: &[u8]) -> Result<(u64, usize), String> {
    let mut value = 0u64;
    for (i, &b) in data.iter().take(8).enumerate() {
        value |= ((b & 0x7F) as u64) << (7 * i);
        if b & 0x80 == 0 {
            return Ok((value, i + 1));
        }
    }
    Err("an OBU size is cut short".into())
}

#[cfg(test)]
#[path = "../../../../../verification/unit/generation/components/videos/av1/tests.rs"]
mod tests;
