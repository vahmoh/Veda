// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videogen::flac`.

use super::decode::decode;
use super::*;

impl Flac {
    /// The whole stream as a `.flac` file.
    fn file(&self) -> Vec<u8> {
        let mut out = self.header();
        for f in &self.frames {
            out.extend_from_slice(f);
        }
        out
    }
}

/// A deterministic noise source.
fn noise(seed: u32) -> impl FnMut() -> i32 {
    let mut s = seed | 1;
    move || {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        s as i32
    }
}

fn round_trip(pcm: &[i16], channels: usize, rate: u32) -> Flac {
    let flac = encode(pcm, channels, rate);
    let d = decode(&flac.file()).unwrap();
    assert_eq!((d.rate, d.channels, d.bits), (rate, channels, 16));
    assert_eq!((d.min_block, d.max_block), (4096, 4096));
    assert_eq!(d.total as usize, pcm.len() / channels);
    assert!(d.pcm == pcm, "the samples come back");
    assert_eq!(d.md5, <[u8; 16]>::from(Md5::digest(pcm.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>())));
    let sizes: Vec<u32> = flac.frames.iter().map(|f| f.len() as u32).collect();
    assert_eq!(d.min_frame, sizes.iter().copied().min().unwrap_or(0));
    assert_eq!(d.max_frame, sizes.iter().copied().max().unwrap_or(0));
    flac
}

fn size(flac: &Flac) -> usize {
    flac.frames.iter().map(|f| f.len()).sum()
}

#[test]
fn crcs_match_their_check_values() {
    assert_eq!(crc8(b"123456789"), 0xF4);
    assert_eq!(crc16(b"123456789"), 0xFEE8);
}

#[test]
fn frame_numbers_are_coded_like_utf8() {
    assert_eq!(utf8_number(0), [0]);
    assert_eq!(utf8_number(0x7F), [0x7F]);
    assert_eq!(utf8_number(0x80), [0xC2, 0x80]);
    assert_eq!(utf8_number(0x7FF), [0xDF, 0xBF]);
    assert_eq!(utf8_number(0x800), [0xE0, 0xA0, 0x80]);
    assert_eq!(utf8_number(0x10000), [0xF0, 0x90, 0x80, 0x80]);
    assert_eq!(utf8_number(0x7FFF_FFFF), [0xFD, 0xBF, 0xBF, 0xBF, 0xBF, 0xBF]);
    assert_eq!(utf8_number(0x8000_0000), [0xFE, 0x82, 0x80, 0x80, 0x80, 0x80, 0x80]);
}

#[test]
fn silence_is_tiny() {
    let pcm = vec![0i16; 2 * 48_000];
    let flac = round_trip(&pcm, 2, 48_000);
    // A constant subframe per channel: a handful of bytes per frame.
    assert!(size(&flac) < 20 * flac.frames.len(), "{}", size(&flac));
}

#[test]
fn noise_comes_back() {
    let mut rnd = noise(7);
    let pcm: Vec<i16> = (0..2 * 10_000).map(|_| rnd() as i16).collect();
    let flac = round_trip(&pcm, 2, 48_000);
    // Full-scale noise cannot be compressed, nor should it grow much.
    assert!(size(&flac) < pcm.len() * 2 + 64 * flac.frames.len());
}

#[test]
fn music_compresses() {
    let mut rnd = noise(3);
    let pcm: Vec<i16> = (0..30_000)
        .flat_map(|i| {
            let t = i as f32 / 48_000.0;
            let tone = |f: f32, p: f32| (std::f32::consts::TAU * f * t + p).sin();
            let l = 9000.0 * tone(220.0, 0.0) + 3000.0 * tone(330.0, 1.0) + 800.0 * tone(1760.0, 0.3);
            let r = 9000.0 * tone(220.0, 0.2) + 2500.0 * tone(440.0, 2.0) + (rnd() % 4) as f32;
            [l as i16, r as i16]
        })
        .collect();
    let flac = round_trip(&pcm, 2, 48_000);
    assert!(size(&flac) * 2 < pcm.len() * 2, "{} of {}", size(&flac), pcm.len() * 2);
}

#[test]
fn extremes_and_odd_lengths() {
    for len in [1usize, 2, 5, 15, 16, 17, 255, 256, 257, 4095, 4096, 4097, 3 * 4096 + 100] {
        let pcm: Vec<i16> = (0..2 * len)
            .map(|i| match i % 7 {
                0 => i16::MIN,
                1 | 2 => i16::MAX,
                3 => -1,
                4 => 0,
                _ => (i as i16).wrapping_mul(997),
            })
            .collect();
        round_trip(&pcm, 2, 48_000);
        let mono: Vec<i16> = pcm.iter().step_by(2).copied().collect();
        round_trip(&mono, 1, 44_100);
    }
    // Full-scale square waves: the side channel needs 17 bits.
    let square: Vec<i16> =
        (0..9000).flat_map(|i| if i / 40 % 2 == 0 { [i16::MAX, i16::MIN] } else { [i16::MIN, i16::MAX] }).collect();
    round_trip(&square, 2, 48_000);
}

#[test]
fn every_stereo_coding_round_trips() {
    let mut rnd = noise(11);
    let l: Vec<i32> = (0..4096).map(|i| ((i as f32 * 0.05).sin() * 20_000.0) as i32 + rnd() % 64).collect();
    let r: Vec<i32> = l.iter().map(|v| (-v / 2 + rnd() % 300).clamp(-32_768, 32_767)).collect();
    for mode in [Stereo::LeftRight, Stereo::LeftSide, Stereo::SideRight, Stereo::MidSide] {
        let flac = Flac {
            rate: 48_000,
            channels: 2,
            streaminfo: encode(&[0, 0], 2, 48_000).streaminfo,
            frames: vec![encode_frame(0, &[l.clone(), r.clone()], 48_000, Some(mode))],
        };
        let d = decode(&flac.file()).unwrap();
        assert_eq!(d.assignments, [mode as u32]);
        let pcm: Vec<i16> = l.iter().zip(&r).flat_map(|(&a, &b)| [a as i16, b as i16]).collect();
        assert!(d.pcm == pcm, "{mode:?}");
    }
}

#[test]
fn similar_channels_use_a_side_channel() {
    let pcm: Vec<i16> = (0..4096)
        .flat_map(|i| {
            let v = ((i as f32 * 0.031).sin() * 12_000.0 + (i as f32 * 0.4).sin() * 3_000.0) as i16;
            [v, v.saturating_add((i % 3) as i16)]
        })
        .collect();
    let d = decode(&encode(&pcm, 2, 48_000).file()).unwrap();
    assert_ne!(d.assignments[0], Stereo::LeftRight as u32);
}

#[test]
fn damage_is_detected() {
    let pcm: Vec<i16> = (0..2 * 5000).map(|i| ((i as f32 * 0.01).sin() * 5000.0) as i16).collect();
    let file = encode(&pcm, 2, 48_000).file();
    let header = 4 + 4 + 34;
    for at in [header + 3, header + 40, file.len() - 1] {
        let mut bad = file.clone();
        bad[at] ^= 0x10;
        assert!(decode(&bad).is_err(), "a flipped bit at {at}");
    }
}

#[test]
fn the_header_is_matroskas_codec_private() {
    let flac = encode(&vec![0i16; 2 * 100], 2, 48_000);
    let h = flac.header();
    assert_eq!(&h[..8], b"fLaC\x80\0\0\x22");
    assert_eq!(h.len(), 42);
    // 48 kHz, 2 channels, 16 bits: 0x0BB80 << 12 | 1 << 9 | 15 << 4 | 0.
    assert_eq!(&h[18..21], [0x0B, 0xB8, 0x02]);
    assert_eq!(h[21], 0xF0);
}
