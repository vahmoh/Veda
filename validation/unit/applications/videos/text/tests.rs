// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videos::text`.

use super::*;
use proto::media::Colour;

#[test]
fn times() {
    assert_eq!(precise(4_033_333), "0:04.033");
    assert_eq!(precise(3_725_000_001), "1:02:05.000");
    assert_eq!(precise(-5), "0:00.000");
}

#[test]
fn descriptions() {
    assert_eq!(resolution(1280, 720), "720p");
    assert_eq!(resolution(360, 640), "360p");
    assert_eq!(resolution(3840, 2160), "4K");
    assert_eq!(codec("h264"), "H.264");
    assert_eq!(codec("pcm_s16le"), "PCM");
    assert_eq!(codec("theora"), "THEORA");
    assert_eq!(frame_rate(Rational::new(30_000, 1001)).as_deref(), Some("29.97"));
    assert_eq!(frame_rate(Rational::new(24, 1)).as_deref(), Some("24"));
    assert_eq!(frame_rate(Rational::default()), None);
    let v = VideoStream {
        index: 0,
        codec: "av1".into(),
        width: 1280,
        height: 720,
        sample_aspect: Rational::new(1, 1),
        rotation: 0,
        mirrored: false,
        frame_rate: Rational::new(24, 1),
        bit_depth: 8,
        colour: Colour::default(),
        hdr: false,
        decodable: true,
        default: true,
        language: String::new(),
        title: String::new(),
    };
    assert_eq!(picture(&v), "1280 × 720 · AV1 · 24 fps");
    let a = AudioStream {
        index: 1,
        codec: "flac".into(),
        rate: 44_100,
        channels: 2,
        decodable: true,
        default: true,
        language: String::new(),
        title: String::new(),
    };
    assert_eq!(sound(&a), "FLAC · 44.1 kHz · stereo");
}
