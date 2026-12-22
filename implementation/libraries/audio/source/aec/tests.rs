// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The echo canceller's tests: scenes of a room (far-end speech, its echo,
//! the user talking, noise) built from `crate::testsig`, and what the
//! canceller must make of them.

use super::*;
use crate::testsig::*;
use alloc::format;
use core::sync::atomic::{AtomicUsize, Ordering};
use rand::Rng;
use std::println;

/// The sound at the microphone, split by source.
struct Scene {
    rate: u32,
    far: Vec<f32>,
    echo: Vec<f32>,
    near: Vec<f32>,
    noise: Vec<f32>,
}

impl Scene {
    fn capture(&self) -> Vec<i16> {
        let mix: Vec<f32> = (0..self.far.len()).map(|i| self.echo[i] + self.near[i] + self.noise[i]).collect();
        to_i16(&mix)
    }

    fn reference(&self) -> Vec<i16> {
        to_i16(&self.far)
    }

    fn secs(&self, t: f32) -> usize {
        ((t * self.rate as f32) as usize).min(self.far.len())
    }

    fn span(&self, t0: f32, t1: f32) -> core::ops::Range<usize> {
        self.secs(t0)..self.secs(t1)
    }
}

/// A mildly distorting loudspeaker (about -30 dB of harmonics at full
/// voice).
fn speaker(x: &[f32]) -> Vec<f32> {
    x.iter().map(|&v| v + 0.05 * v * v - 0.1 * v * v * v).collect()
}

/// The assistant talking through a loudspeaker into a room: far-end
/// speech, its echo after a bulk delay, background noise at -60 dBFS.
fn far_only(rate: u32, seconds: f32, delay_ms: f32, rt60: f32, seed: u64) -> Scene {
    let far = speech(rate, seconds, FEMALE, MONOLOGUE, seed).samples;
    let h = room(rate, rt60, rt60 * 1.1, seed + 100);
    let mut echo = convolve(&speaker(&far), &h);
    for v in &mut echo {
        *v *= 0.5;
    }
    let echo = delay(&echo, (delay_ms * rate as f32 / 1000.0) as usize);
    let n = far.len();
    Scene { rate, far, echo, near: vec![0.0; n], noise: white(n, 0.001, seed + 200) }
}

/// `far_only` plus the user talking from `t0` to `t1`.
fn double_talk_scene(seconds: f32, t0: f32, t1: f32, near_level: f32, seed: u64) -> Scene {
    let mut scene = far_only(16_000, seconds, 40.0, 0.25, seed);
    let voice = Voice { level: near_level, ..MALE };
    let talk = speech(16_000, t1 - t0, voice, Pacing { lead_in: 0.0, ..CONVERSATION }, seed + 7).samples;
    let start = scene.secs(t0);
    for (n, v) in scene.near[start..].iter_mut().zip(&talk) {
        *n = *v;
    }
    scene
}

/// Far-end speech; at `t_change` the room changes (and with it the echo
/// gain by `gain1`), and the bulk delay changes from `d0` to `d1` ms.
fn path_change_scene(seconds: f32, t_change: f32, d0: f32, d1: f32, gain1: f32, seed: u64) -> Scene {
    let rate = 16_000;
    let far = speech(rate, seconds, FEMALE, MONOLOGUE, seed).samples;
    let n = far.len();
    let loud = speaker(&far);
    let ms = |d: f32| (d * rate as f32 / 1000.0) as usize;
    let e0 = delay(&convolve(&loud, &room(rate, 0.25, 0.27, seed + 100)), ms(d0));
    let e1 = delay(&convolve(&loud, &room(rate, 0.2, 0.22, seed + 300)), ms(d1));
    let cut = (t_change * rate as f32) as usize;
    let echo = (0..n).map(|i| if i < cut { 0.5 * e0[i] } else { 0.5 * gain1 * e1[i] }).collect();
    Scene { rate, far, echo, near: vec![0.0; n], noise: white(n, 0.001, seed + 200) }
}

/// A laptop: its microphone, turned up for a voice across the desk, hears
/// the loudspeakers beside it 18 dB louder than what they play. The echo
/// clips, the loudspeakers distort, and the room is as loud as the voice of
/// a quiet speaker. At the times `lost` a piece of sound is lost (10.7 ms,
/// what a sound card handles at a time), on the way in and on the way out in
/// turn: the echo jumps that much ahead, or back.
fn laptop_scene(seconds: f32, lost: &[f32], seed: u64) -> Scene {
    let rate = 16_000;
    let far = speech(rate, seconds, FEMALE, MONOLOGUE, seed).samples;
    let n = far.len();
    let played: Vec<f32> = far.iter().map(|&v| 8.0 * (3.0 * v).tanh() / 3.0).collect();
    let echo = convolve(&played, &room(rate, 0.2, 0.22, seed + 100));
    let mut late = 1_000;
    let mut moved = vec![0.0; n];
    let mut from = 0;
    for (i, &t) in lost.iter().chain(&[seconds]).enumerate() {
        let to = ((t * rate as f32) as usize).min(n);
        moved[from..to].copy_from_slice(&delay(&echo, late)[from..to]);
        late = if i % 2 == 0 { late - 171 } else { late + 171 };
        from = to;
    }
    Scene { rate, far, echo: moved, near: vec![0.0; n], noise: white(n, 0.03, seed + 200) }
}

/// Runs the canceller in 10 ms frames. Returns the output aligned with
/// the capture, and per frame whether double talk was reported.
fn run(aec: &mut EchoCanceller, capture: &[i16], reference: &[i16]) -> (Vec<f32>, Vec<bool>) {
    let frame = (aec.rate() / 100) as usize;
    let mut out = vec![0i16; capture.len()];
    let mut dt = Vec::new();
    for ((c, r), o) in capture.chunks(frame).zip(reference.chunks(frame)).zip(out.chunks_mut(frame)) {
        aec.process(c, r, o);
        dt.push(aec.double_talk());
    }
    let lat = aec.latency_samples();
    let mut aligned = to_f32(&out[lat.min(out.len())..]);
    aligned.resize(capture.len(), 0.0);
    (aligned, dt)
}

/// A scene processed with the suppressor (`total`, output `out`,
/// double-talk reports `dt`) and without it (`linear`, output `lin`).
struct Runs {
    total: EchoCanceller,
    out: Vec<f32>,
    dt: Vec<bool>,
    linear: EchoCanceller,
    lin: Vec<f32>,
}

fn run_both(scene: &Scene) -> Runs {
    let (cap, refr) = (scene.capture(), scene.reference());
    let mut total = EchoCanceller::new(scene.rate, 250);
    let (out, dt) = run(&mut total, &cap, &refr);
    let mut linear = EchoCanceller::new(scene.rate, 250);
    linear.set_suppression(false);
    let (lin, _) = run(&mut linear, &cap, &refr);
    Runs { total, out, dt, linear, lin }
}

/// Echo reduction (capture power over output power) in dB over [t0, t1).
fn erle(scene: &Scene, out: &[f32], t0: f32, t1: f32) -> f64 {
    let r = scene.span(t0, t1);
    let cap = to_f32(&scene.capture()[r.clone()]);
    db(power(&cap) / power(&out[r]).max(1e-20))
}

/// The first time after `from` from which the echo reduction over each
/// of the next four 0.5 s windows is at least `db` (`None` if never).
fn converged_at(scene: &Scene, out: &[f32], from: f32, db: f64) -> Option<f32> {
    let end = scene.far.len() as f32 / scene.rate as f32;
    let mut t = from;
    while t + 2.0 <= end {
        if (0..4).all(|i| erle(scene, out, t + 0.5 * i as f32, t + 0.5 * (i + 1) as f32) >= db) {
            return Some(t);
        }
        t += 0.1;
    }
    None
}

#[test]
fn cancels_echo_and_finds_the_delay() {
    let cases: Vec<(f32, u64)> =
        [0.0f32, 40.0, 120.0, 300.0].into_iter().flat_map(|d| seeds(1).map(move |s| (d, s))).collect();
    for_cases("far end only (bulk delay ms, seed)", &cases, |&(delay_ms, seed)| {
        let scene = far_only(16_000, 8.0, delay_ms, 0.2, seed);
        let Runs { total, out, linear, lin, .. } = run_both(&scene);
        let (e_total, e_linear) = (erle(&scene, &out, 2.5, 8.0), erle(&scene, &lin, 2.5, 8.0));
        let found = total.echo_delay_ms();
        let line = format!(
            "ERLE 2.5-8 s total {e_total:.1} dB, linear {e_linear:.1} dB (reported {:.1} dB); total >= 20 dB from \
             {:?} s, linear >= 15 dB from {:?} s; delay found {found:?} ms",
            linear.erle_db(),
            converged_at(&scene, &out, 0.0, 20.0),
            converged_at(&scene, &lin, 0.0, 15.0),
        );
        let mut t = Targets::new();
        t.check(e_total >= 20.0, || format!("total ERLE {e_total:.1} dB"));
        let want = if delay_ms < 200.0 { 20.0 } else { 15.0 };
        t.check(e_linear >= want, || format!("linear ERLE {e_linear:.1} dB"));
        t.check(found.is_some_and(|f| (f - delay_ms).abs() <= 5.0), || format!("delay found {found:?} ms"));
        t.check(total.converged() && !total.double_talk(), || "not converged, or double talk reported".into());
        (line, t.0)
    });
}

#[test]
fn double_talk_keeps_the_near_end_and_the_filter() {
    let cases: Vec<(f32, u64)> =
        [0.03f32, 0.06, 0.12].into_iter().flat_map(|l| seeds(3).map(move |s| (l, s))).collect();
    for_cases("double talk (near-end level, seed)", &cases, |&(near_level, seed)| {
        let scene = double_talk_scene(13.0, 5.0, 9.0, near_level, seed);
        let Runs { total, out, dt, linear, lin } = run_both(&scene);
        let talk = scene.span(5.0, 9.0);
        let ser = db(power(&scene.near[talk.clone()]) / power(&scene.echo[talk.clone()]));
        let corr = correlation(&out[talk.clone()], &scene.near[talk.clone()]);
        let before = erle(&scene, &out, 2.5, 5.0);
        let (after, after_linear) = (erle(&scene, &out, 9.5, 13.0), erle(&scene, &lin, 9.5, 13.0));
        // Frames are 10 ms; double talk lasts from 5 to 9 s.
        let during = dt[500..900].iter().filter(|&&d| d).count() as f32 / 400.0;
        let outside = dt[250..450].iter().chain(&dt[1000..1300]).filter(|&&d| d).count() as f32 / 500.0;
        let line = format!(
            "near end at {ser:.1} dB to the echo: near-end correlation {corr:.3}; ERLE before {before:.1} dB, \
             after: total {after:.1} dB, linear {after_linear:.1} dB (reported {:.1} dB); double talk reported in \
             {:.0} % of its frames, {:.0} % of others",
            linear.erle_db(),
            100.0 * during,
            100.0 * outside
        );
        let mut t = Targets::new();
        t.check(corr > 0.8, || format!("near-end correlation {corr:.3}"));
        t.check(after >= 20.0 && after_linear >= 15.0, || {
            format!("after double talk: {after:.1} / {after_linear:.1} dB")
        });
        t.check(during >= 0.3 && outside <= 0.15, || format!("double-talk flag {during} / {outside}"));
        t.check(total.converged(), || "not converged".into());
        (line, t.0)
    });
}

#[test]
fn recovers_after_echo_path_changes() {
    // (delay before, delay after, echo gain after): a new room, a new
    // room twice as loud, a longer and a shorter bulk delay.
    let changes = [(40.0f32, 40.0f32, 1.0f32), (40.0, 40.0, 2.0), (40.0, 160.0, 1.0), (120.0, 20.0, 0.5)];
    let cases: Vec<((f32, f32, f32), u64)> = changes.into_iter().flat_map(|c| seeds(5).map(move |s| (c, s))).collect();
    for_cases(
        "echo path change at 6 s ((ms before, ms after, gain after), seed)",
        &cases,
        |&((d0, d1, gain1), seed)| {
            let scene = path_change_scene(12.0, 6.0, d0, d1, gain1, seed);
            let Runs { total, out, lin, .. } = run_both(&scene);
            let before = erle(&scene, &out, 4.0, 6.0);
            let soon = erle(&scene, &out, 7.5, 8.5);
            let (later, later_linear) = (erle(&scene, &out, 8.0, 12.0), erle(&scene, &lin, 8.0, 12.0));
            let found = total.echo_delay_ms();
            let line = format!(
                "ERLE before {before:.1} dB; 1.5-2.5 s after {soon:.1} dB; 2-6 s after: total {later:.1} dB, linear \
             {later_linear:.1} dB; total >= 20 dB again from {:?} s; delay found {found:?} ms",
                converged_at(&scene, &out, 6.0, 20.0),
            );
            let mut t = Targets::new();
            t.check(before >= 20.0, || format!("before the change: {before:.1} dB"));
            t.check(soon >= 20.0, || format!("1.5 to 2.5 s after the change: {soon:.1} dB"));
            t.check(later >= 20.0 && later_linear >= 12.0, || {
                format!("after the change: {later:.1} / {later_linear:.1} dB")
            });
            t.check(found.is_some_and(|f| (f - d1).abs() <= 5.0), || format!("delay {d1} ms: found {found:?} ms"));
            (line, t.0)
        },
    );
}

/// What a listener hears of a scene without the echo that the canceller can
/// explain, in line with the capture; and how much louder that is than the
/// echo it may hold, over the 200 ms before each frame of 10 ms (dB, and no
/// louder while nothing plays).
fn heard(aec: &mut EchoCanceller, scene: &Scene) -> (Vec<f32>, Vec<f64>) {
    let (cap, refr) = (scene.capture(), scene.reference());
    let mut heard = vec![0i16; cap.len()];
    let mut above: Vec<f64> = Vec::new();
    let (mut out, mut echo) = ([0i16; 160], [0i16; 160]);
    for ((c, r), h) in cap.chunks(160).zip(refr.chunks(160)).zip(heard.chunks_mut(160)) {
        aec.process_split(c, r, &mut out, h, &mut echo);
        let may = power(&to_f32(&echo));
        above.push(if may > 0.0 { db(power(&to_f32(h)) / may).clamp(-6.0, 15.0) } else { -6.0 });
    }
    let lat = aec.latency_samples();
    let mut aligned = to_f32(&heard[lat..]);
    aligned.resize(cap.len(), 0.0);
    let mean = (0..above.len()).map(|i| above[(i + 1).saturating_sub(20)..=i].iter().sum::<f64>() / 20.0).collect();
    (aligned, mean)
}

fn most(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::MIN, f64::max)
}

#[test]
fn removes_an_echo_that_clips() {
    let cases: Vec<u64> = seeds(31).collect();
    for_cases("a laptop's echo (seed)", &cases, |&seed| {
        let scene = laptop_scene(12.0, &[], seed);
        let mut aec = EchoCanceller::new(scene.rate, 250);
        let (out, above) = heard(&mut aec, &scene);
        let (soon, later) = (erle(&scene, &out, 1.0, 3.0), erle(&scene, &out, 3.0, 12.0));
        let clipped = scene.capture().iter().filter(|v| v.unsigned_abs() >= 32_767).count() as f32 / out.len() as f32;
        let most = most(&above[100..]);
        let line = format!(
            "{:.1} % clipped; ERLE 1-3 s {soon:.1} dB, 3-12 s {later:.1} dB; heard at most {most:.1} dB above the echo",
            100.0 * clipped
        );
        let mut t = Targets::new();
        t.check(soon >= 7.0 && later >= 13.0, || format!("ERLE {soon:.1} / {later:.1} dB"));
        t.check(most < 4.0, || format!("{most:.1} dB above the echo"));
        (line, t.0)
    });
}

#[test]
fn follows_an_echo_that_jumps() {
    let cases: Vec<u64> = seeds(41).collect();
    // How long what is heard is taken for someone, over all the jumps.
    let taken = AtomicUsize::new(0);
    for_cases("pieces of sound are lost (seed)", &cases, |&seed| {
        let lost = [5.0, 7.0, 9.0, 11.0];
        let scene = laptop_scene(13.0, &lost, seed);
        let mut aec = EchoCanceller::new(scene.rate, 250);
        let (out, above) = heard(&mut aec, &scene);
        let after: Vec<f64> = lost.iter().map(|&t| erle(&scene, &out, t + 0.5, t + 2.0)).collect();
        let ms = above[100..].iter().filter(|&&a| a > 3.0).count() * 10;
        taken.fetch_add(ms, Ordering::Relaxed);
        let line = format!(
            "ERLE before {:.1} dB, 0.5-2 s after {after:.1?} dB; {ms} ms more than 3 dB above the echo",
            erle(&scene, &out, 3.0, 5.0),
        );
        // (A filter that learns the moved echo anew knows only the last
        // sounds by then: about 10 dB.)
        let mean = after.iter().sum::<f64>() / after.len() as f64;
        let mut t = Targets::new();
        t.check(mean >= 14.0 && after.iter().all(|&e| e >= 7.0), || format!("ERLE {after:.1?} dB"));
        (line, t.0)
    });
    let each = taken.into_inner() / (4 * cases.len());
    assert!(each <= 110, "an echo that jumps is taken for someone for {each} ms");
}

#[test]
fn a_person_stands_out_from_the_echo() {
    let cases: Vec<(f32, u64)> = [0.2f32, 0.3].into_iter().flat_map(|l| seeds(51).map(move |s| (l, s))).collect();
    for_cases("someone talks over a laptop's echo (level, seed)", &cases, |&(level, seed)| {
        let mut scene = laptop_scene(12.0, &[], seed);
        let talk = speech(scene.rate, 6.0, Voice { level, ..MALE }, Pacing { lead_in: 0.0, ..CONVERSATION }, seed + 7);
        let start = scene.secs(6.0);
        scene.near[start..].copy_from_slice(&talk.samples);
        let mut aec = EchoCanceller::new(scene.rate, 250);
        let (_, above) = heard(&mut aec, &scene);
        let before = most(&above[100..600]);
        let first = above[600..].iter().position(|&a| a > 3.0).map(|i| i * 10);
        let line = format!("{before:.1} dB before; more than 3 dB {first:?} ms after they begin");
        let mut t = Targets::new();
        t.check(first.is_some_and(|ms| ms <= 500), || format!("{first:?} ms"));
        (line, t.0)
    });
}

#[test]
fn who_talks_with_headphones_on_stands_out() {
    // The far end plays, and none of it reaches the microphone: after a few
    // seconds nothing that is heard is taken for echo.
    let cases: Vec<u64> = seeds(91).collect();
    for_cases("someone talks with headphones on (seed)", &cases, |&seed| {
        let mut scene = laptop_scene(12.0, &[], seed);
        scene.echo.fill(0.0);
        let talk = speech(scene.rate, 5.0, MALE, Pacing { lead_in: 0.0, ..CONVERSATION }, seed + 7);
        let start = scene.secs(7.0);
        scene.near[start..].copy_from_slice(&talk.samples);
        let mut aec = EchoCanceller::new(scene.rate, 250);
        let (_, above) = heard(&mut aec, &scene);
        let first = above[700..].iter().position(|&a| a > 3.0).map(|i| i * 10);
        let mut t = Targets::new();
        t.check(first.is_some_and(|ms| ms <= 500), || format!("{first:?} ms"));
        (format!("more than 3 dB {first:?} ms after they begin"), t.0)
    });
}

#[test]
fn a_microphone_that_starts_late_is_not_quiet() {
    // It holds digital silence until it runs: that is not how loud the room
    // is, and a room taken for a silent one is full of people talking.
    let cases: Vec<u64> = seeds(61).collect();
    for_cases("a microphone that starts after a second (seed)", &cases, |&seed| {
        let mut scene = laptop_scene(8.0, &[], seed);
        let begin = scene.secs(1.0);
        scene.echo[..begin].fill(0.0);
        scene.noise[..begin].fill(0.0);
        let mut aec = EchoCanceller::new(scene.rate, 250);
        let (out, above) = heard(&mut aec, &scene);
        let (soon, later) = (erle(&scene, &out, 1.5, 3.0), erle(&scene, &out, 3.0, 8.0));
        let most = most(&above[100..]);
        // How loud the room is taken to be, of what it is, a second after the
        // microphone began. (Each bin of a block holds as much of its noise.)
        let first = scene.secs(2.0);
        let mut aec = EchoCanceller::new(scene.rate, 250);
        run(&mut aec, &scene.capture()[..first], &scene.reference()[..first]);
        let room = 0.03 * 0.03 * (aec.block * aec.bins) as f64;
        let noise = [aec.noise.iter().sum(), aec.left.noise()].map(|v: f32| db(v as f64 / room));
        let mut t = Targets::new();
        t.check(soon >= 4.0 && later >= 10.0, || format!("ERLE {soon:.1} / {later:.1} dB"));
        t.check(most < 4.0, || format!("{most:.1} dB above the echo"));
        t.check(noise.iter().all(|&v| v > -10.0), || format!("noise {noise:.1?} dB"));
        let line = format!(
            "ERLE {soon:.1}, {later:.1} dB; heard at most {most:.1} dB above the echo; noise {noise:.1?} dB of what it is"
        );
        (line, t.0)
    });
}

#[test]
fn what_was_learnt_outlasts_a_break() {
    // Between two conversations the microphone is off. A second of silence
    // clears what was sounding then, and nothing else: the voice is known
    // from its first words in the next one.
    let cases: Vec<u64> = seeds(71).collect();
    for_cases("a second conversation (seed)", &cases, |&seed| {
        let mut scene = laptop_scene(12.0, &[], seed);
        let off = scene.span(7.0, 8.0);
        for source in [&mut scene.far, &mut scene.echo, &mut scene.noise] {
            source[off.clone()].fill(0.0);
        }
        let mut aec = EchoCanceller::new(scene.rate, 250);
        let (out, above) = heard(&mut aec, &scene);
        // (Until 8.2 s this room still rings with what was played before.)
        let (soon, later) = (erle(&scene, &out, 8.2, 8.7), erle(&scene, &out, 8.7, 12.0));
        let most = most(&above[840..940]);
        let mut t = Targets::new();
        t.check(soon >= 12.0 && later >= 13.0, || format!("ERLE {soon:.1} / {later:.1} dB"));
        t.check(most < 4.0, || format!("{most:.1} dB above the echo"));
        (format!("ERLE {soon:.1} dB at once, then {later:.1} dB; heard {most:.1} dB above the echo at first"), t.0)
    });
}

#[test]
fn an_echo_that_comes_back_elsewhere_is_no_person() {
    // Between two conversations the sound card was started again, and the
    // echo comes sooner or later than before: until the filter has it again,
    // the voice's first word is as loud as it is without a canceller. (One
    // that moved further than `jump` looks takes longer to find.)
    let moves = [-40.0f32, -10.0, 10.0, 40.0, 75.0];
    let far = AtomicUsize::new(0);
    let cases: Vec<(f32, u64)> = moves.into_iter().flat_map(|ms| seeds(81).map(move |s| (ms, s))).collect();
    for_cases("the echo comes back displaced (ms, seed)", &cases, |&(ms, seed)| {
        let mut scene = laptop_scene(12.0, &[], seed);
        let (off, on) = (scene.span(6.5, 8.0), scene.secs(8.0));
        let by = scene.secs(ms.abs() / 1000.0);
        let before = scene.echo.clone();
        for (i, v) in scene.echo.iter_mut().enumerate().skip(on) {
            let from = if ms < 0.0 { i + by } else { i - by };
            *v = before.get(from).copied().unwrap_or(0.0);
        }
        for source in [&mut scene.far, &mut scene.echo] {
            source[off.clone()].fill(0.0);
        }
        let mut aec = EchoCanceller::new(scene.rate, 250);
        let (_, above) = heard(&mut aec, &scene);
        let (first, later) = (most(&above[800..900]), most(&above[900..]));
        let mut t = Targets::new();
        if ms > 48.0 {
            far.fetch_add(usize::from(first >= 3.0), Ordering::Relaxed);
        } else {
            t.check(first < 3.0, || format!("{first:.1} dB above the echo at first"));
            t.check(later < 4.0, || format!("{later:.1} dB above the echo later"));
        }
        (format!("heard {first:.1} dB above the echo in the first second, {later:.1} dB later"), t.0)
    });
    let far = far.into_inner();
    assert!(far <= 4, "{far} of 12 that moved far are taken for someone at first");
}

#[test]
fn passes_the_near_end_when_there_is_no_echo() {
    // Headphones: the far end plays, the microphone hears only the user.
    let cases: Vec<u64> = seeds(11).collect();
    for_cases("no echo (seed)", &cases, |&seed| {
        let rate = 16_000;
        let n = 8 * rate as usize;
        let far = speech(rate, 8.0, FEMALE, MONOLOGUE, seed).samples;
        let near = speech(rate, 8.0, MALE, CONVERSATION, seed + 1).samples;
        let scene = Scene { rate, far, echo: vec![0.0; n], near, noise: white(n, 0.001, seed + 2) };
        let mut aec = EchoCanceller::new(rate, 250);
        let (out, _) = run(&mut aec, &scene.capture(), &scene.reference());
        let cap = to_f32(&scene.capture());
        let corr = correlation(&out[..n - 512], &cap[..n - 512]);
        let ratio = db(power(&out) / power(&cap));
        let line = format!(
            "output to capture correlation {corr:.4}, level {ratio:+.2} dB; echo seen {}, delay estimate {:?}",
            aec.echo_seen,
            aec.delay_est.estimate()
        );
        let mut t = Targets::new();
        t.check(corr > 0.99 && ratio.abs() < 0.5, || format!("correlation {corr:.4}, level {ratio:+.2} dB"));
        (line, t.0)
    });
}

#[test]
fn works_at_48_khz() {
    let cases: Vec<u64> = seeds(9).collect();
    for_cases("48 kHz, bulk delay 60 ms (seed)", &cases, |&seed| {
        let scene = far_only(48_000, 6.0, 60.0, 0.25, seed);
        let Runs { total, out, lin, .. } = run_both(&scene);
        let (e_total, e_linear) = (erle(&scene, &out, 2.5, 6.0), erle(&scene, &lin, 2.5, 6.0));
        let found = total.echo_delay_ms();
        let line = format!(
            "block {}: ERLE 2.5-6 s total {e_total:.1} dB, linear {e_linear:.1} dB; delay found {found:?} ms",
            total.block_size()
        );
        let mut t = Targets::new();
        t.check(e_total >= 20.0 && e_linear >= 15.0, || format!("ERLE {e_total:.1} / {e_linear:.1} dB"));
        t.check(found.is_some_and(|f| (f - 60.0).abs() <= 5.0), || format!("delay found {found:?} ms"));
        (line, t.0)
    });
}

#[test]
fn output_lags_by_the_documented_latency() {
    let mut aec = EchoCanceller::new(16_000, 250);
    let mut capture = vec![0i16; 4000];
    capture[1000] = 20_000;
    let (mut out, mut heard, mut echo) = (vec![0i16; 4000], vec![0i16; 4000], vec![1i16; 4000]);
    for (((c, o), h), e) in
        capture.chunks(160).zip(out.chunks_mut(160)).zip(heard.chunks_mut(160)).zip(echo.chunks_mut(160))
    {
        aec.process_split(c, &[], o, h, e);
    }
    for signal in [&out, &heard] {
        let peak = (0..signal.len()).max_by_key(|&i| signal[i].unsigned_abs()).unwrap();
        assert_eq!(peak, 1000 + aec.latency_samples());
    }
    assert_eq!(aec.latency_samples(), 255);
    // Nothing plays, so nothing that is heard is echo.
    assert!(echo.iter().all(|&v| v == 0));
}

fn assert_sane(aec: &EchoCanceller) {
    let finite = |v: &[f32]| v.iter().all(|x| x.is_finite());
    let (w, sh) = (aec.w.coefficients(), aec.sh.coefficients());
    assert!(finite(w.0) && finite(w.1) && finite(sh.0) && finite(sh.1));
    assert!(finite(&aec.gain) && finite(&aec.rev));
    assert!(aec.erle_db().is_finite() && aec.leak.is_finite() && aec.rev_ratio.is_finite());
    assert!(aec.echo_delay_ms().is_none_or(|d| d.is_finite()));
    assert!(aec.gain.iter().all(|&g| (0.0..=1.0).contains(&g)));
}

/// Feeds hostile input: silence, full-scale square waves with clipped
/// echo, large DC offsets, unrelated full-scale noise, odd frame sizes.
fn hostile(aec: &mut EchoCanceller) {
    let rate = aec.rate();
    let mut rng = generator(99);
    let feed = |aec: &mut EchoCanceller, cap: &[i16], refr: &[i16]| -> Vec<i16> {
        let mut out = vec![0i16; cap.len()];
        for ((c, r), o) in cap.chunks(160).zip(refr.chunks(160)).zip(out.chunks_mut(160)) {
            aec.process(c, r, o);
        }
        out
    };
    // Silence stays silence.
    let zeros = vec![0i16; 2 * rate as usize];
    assert!(feed(aec, &zeros, &zeros).iter().all(|&v| v == 0));
    // Full-scale square waves, clipped echo.
    let square: Vec<i16> = (0..3 * rate as usize).map(|i| if (i / 40) % 2 == 0 { 32767 } else { -32768 }).collect();
    let clipped: Vec<i16> = square.iter().map(|&v| (v as i32 * 3 / 2).clamp(-32768, 32767) as i16).collect();
    feed(aec, &clipped, &square);
    assert_sane(aec);
    // Large DC offsets are removed.
    let dc_cap = vec![20_000i16; rate as usize];
    let dc_ref = vec![-15_000i16; rate as usize];
    let out = feed(aec, &dc_cap, &dc_ref);
    let tail = to_f32(&out[rate as usize / 2..]);
    assert!(power(&tail) < 1e-4, "DC leaks: {}", power(&tail));
    assert_sane(aec);
    // Random full-scale noise on both, unrelated.
    let noise_a: Vec<i16> = (0..2 * rate as usize).map(|_| rng.next_u32() as i16).collect();
    let noise_b: Vec<i16> = (0..2 * rate as usize).map(|_| rng.next_u32() as i16).collect();
    feed(aec, &noise_a, &noise_b);
    assert_sane(aec);
    // Odd frame sizes and short or missing slices.
    for (i, len) in [0usize, 1, 7, 160, 333, 1000, 4096, 3].into_iter().cycle().take(40).enumerate() {
        let cap = &noise_a[..len];
        let refr = &noise_b[..len / (1 + i % 3)];
        let mut out = vec![1i16; len];
        aec.process(cap, refr, &mut out);
    }
    aec.process(&noise_a[..500], &noise_b[..500], &mut []);
    assert_sane(aec);
}

#[test]
fn hostile_input_is_harmless() {
    // After all that, and after a reset, it still cancels echo.
    let cases: Vec<u64> = seeds(21).collect();
    for_cases("after hostile input and a reset (seed)", &cases, |&seed| {
        let rate = 16_000;
        let mut aec = EchoCanceller::new(rate, 250);
        hostile(&mut aec);
        aec.reset();
        let scene = far_only(rate, 5.0, 40.0, 0.2, seed);
        let (out, _) = run(&mut aec, &scene.capture(), &scene.reference());
        let e = erle(&scene, &out, 2.5, 5.0);
        let mut t = Targets::new();
        t.check(e >= 20.0, || format!("ERLE {e:.1} dB"));
        (format!("ERLE 2.5-5 s {e:.1} dB"), t.0)
    });
}

/// Processing time per second of audio on the host. Run with
/// `cargo test --release -p audio aec::tests::bench -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_cpu_time() {
    for (rate, block) in [(16_000u32, 128usize), (16_000, 256), (48_000, 512)] {
        let scene = far_only(rate, 10.0, 40.0, 0.25, 4);
        let (cap, refr) = (scene.capture(), scene.reference());
        let frame = (rate / 100) as usize;
        let mut out = vec![0i16; frame];
        let mut aec = EchoCanceller::with_block_size(rate, 250, block);
        let start = std::time::Instant::now();
        for (c, r) in cap.chunks(frame).zip(refr.chunks(frame)) {
            aec.process(c, r, &mut out[..c.len()]);
        }
        let busy = start.elapsed().as_secs_f64() / 10.0;
        // Idle: the loudspeakers are silent.
        let silent = vec![0i16; frame];
        let start = std::time::Instant::now();
        for c in cap.chunks(frame) {
            aec.process(c, &silent, &mut out[..c.len()]);
        }
        let idle = start.elapsed().as_secs_f64() / 10.0;
        println!(
            "{rate} Hz, block {block}, {} partitions (250 ms tail): {:.2} ms per second of audio while the far \
             end plays, {:.3} ms while it is silent",
            aec.parts,
            busy * 1000.0,
            idle * 1000.0
        );
    }
}
