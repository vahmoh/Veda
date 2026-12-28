// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::wav`.

use super::*;
use alloc::vec;

fn header(tag: u16, channels: u16, rate: u32, bits: u16, data: &[u8]) -> Vec<u8> {
    let ba = channels * bits.div_ceil(8);
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&tag.to_le_bytes());
    fmt.extend_from_slice(&channels.to_le_bytes());
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&(rate * ba as u32).to_le_bytes());
    fmt.extend_from_slice(&ba.to_le_bytes());
    fmt.extend_from_slice(&bits.to_le_bytes());
    let mut body = b"WAVE".to_vec();
    push_chunk(&mut body, b"fmt ", &fmt);
    push_chunk(&mut body, b"data", data);
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

#[test]
fn roundtrip_16bit_with_tags() {
    let samples: Vec<i16> = (0..200).map(|i| (i * 100 - 10_000) as i16).collect();
    let tags = Tags { title: "Test".into(), artist: "Me".into(), album: "LP".into(), year: 1999, ..Default::default() };
    let file = write(&samples, 2, 44_100, &tags);
    let info = WavInfo::parse(&file).unwrap();
    assert_eq!((info.rate, info.channels, info.frames), (44_100, 2, 100));
    assert_eq!(info.tags.title, "Test");
    assert_eq!(info.tags.album, "LP");
    assert_eq!(info.tags.year, 1999);
    let mut out = vec![0i16; 400];
    assert_eq!(read_stereo(&info, &file, 0, &mut out), 100);
    assert_eq!(&out[..200], &samples[..]);
    assert_eq!(read_stereo(&info, &file, 99, &mut out), 1);
    assert_eq!(read_stereo(&info, &file, 100, &mut out), 0);
}

#[test]
fn decodes_all_sample_formats() {
    // One mono frame at half scale in every format.
    let cases: [(u16, u16, Vec<u8>); 6] = [
        (FORMAT_PCM, 8, vec![192]),
        (FORMAT_PCM, 16, 16384i16.to_le_bytes().to_vec()),
        (FORMAT_PCM, 24, vec![0, 0, 64]),
        (FORMAT_PCM, 32, (1i32 << 30).to_le_bytes().to_vec()),
        (FORMAT_FLOAT, 32, 0.5f32.to_le_bytes().to_vec()),
        (FORMAT_FLOAT, 64, 0.5f64.to_le_bytes().to_vec()),
    ];
    for (tag, bits, data) in cases {
        let file = header(tag, 1, 8000, bits, &data);
        let info = WavInfo::parse(&file).unwrap();
        let mut out = [0i16; 2];
        assert_eq!(read_stereo(&info, &file, 0, &mut out), 1, "bits {bits}");
        assert!((out[0] as i32 - 16384).abs() <= 1, "bits {bits}: {}", out[0]);
        assert_eq!(out[0], out[1]);
    }
}

#[test]
fn downmixes_surround() {
    let mut data = Vec::new();
    for v in [1000i16, -1000, 2000, 0, 0, 0] {
        data.extend_from_slice(&v.to_le_bytes());
    }
    let file = header(FORMAT_PCM, 6, 48_000, 16, &data);
    let info = WavInfo::parse(&file).unwrap();
    let mut out = [0i16; 2];
    assert_eq!(read_stereo(&info, &file, 0, &mut out), 1);
    assert!(out[0] > out[1]);
}

#[test]
fn rejects_malformed_files() {
    assert_eq!(WavInfo::parse(b"RIFF"), Err(AudioError::UnknownFormat));
    assert_eq!(WavInfo::parse(b"RIFF\0\0\0\0WAVEjunk"), Err(AudioError::Malformed));
    let bad_rate = header(FORMAT_PCM, 2, 5, 16, &[0; 8]);
    assert_eq!(WavInfo::parse(&bad_rate), Err(AudioError::Unsupported));
    let adpcm = header(2, 2, 8000, 4, &[0; 8]);
    assert_eq!(WavInfo::parse(&adpcm), Err(AudioError::Unsupported));
    // Truncated data is clamped to what exists.
    let mut file = header(FORMAT_PCM, 2, 8000, 16, &[0; 400]);
    file.truncate(file.len() - 101);
    let info = WavInfo::parse(&file).unwrap();
    assert_eq!(info.frames, 74);
    // A huge chunk size must not overflow.
    let mut weird = header(FORMAT_PCM, 1, 8000, 16, &[0; 4]);
    weird.extend_from_slice(b"junk\xff\xff\xff\xff");
    assert!(WavInfo::parse(&weird).is_ok());
}

#[test]
fn prefix_parse_reports_full_duration() {
    let samples = vec![0i16; 48_000 * 2];
    let file = write(&samples, 2, 48_000, &Tags::default());
    let info = WavInfo::parse_prefix(&file[..512], file.len() as u64).unwrap();
    assert_eq!(info.frames, 48_000);
    assert_eq!(info.duration_ms(), 1000);
}
