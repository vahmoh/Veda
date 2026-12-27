// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::vad`.

use super::*;
use crate::testsig::*;
use alloc::format;
use alloc::string::String;
use std::println;

/// Runs the detector in 10 ms frames; returns the verdict and the
/// utterance state per frame.
fn run(vad: &mut Vad, x: &[f32]) -> (Vec<bool>, Vec<bool>) {
    let pcm = to_i16(x);
    let (mut frames, mut speaking) = (Vec::new(), Vec::new());
    for f in pcm.chunks(vad.rate() as usize / 100) {
        frames.push(vad.process(f).is_speech());
        speaking.push(vad.speaking());
    }
    (frames, speaking)
}

/// Per 10 ms frame: is the frame mostly inside an utterance?
fn truth(active: &[bool], rate: u32) -> Vec<bool> {
    active.chunks(rate as usize / 100).map(|c| 2 * c.iter().filter(|&&a| a).count() > c.len()).collect()
}

fn mix(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x + y).collect()
}

/// Isolated clicks every 0.7 s: a full-scale sample, or a short ringing
/// burst.
fn add_clicks(x: &mut [f32]) {
    let mut i = 3000;
    while i + 64 < x.len() {
        if (i / 11_200) % 2 == 0 {
            x[i] = 0.9;
        } else {
            for j in 0..48 {
                x[i + j] += 0.6 * (-(j as f32) / 8.0).exp() * if j % 2 == 0 { 1.0 } else { -1.0 };
            }
        }
        i += 11_200;
    }
}

#[derive(Debug, Clone, Copy)]
enum Noise {
    White,
    Pink,
    Fan,
}

#[test]
fn detects_speech_in_noise_at_10_db_snr() {
    let rate = 16_000;
    let seconds = 30.0;
    let n = (seconds * rate as f32) as usize;
    let cases: Vec<(Noise, u64)> =
        [Noise::White, Noise::Pink, Noise::Fan].into_iter().flat_map(|k| seeds(0).map(move |s| (k, s))).collect();
    for_cases("VAD, speech in noise at 10 dB SNR (noise, seed)", &cases, |&(kind, seed)| {
        // Speech at -20 dBFS (over the utterances), noise 10 dB below.
        let level = 0.1 / 10f32.sqrt();
        let noise = match kind {
            Noise::White => white(n, level, seed + 1),
            Noise::Pink => pink(n, level, seed + 2),
            Noise::Fan => fan(rate, n, level, seed + 3),
        };
        let (mut right, mut total, mut missed, mut false_alarms) = (0usize, 0usize, 0usize, 0usize);
        for (voice, s) in [(MALE, seed + 10), (FEMALE, seed + 11)] {
            let talk = speech(rate, seconds, voice, CONVERSATION, s);
            let mut vad = Vad::new(rate);
            let (frames, _) = run(&mut vad, &mix(&talk.samples, &noise));
            let want = truth(&talk.active, rate);
            for (&got, &want) in frames.iter().zip(&want) {
                right += usize::from(got == want);
                missed += usize::from(want && !got);
                false_alarms += usize::from(got && !want);
                total += 1;
            }
        }
        let accuracy = right as f32 / total as f32;
        let line = format!(
            "{:.1} % of frames right ({:.1} % missed speech, {:.1} % false alarms)",
            100.0 * accuracy,
            100.0 * missed as f32 / total as f32,
            100.0 * false_alarms as f32 / total as f32
        );
        let mut t = Targets::new();
        t.check(accuracy >= 0.95, || format!("accuracy {:.1} %", 100.0 * accuracy));
        (line, t.0)
    });
}

#[test]
fn steady_noise_and_clicks_are_not_speech() {
    let rate = 16_000;
    let n = 10 * rate as usize;
    let cases: Vec<(Noise, u64)> =
        [Noise::White, Noise::Pink, Noise::Fan].into_iter().flat_map(|k| seeds(0).map(move |s| (k, s))).collect();
    for_cases("VAD, steady noise with clicks (noise, seed)", &cases, |&(kind, seed)| {
        let mut noise = match kind {
            Noise::White => white(n, 0.03, seed + 4),
            Noise::Pink => pink(n, 0.03, seed + 5),
            Noise::Fan => fan(rate, n, 0.05, seed + 6),
        };
        add_clicks(&mut noise);
        let mut vad = Vad::new(rate);
        let (frames, speaking) = run(&mut vad, &noise);
        let alarms = frames.iter().filter(|&&f| f).count();
        let utterance = speaking.iter().filter(|&&s| s).count();
        let line = format!("{alarms} of {} frames called speech, speaking {utterance} frames", frames.len());
        let mut t = Targets::new();
        t.check(utterance == 0, || "false utterance".into());
        t.check(alarms * 50 < frames.len(), || format!("{alarms} speech frames"));
        (line, t.0)
    });
}

#[test]
fn a_fan_switching_on_becomes_the_floor() {
    let rate = 16_000;
    let n = 12 * rate as usize;
    let cases: Vec<u64> = seeds(7).collect();
    for_cases("VAD, fan switching on at 3 s (seed)", &cases, |&seed| {
        let mut x = white(n, 0.0005, seed);
        let fan = fan(rate, n, 0.05, seed + 1);
        let on = 3 * rate as usize;
        for (v, f) in x[on..].iter_mut().zip(&fan[on..]) {
            *v += f;
        }
        // And someone talks at 8 s.
        let pacing = Pacing { lead_in: 0.2, syllables: (6, 6), pause: (5.0, 5.0) };
        let talk = speech(rate, 4.0, MALE, pacing, seed + 2);
        for (v, s) in x[8 * rate as usize..].iter_mut().zip(&talk.samples) {
            *v += s * 2.0;
        }
        let mut vad = Vad::new(rate);
        let (_, speaking) = run(&mut vad, &x);
        let first = speaking.iter().position(|&s| s);
        let last_false = speaking[..800].iter().rposition(|&s| s);
        let line = format!("utterance frames before 8 s end at {last_false:?}, first at {first:?}");
        let mut t = Targets::new();
        // The fan may look like speech for a moment, but not for long.
        t.check(last_false.is_none_or(|f| f < 300 + 200), || format!("fan heard as speech until frame {last_false:?}"));
        t.check(speaking[820..1000].iter().any(|&s| s), || "speech after the fan not heard".into());
        (line, t.0)
    });
}

/// A steady vowel: harmonics of 150 Hz with a falling spectrum.
fn vowel(rate: u32, seconds: f32) -> Vec<f32> {
    let n = (seconds * rate as f32) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / rate as f32;
            let pitch = 150.0 * (1.0 + 0.03 * (core::f32::consts::TAU * 5.0 * t).sin());
            (1..20).map(|h| (core::f32::consts::TAU * pitch * h as f32 * t).sin() * 0.06 / h as f32).sum::<f32>()
        })
        .collect()
}

#[test]
fn hysteresis_follows_the_timing() {
    let rate = 16_000;
    let cases: Vec<u64> = seeds(12).collect();
    for_cases("VAD timing (seed)", &cases, |&seed| {
        let mut x = white(4 * rate as usize, 0.001, seed);
        let place = |x: &mut [f32], at: f32, sound: &[f32]| {
            let a = (at * rate as f32) as usize;
            for (v, s) in x[a..].iter_mut().zip(sound) {
                *v += s;
            }
        };
        // A 60 ms blip (too short), then one second of voice with a 300 ms
        // pause in the middle.
        place(&mut x, 0.5, &vowel(rate, 0.06));
        place(&mut x, 1.0, &vowel(rate, 0.35));
        place(&mut x, 1.65, &vowel(rate, 0.35));
        let mut vad = Vad::new(rate);
        let (frames, speaking) = run(&mut vad, &x);
        let on = speaking.iter().position(|&s| s);
        let off = on.and_then(|on| speaking[on..].iter().position(|&s| !s).map(|o| on + o));
        let last_voice = frames.iter().rposition(|&f| f);
        // Shorter timing ends sooner.
        let mut quick = Vad::new(rate);
        quick.set_timing(50, 200);
        let (_, quick_speaking) = run(&mut quick, &x);
        let quick_on = quick_speaking.iter().position(|&s| s);
        let line = format!(
            "utterance from frame {on:?} to {off:?} (voice 100..200, verdicts end at {last_voice:?}); with \
             quicker timing from {quick_on:?}"
        );
        let mut t = Targets::new();
        t.check(on.is_some_and(|f| (108..=115).contains(&f)), || format!("start at frame {on:?}"));
        t.check(off.is_some_and(|f| (260..=275).contains(&f)), || format!("end at frame {off:?}"));
        t.check(speaking[..100].iter().all(|&s| !s), || "the blip started an utterance".into());
        t.check(quick_on.is_some_and(|f| (50..=60).contains(&f)), || {
            format!("the blip did not start a quick utterance: {quick_on:?}")
        });
        (line, t.0)
    });
}

#[test]
fn sensitivity_and_odd_input() {
    let rate = 16_000;
    let n = 10 * rate as usize;
    let cases: Vec<u64> = seeds(13).collect();
    for_cases("VAD sensitivity and other rates (seed)", &cases, |&seed| {
        let talk = speech(rate, 10.0, FEMALE, CONVERSATION, seed);
        // Quiet speech: 3 dB SNR.
        let x = mix(&talk.samples, &white(n, 0.07, seed + 1));
        let count = |s: f32| {
            let mut vad = Vad::new(rate);
            vad.set_sensitivity(s);
            run(&mut vad, &x).0.iter().filter(|&&f| f).count()
        };
        let (low, mid, high) = (count(0.1), count(0.5), count(0.9));
        let mut t = Targets::new();
        t.check(low < mid && mid < high, || format!("speech frames {low} / {mid} / {high}"));
        let mut rates = String::new();
        for r in [8_000u32, 48_000] {
            let talk = speech(r, 4.0, MALE, CONVERSATION, seed + 2);
            let mut vad = Vad::new(r);
            let (frames, _) = run(&mut vad, &mix(&talk.samples, &white(talk.samples.len(), 0.003, seed + 3)));
            let want = truth(&talk.active, r);
            let right = frames.iter().zip(&want).filter(|(a, b)| a == b).count();
            t.check(right as f32 > 0.9 * want.len() as f32, || format!("{r} Hz: {right} of {}", want.len()));
            rates += &format!(", {r} Hz {:.1} % right", 100.0 * right as f32 / want.len() as f32);
        }
        (format!("at 3 dB SNR: speech frames {low} / {mid} / {high} at sensitivity 0.1 / 0.5 / 0.9{rates}"), t.0)
    });
    // Silence, DC, odd and empty frames.
    let mut vad = Vad::new(16_000);
    for len in [0usize, 1, 7, 160, 333, 4096] {
        assert_eq!(vad.process(&vec![0i16; len]), VadState::Silence);
    }
    let dc = vec![12_000i16; 32_000];
    for f in dc.chunks(320) {
        vad.process(f);
    }
    assert!(!vad.speaking() && !vad.state().is_speech());
    assert!(vad.probability().is_finite() && vad.noise_db().is_finite() && vad.snr_db().is_finite());
}

/// Processing time per second of audio on the host, with the level
/// meter's for comparison. Run with
/// `cargo test --release -p audio vad::tests::bench -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_cpu_time() {
    for rate in [16_000u32, 48_000] {
        let talk = speech(rate, 10.0, MALE, CONVERSATION, 17);
        let pcm = to_i16(&mix(&talk.samples, &white(talk.samples.len(), 0.01, 18)));
        let frame = rate as usize / 100;
        let mut vad = Vad::new(rate);
        let start = std::time::Instant::now();
        for f in pcm.chunks(frame) {
            core::hint::black_box(vad.process(f));
        }
        let t_vad = start.elapsed().as_secs_f64() / 10.0;
        let mut meter = crate::level::LevelMeter::new(rate);
        let start = std::time::Instant::now();
        for f in pcm.chunks(frame) {
            core::hint::black_box(meter.process(f));
        }
        let t_meter = start.elapsed().as_secs_f64() / 10.0;
        println!("{rate} Hz: VAD {:.3} ms, level meter {:.4} ms per second of audio", t_vad * 1000.0, t_meter * 1000.0);
    }
}
