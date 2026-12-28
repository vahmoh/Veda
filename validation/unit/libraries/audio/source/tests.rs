// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::source`.

use super::*;

fn tone(frames: usize, channels: usize) -> Vec<i16> {
    (0..frames * channels).map(|i| ((i / channels) as i32 * 37 % 20_000 - 10_000) as i16).collect()
}

#[test]
fn wav_and_qoa_sources_agree_on_length_and_seek() {
    let pcm = tone(12_345, 2);
    let tags = Tags { title: "T".into(), artist: "A".into(), ..Default::default() };
    let wav_file = wav::write(&pcm, 2, 44_100, &tags);
    let mut qoa_file = qoa::encode(&pcm, 2, 44_100).unwrap();
    qoa_file.extend(tags.encode_trailer());
    for file in [&wav_file, &qoa_file] {
        let mut s = Source::open(file.as_slice()).unwrap();
        assert_eq!(s.frames(), 12_345);
        assert_eq!(s.rate(), 44_100);
        assert_eq!(s.tags().title, "T");
        assert_eq!(s.tags().duration_ms, 279);
        let mut out = vec![0i16; 1000 * 2];
        let mut total = 0;
        loop {
            let n = s.read(&mut out);
            if n == 0 {
                break;
            }
            total += n;
        }
        assert_eq!(total, 12_345);
        assert!(s.at_end());
        s.seek(12_000);
        assert_eq!(s.read(&mut out), 345);
        s.seek(0);
        assert_eq!(s.read(&mut out), 1000);
    }
    // Seeking reproduces the same samples.
    let mut s = Source::open(qoa_file.as_slice()).unwrap();
    let mut all = vec![0i16; 12_345 * 2];
    assert_eq!(s.read(&mut all), 12_345);
    s.seek(5_555);
    let mut part = vec![0i16; 100 * 2];
    assert_eq!(s.read(&mut part), 100);
    assert_eq!(&part[..], &all[5_555 * 2..5_655 * 2]);
}

#[test]
fn surround_is_downmixed_in_both_formats() {
    // Six channels, sound in the centre only: both sides hear it, alike,
    // in a WAV file and in a QOA one.
    let frames = 2_000;
    let pcm: Vec<i16> = (0..frames).flat_map(|i| [0, 0, ((i % 50) as i16 - 25) * 400, 0, 0, 0]).collect();
    let wav_file = wav::write(&pcm, 6, 48_000, &Tags::default());
    let qoa_file = qoa::encode(&pcm, 6, 48_000).unwrap();
    for file in [&wav_file, &qoa_file] {
        let mut s = Source::open(file.as_slice()).unwrap();
        let mut out = vec![0i16; frames * 2];
        assert_eq!(s.read(&mut out), frames);
        assert!(out.chunks(2).all(|f| f[0] == f[1]), "{:?}", s.format());
        assert!(out.iter().any(|&x| x.abs() > 2_000), "{:?}", s.format());
    }
}

#[test]
fn mono_is_duplicated() {
    let pcm = tone(100, 1);
    let file = wav::write(&pcm, 1, 22_050, &Tags::default());
    let mut s = Source::open(file).unwrap();
    let mut out = vec![0i16; 200];
    assert_eq!(s.read(&mut out), 100);
    assert!(out.chunks(2).zip(&pcm).all(|(f, &p)| f[0] == p && f[1] == p));
}

#[test]
fn probe_reads_head_and_tail_only() {
    let pcm = tone(50_000, 2);
    let tags = Tags { title: "Song".into(), album: "LP".into(), ..Default::default() };
    let mut q = qoa::encode(&pcm, 2, 48_000).unwrap();
    q.extend(tags.encode_trailer());
    let p = probe(&q[..4096], &q[q.len() - 4096..], q.len() as u64).unwrap();
    assert_eq!((p.format, p.rate, p.frames), (Format::Qoa, 48_000, 50_000));
    assert_eq!(p.tags.title, "Song");
    assert_eq!(p.tags.duration_ms, 1041);
    let w = wav::write(&pcm, 2, 48_000, &tags);
    let p = probe(&w[..4096], &w[w.len() - 4096..], w.len() as u64).unwrap();
    assert_eq!((p.format, p.frames), (Format::Wav, 50_000));
    assert_eq!(p.tags.album, "LP");
    assert_eq!(probe(b"hello", b"", 5), Err(AudioError::UnknownFormat));
}
