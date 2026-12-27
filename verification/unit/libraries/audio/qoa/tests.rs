// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::qoa`.

use super::*;
use alloc::vec;
use num_traits::Float;
use rand::{Rng, RngExt, SeedableRng};
use rand_pcg::Pcg32;

/// Decodes a whole file into interleaved samples (the tests' way to look at
/// what was encoded; players stream frames through [`QoaIndex`]).
fn decode(data: &[u8]) -> Result<(QoaInfo, Vec<i16>), AudioError> {
    let f = QoaFile::open(data)?;
    let info = f.info();
    let mut out = alloc::vec![0i16; info.frames as usize * info.channels];
    let mut frame = alloc::vec![0i16; FRAME_LEN * info.channels];
    for i in 0..f.frame_count() {
        let n = f.decode_frame(i, &mut frame)?;
        let start = f.frame_start(i) as usize * info.channels;
        out[start..start + n * info.channels].copy_from_slice(&frame[..n * info.channels]);
    }
    Ok((info, out))
}

fn music_like(frames: usize, channels: usize) -> Vec<i16> {
    let mut v = Vec::with_capacity(frames * channels);
    let mut rng = Pcg32::seed_from_u64(3);
    for i in 0..frames {
        let t = i as f32 / 44_100.0;
        for c in 0..channels {
            let s = 0.4 * Float::sin(t * 220.0 * core::f32::consts::TAU + c as f32)
                + 0.2 * Float::sin(t * 1234.5 * core::f32::consts::TAU)
                + 0.05 * (rng.random::<f32>() - 0.5);
            v.push(crate::mix::f32_to_i16(s));
        }
    }
    v
}

fn snr_db(a: &[i16], b: &[i16]) -> f64 {
    let (mut sig, mut noise) = (0f64, 0f64);
    for (&x, &y) in a.iter().zip(b) {
        sig += (x as f64) * (x as f64);
        noise += ((x - y) as f64) * ((x - y) as f64);
    }
    10.0 * (sig / noise.max(1.0)).log10()
}

#[test]
fn tables_match_the_reference() {
    assert_eq!(RECIPROCALS, [65536, 9363, 3121, 1457, 781, 475, 311, 216, 156, 117, 90, 71, 57, 47, 39, 32]);
    assert_eq!(DEQUANT[0], [1, -1, 3, -3, 5, -5, 7, -7]);
    assert_eq!(DEQUANT[2], [16, -16, 53, -53, 95, -95, 147, -147]);
    assert_eq!(DEQUANT[15], [1536, -1536, 5120, -5120, 9216, -9216, 14336, -14336]);
}

#[test]
fn roundtrip_quality_and_layout() {
    for channels in [1usize, 2] {
        // Not a multiple of the frame or slice length.
        let frames = FRAME_LEN * 2 + 1234;
        let input = music_like(frames, channels);
        let file = encode(&input, channels, 44_100).unwrap();
        let expected = 8 + 2 * frame_size(channels, 256) + frame_size(channels, 1234usize.div_ceil(20));
        assert_eq!(file.len(), expected);
        let (info, output) = decode(&file).unwrap();
        assert_eq!(info, QoaInfo { channels, rate: 44_100, frames: frames as u64 });
        assert_eq!(output.len(), input.len());
        let snr = snr_db(&input, &output);
        assert!(snr > 30.0, "SNR {snr:.1} dB");
    }
}

#[test]
fn frames_decode_independently() {
    let input = music_like(FRAME_LEN * 3, 2);
    let file = encode(&input, 2, 48_000).unwrap();
    let (_, all) = decode(&file).unwrap();
    let q = QoaFile::open(&file).unwrap();
    assert_eq!(q.frame_count(), 3);
    assert_eq!(q.frame_of(FRAME_LEN as u64 + 7), Some(1));
    assert_eq!(q.frame_of(FRAME_LEN as u64 * 3), None);
    let mut buf = vec![0i16; FRAME_LEN * 2];
    assert_eq!(q.decode_frame(2, &mut buf).unwrap(), FRAME_LEN);
    assert_eq!(&buf[..], &all[FRAME_LEN * 4..]);
}

#[test]
fn trailing_tags_are_ignored() {
    let input = music_like(3000, 2);
    let mut file = encode(&input, 2, 44_100).unwrap();
    let clean = decode(&file).unwrap().1;
    let tags = crate::tags::Tags { title: "x".into(), ..Default::default() };
    file.extend(tags.encode_trailer());
    let q = QoaFile::open(&file).unwrap();
    assert_eq!(crate::tags::Tags::from_trailer(q.trailing_bytes()).unwrap().title, "x");
    assert_eq!(decode(&file).unwrap().1, clean);
}

#[test]
fn rejects_corrupt_files_without_panicking() {
    let input = music_like(6000, 2);
    let file = encode(&input, 2, 44_100).unwrap();
    assert!(QoaFile::open(&file[..20]).is_err());
    assert!(QoaFile::open(b"qoaf").is_err());
    let mut rng = Pcg32::seed_from_u64(9);
    for _ in 0..200 {
        let mut bad = file.clone();
        for _ in 0..8 {
            let i = rng.random_range(0..bad.len());
            bad[i] = rng.next_u32() as u8;
        }
        if let Ok(q) = QoaFile::open(&bad) {
            let mut buf = vec![0i16; FRAME_LEN * 8];
            for i in 0..q.frame_count() {
                let _ = q.decode_frame(i, &mut buf);
            }
        }
    }
}
