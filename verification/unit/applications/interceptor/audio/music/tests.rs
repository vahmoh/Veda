// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::audio::music`.

use super::*;
use alloc::vec;

/// A stereo WAV file of `periods` periods of a sine `period` frames
/// long, at 44.1 kHz.
fn tone(period: usize, periods: usize) -> Vec<u8> {
    let pcm: Vec<i16> = (0..period * periods)
        .flat_map(|i| {
            let v = (libm::sinf(i as f32 / period as f32 * core::f32::consts::TAU) * 12_000.0) as i16;
            [v, v]
        })
        .collect();
    audio::wav::write(&pcm, 2, 44_100, &audio::Tags::default())
}

/// The largest step between neighbouring samples of the left channel.
fn largest_step(pcm: &[i16]) -> i32 {
    let frames = pcm.as_chunks::<2>().0;
    frames.iter().zip(&frames[1..]).map(|(a, b)| (b[0] as i32 - a[0] as i32).abs()).max().unwrap_or(0)
}

#[test]
fn tunes_loop_seamlessly_and_layer() {
    let mut m = Music::new();
    // Two stems of 1000 frames: 10 periods of one tone, 20 of another.
    let tune = m.add(vec![tone(100, 10), tone(50, 20)]).unwrap();
    assert_eq!(m.rate(), 44_100);
    m.play(Some(tune));
    let mut out = vec![0i16; 2 * 4410];
    // Fading in, then the first stem alone, looping round every 1000
    // frames without a step larger than the tone's own.
    for _ in 0..20 {
        m.render(&mut out);
    }
    let alone = largest_step(&out);
    let peak = out.iter().map(|v| v.unsigned_abs()).max().unwrap();
    assert!(peak > 9000 && alone < 900, "peak {peak}, step {alone}");
    // The second stem joins with the intensity.
    m.set_intensity(1.0);
    for _ in 0..30 {
        m.render(&mut out);
    }
    let both = out.iter().map(|v| v.unsigned_abs()).max().unwrap();
    assert!(both > peak + 4000, "{both} with both stems, {peak} with one");
    // Silence fades out to nothing.
    m.play(None);
    for _ in 0..30 {
        m.render(&mut out);
    }
    assert!(out.iter().all(|&v| v == 0));
}
