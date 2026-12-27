// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::resample`.

use super::*;

fn sine(rate: u32, freq: f64, frames: usize, channels: usize) -> Vec<i16> {
    let mut v = Vec::new();
    for i in 0..frames {
        let s = (i as f64 * freq / rate as f64 * core::f64::consts::TAU).sin() * 16000.0;
        for _ in 0..channels {
            v.push(s.round() as i16);
        }
    }
    v
}

/// Fits a sine of known frequency to `x` and returns the residual SNR.
fn sine_snr(x: &[i16], rate: u32, freq: f64, channels: usize) -> f64 {
    let n = x.len() / channels;
    let (mut ss, mut sc) = (0f64, 0f64);
    for i in 0..n {
        let ph = i as f64 * freq / rate as f64 * core::f64::consts::TAU;
        ss += x[i * channels] as f64 * ph.sin();
        sc += x[i * channels] as f64 * ph.cos();
    }
    let (a, b) = (2.0 * ss / n as f64, 2.0 * sc / n as f64);
    let (mut sig, mut noise) = (0f64, 0f64);
    for i in 0..n {
        let ph = i as f64 * freq / rate as f64 * core::f64::consts::TAU;
        let fit = a * ph.sin() + b * ph.cos();
        sig += fit * fit;
        noise += (x[i * channels] as f64 - fit).powi(2);
    }
    10.0 * (sig / noise.max(1e-9)).log10()
}

#[test]
fn converts_44k_to_48k_cleanly() {
    let input = sine(44_100, 1000.0, 44_100, 2);
    let out = Resampler::process_all(44_100, 48_000, 2, &input);
    assert!((out.len() as i64 / 2 - 48_000).abs() <= 2, "{}", out.len());
    // Skip the edges (filter ramps).
    let mid = &out[2000..out.len() - 2000];
    let snr = sine_snr(mid, 48_000, 1000.0, 2);
    assert!(snr > 70.0, "SNR {snr:.1} dB");
    // Both channels identical.
    assert!(mid.chunks(2).all(|f| f[0] == f[1]));
}

#[test]
fn high_frequencies_survive_and_images_are_removed() {
    let input = sine(44_100, 15_000.0, 22_050, 1);
    let out = Resampler::process_all(44_100, 48_000, 1, &input);
    let snr = sine_snr(&out[1000..out.len() - 1000], 48_000, 15_000.0, 1);
    assert!(snr > 50.0, "SNR {snr:.1} dB");
}

#[test]
fn downsampling_and_odd_ratios() {
    for (a, b) in [(96_000u32, 48_000u32), (22_050, 48_000), (8_000, 48_000), (44_100, 47_999), (48_000, 44_100)] {
        let input = sine(a, 440.0, a as usize / 2, 1);
        let out = Resampler::process_all(a, b, 1, &input);
        let expect = b as usize / 2;
        assert!((out.len() as i64 - expect as i64).abs() <= 3, "{a}->{b}: {}", out.len());
        let snr = sine_snr(&out[500..out.len() - 500], b, 440.0, 1);
        assert!(snr > 60.0, "{a}->{b}: SNR {snr:.1} dB");
    }
}

#[test]
fn streaming_matches_one_shot() {
    let input = sine(44_100, 3000.0, 10_000, 2);
    let mut r = Resampler::new(44_100, 48_000, 2);
    let mut streamed = Vec::new();
    let mut pos = 0;
    let mut chunk = 1;
    while pos < input.len() / 2 {
        // Ask for a varying number of output frames, provide just enough input.
        let want = 1 + chunk % 300;
        chunk += 37;
        let full = r.input_needed(want);
        let need = full.min(input.len() / 2 - pos);
        r.push(&input[pos * 2..(pos + need) * 2]);
        pos += need;
        let mut out = vec![0i16; want * 2];
        let n = r.pull(&mut out);
        if need == full {
            assert_eq!(n, want);
        }
        streamed.extend_from_slice(&out[..n * 2]);
    }
    let mut r2 = Resampler::new(44_100, 48_000, 2);
    r2.push(&input);
    let mut whole = vec![0i16; streamed.len()];
    let n = r2.pull(&mut whole);
    assert_eq!(n * 2, streamed.len());
    assert_eq!(whole, streamed);
}

#[test]
fn input_needed_is_exact() {
    let mut r = Resampler::new(44_100, 48_000, 1);
    for want in [1usize, 2, 7, 160, 1000] {
        let need = r.input_needed(want);
        r.push(&vec![100i16; need]);
        let mut out = vec![0i16; want];
        assert_eq!(r.pull(&mut out), want);
        assert_eq!(r.input_needed(0), 0);
    }
}

#[test]
fn every_channel_count_filters_alike() {
    // The mono, stereo and general paths compute the same sums.
    let mono = sine(16_000, 440.0, 4_000, 1);
    let three: Vec<i16> = mono.iter().flat_map(|&s| [s, s / 2, -s]).collect();
    let one = Resampler::process_all(16_000, 48_000, 1, &mono);
    let many = Resampler::process_all(16_000, 48_000, 3, &three);
    assert_eq!(many.len(), one.len() * 3);
    assert!(many.chunks(3).zip(&one).all(|(f, &s)| f[0] == s));
    let mut r = Resampler::new(48_000, 16_000, 1);
    r.push(&mono);
    r.push_silence(r.delay_frames());
    assert_eq!(r.buffered(), mono.len() + r.delay_frames());
}

#[test]
fn passthrough() {
    let mut r = Resampler::new(48_000, 48_000, 2);
    assert!(r.is_passthrough());
    assert_eq!(r.input_needed(10), 10);
    r.push(&[1, 2, 3, 4]);
    let mut out = [0i16; 8];
    assert_eq!(r.pull(&mut out), 2);
    assert_eq!(&out[..4], &[1, 2, 3, 4]);
}
