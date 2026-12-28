// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The echo canceller's tests: scenes of a room (far-end speech, its echo,
//! the user talking, noise) built from `crate::testsig`, and what the
//! canceller must make of them.

use super::*;
use crate::testsig::*;
use alloc::format;
use core::sync::atomic::{AtomicUsize, Ordering};
use rand::{Rng, RngExt};
use std::println;

impl EchoCanceller {
    /// Turns the residual echo suppressor on (the default) or off. Without
    /// it the output is the linear filter's error signal: less echo
    /// suppression, no spectral processing of the near end (the tests
    /// compare the two).
    fn set_suppression(&mut self, on: bool) {
        self.suppression = on;
    }
}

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

    fn part(&self, t0: f32, t1: f32) -> Scene {
        let part = |v: &[f32]| v[self.span(t0, t1)].to_vec();
        let [far, echo, near, noise] = [&self.far, &self.echo, &self.near, &self.noise].map(|v| part(v));
        Scene { rate: self.rate, far, echo, near, noise }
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
    let echo = laptop_echo(rate, &far, seed);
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

/// What the microphone of a [`laptop_scene`] hears of `far`, on no delay.
fn laptop_echo(rate: u32, far: &[f32], seed: u64) -> Vec<f32> {
    let played: Vec<f32> = far.iter().map(|&v| 8.0 * (3.0 * v).tanh() / 3.0).collect();
    convolve(&played, &room(rate, 0.2, 0.22, seed + 100))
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
        let n = c.len();
        aec.process_split(c, r, &mut out[..n], h, &mut echo[..n]);
        let may = power(&to_f32(&echo[..n]));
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
        // (The softer one is noticed at their first loud syllable.)
        let soon = if level < 0.25 { 1_000 } else { 500 };
        let mut t = Targets::new();
        t.check(first.is_some_and(|ms| ms <= soon), || format!("{first:?} ms"));
        (line, t.0)
    });
}

#[test]
fn who_talks_with_headphones_on_stands_out() {
    // The far end plays, and none of it reaches the microphone: after a few
    // seconds nothing that is heard is taken for echo. A headset may give
    // nothing but zeros while its user is silent.
    let cases: Vec<(bool, u64)> = [false, true].into_iter().flat_map(|z| seeds(91).map(move |s| (z, s))).collect();
    for_cases("someone talks with headphones on (zeros between, seed)", &cases, |&(zeros, seed)| {
        let mut scene = laptop_scene(12.0, &[], seed);
        scene.echo.fill(0.0);
        let talk = speech(scene.rate, 5.0, MALE, Pacing { lead_in: 0.0, ..CONVERSATION }, seed + 7).samples;
        if zeros {
            scene.noise.fill(0.0);
            // (It has started once it has heard a word.)
            let word = scene.span(0.5, 1.0);
            scene.near[word.clone()].copy_from_slice(&talk[..word.len()]);
        }
        let start = scene.secs(7.0);
        scene.near[start..].copy_from_slice(&talk);
        let mut aec = EchoCanceller::new(scene.rate, 250);
        let (_, above) = heard(&mut aec, &scene);
        let first = above[700..].iter().position(|&a| a > 3.0).map(|i| i * 10);
        let mut t = Targets::new();
        t.check(first.is_some_and(|ms| ms <= 600), || format!("{first:?} ms"));
        (format!("more than 3 dB {first:?} ms after they begin"), t.0)
    });
}

#[test]
fn what_someone_said_is_no_echo_of_the_next_words() {
    // With headphones on, in a quiet room, there is no echo. Someone whose
    // voice is as high as the far end's talks over it, and it falls silent for
    // them and goes on once they have finished: what a filter took of their
    // voice for an echo is not heard with its next words.
    let cases: Vec<(f32, u64)> = [0.1f32, 0.3].into_iter().flat_map(|l| seeds(151).map(move |s| (l, s))).collect();
    for_cases("the far end goes on after someone with headphones on (level, seed)", &cases, |&(level, seed)| {
        let (rate, turns) = (16_000, 8.0);
        let Speech { samples: far, active } = speech(rate, 6.0 * turns, FEMALE, MONOLOGUE, seed);
        let n = far.len();
        let mut scene = Scene { rate, far, echo: vec![0.0; n], near: vec![0.0; n], noise: white(n, 0.001, seed + 2) };
        let talk = speech(rate, 1.5 * turns, Voice { level, ..FEMALE }, MONOLOGUE, seed + 1).samples;
        let next = |from: usize, sounds: bool| from + active[from..].iter().position(|&a| a == sounds).unwrap_or(0);
        let tenth = scene.secs(0.1);
        let mut goes_on = vec![0];
        for said in talk.chunks_exact(15 * tenth) {
            // They begin 100 ms before a word of its, and it falls silent
            // 200 ms after.
            let word = next(next(goes_on[goes_on.len() - 1] + 10 * tenth, false), true);
            scene.near[word - tenth..][..said.len()].copy_from_slice(said);
            let silent = word + 2 * tenth..word + 17 * tenth;
            scene.far[silent.clone()].fill(0.0);
            goes_on.push(silent.end);
        }
        let mut aec = EchoCanceller::new(rate, 250);
        let (heard, above) = heard(&mut aec, &scene);
        let (cap, frame) = (to_f32(&scene.capture()), scene.secs(0.04));
        let (mut louder, mut over) = (f64::MIN, f64::MIN);
        for &at in &goes_on[1..] {
            for at in (at..at + 9 * tenth).step_by(frame) {
                louder = louder.max(db(power(&heard[at..at + frame]) / power(&cap[at..at + frame])));
            }
            over = over.max(most(&above[at / 160 + 20..at / 160 + 100]));
        }
        let mut t = Targets::new();
        t.check(louder < 2.0, || format!("{louder:.1} dB louder than the microphone"));
        t.check(over < 3.0, || format!("{over:.1} dB above the echo"));
        (format!("{louder:.1} dB louder than the microphone; {over:.1} dB above the echo"), t.0)
    });
}

#[test]
fn who_talks_long_after_a_short_word_stands_out() {
    // The word is too short to learn its echo from. A few seconds later none
    // of it is left: whatever is heard then is something else.
    let cases: Vec<u64> = seeds(131).collect();
    for_cases("someone talks after a short word (seed)", &cases, |&seed| {
        let mut scene = laptop_scene(8.0, &[], seed);
        let word = scene.span(1.0, 1.3);
        scene.far[..word.start].fill(0.0);
        scene.far[word.end..].fill(0.0);
        scene.echo = laptop_echo(scene.rate, &scene.far, seed);
        let start = scene.secs(5.0);
        scene.near[start..].copy_from_slice(&speech(scene.rate, 3.0, MALE, CONVERSATION, seed + 7).samples);
        let mut aec = EchoCanceller::new(scene.rate, 250);
        let (cap, refr) = (scene.capture(), scene.reference());
        let (mut out, mut heard, mut echo) = (vec![0; cap.len()], vec![0; cap.len()], vec![0; cap.len()]);
        aec.process_split(&cap, &refr, &mut out, &mut heard, &mut echo);
        let last = echo.iter().rposition(|&v| v != 0).map_or(0.0, |i| i as f32 / scene.rate as f32);
        let mut t = Targets::new();
        t.check(last > 1.3 && last < 4.0, || format!("echo until {last:.1} s"));
        (format!("what is heard may be echo until {last:.1} s"), t.0)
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
    // Between two conversations the microphone is off, and the canceller
    // rests: the voice is known from its first words in the next one.
    let cases: Vec<u64> = seeds(71).collect();
    for_cases("a second conversation (seed)", &cases, |&seed| {
        let scene = laptop_scene(12.0, &[], seed);
        let mut aec = EchoCanceller::new(scene.rate, 250);
        heard(&mut aec, &scene.part(0.0, 7.0));
        aec.rest();
        let scene = scene.part(8.0, 12.0);
        let (out, above) = heard(&mut aec, &scene);
        // (At first this room still rings with what was played before.)
        let (soon, later) = (erle(&scene, &out, 0.2, 0.7), erle(&scene, &out, 0.7, 4.0));
        let most = most(&above[40..140]);
        let mut t = Targets::new();
        t.check(soon >= 12.0 && later >= 13.0, || format!("ERLE {soon:.1} / {later:.1} dB"));
        t.check(most < 4.0, || format!("{most:.1} dB above the echo"));
        (format!("ERLE {soon:.1} dB at once, then {later:.1} dB; heard {most:.1} dB above the echo at first"), t.0)
    });
}

#[test]
fn an_echo_that_comes_back_elsewhere_is_no_person() {
    // Between two conversations the sound card was started again, which the
    // canceller is told, and the echo comes sooner or later than before: until
    // the filter has it again, the voice's first word is as loud as it is
    // without a canceller.
    let moves = [-40.0f32, -10.0, 10.0, 40.0, 75.0];
    let cases: Vec<(f32, u64)> = moves.into_iter().flat_map(|ms| seeds(81).map(move |s| (ms, s))).collect();
    for_cases("the echo comes back displaced (ms, seed)", &cases, |&(ms, seed)| {
        let mut scene = laptop_scene(12.0, &[], seed);
        let (off, on) = (scene.span(6.5, 8.0), scene.secs(8.0));
        scene.far[off].fill(0.0);
        let echo = laptop_echo(scene.rate, &scene.far, seed);
        let late = (1_000.0 + ms * 16.0) as usize;
        scene.echo[..on].copy_from_slice(&delay(&echo, 1_000)[..on]);
        scene.echo[on..].copy_from_slice(&delay(&echo, late)[on..]);
        let mut aec = EchoCanceller::new(scene.rate, 250);
        heard(&mut aec, &scene.part(0.0, 8.0));
        aec.moved();
        let (_, above) = heard(&mut aec, &scene.part(8.0, 12.0));
        let (first, later) = (most(&above[..100]), most(&above[100..]));
        let mut t = Targets::new();
        t.check(first < 3.0, || format!("{first:.1} dB above the echo at first"));
        t.check(later < 3.0, || format!("{later:.1} dB above the echo later"));
        (format!("heard {first:.1} dB above the echo in the first second, {later:.1} dB later"), t.0)
    });
}

#[test]
fn a_card_that_ran_dry_is_no_person() {
    // The card had nothing to play for a moment, and was given more. The
    // canceller is told at once; but what was on its way still comes as
    // before, for 190 ms, and only then the silence, and the echo after it.
    // The silence in the reference may have been longer, or shorter.
    let silences = [(525, 480), (460, 430), (430, 450), (490, 535), (75, 28), (35, 80)];
    let cases: Vec<((usize, usize), u64)> =
        silences.into_iter().flat_map(|ms| seeds(111).map(move |s| (ms, s))).collect();
    for_cases(
        "the card runs dry (ms of silence in the reference, heard; seed)",
        &cases,
        |&((reference, heard_), seed)| {
            let mut scene = laptop_scene(16.0, &[], seed);
            let echo = laptop_echo(scene.rate, &scene.far, seed);
            let (played, on_its_way) = (scene.far.clone(), scene.secs(0.19));
            let told = [6.0f32, 9.0, 12.0];
            let [mut far, mut late] = [0, on_its_way];
            scene.echo.copy_from_slice(&delay(&echo, late));
            for &t in &told {
                let (from, to) = (scene.secs(t), scene.secs(t) + on_its_way);
                (far, late) = (far + 16 * reference, late + 16 * heard_);
                scene.far[from..].copy_from_slice(&delay(&played, far)[from..]);
                scene.far[from..from + 16 * reference].fill(0.0);
                scene.echo[to..].copy_from_slice(&delay(&echo, late)[to..]);
                scene.echo[to..to + 16 * heard_].fill(0.0);
            }
            let mut aec = EchoCanceller::new(scene.rate, 250);
            heard(&mut aec, &scene.part(0.0, told[0]));
            let above = told.iter().zip(told[1..].iter().chain(&[15.0])).map(|(&from, &to)| {
                aec.moved();
                most(&heard(&mut aec, &scene.part(from, to)).1)
            });
            let above: Vec<f64> = above.collect();
            let mut t = Targets::new();
            t.check(above.iter().all(|&a| a < 3.0), || format!("{above:.1?} dB above the echo"));
            (format!("heard at most {above:.1?} dB above the echo in the three seconds after it"), t.0)
        },
    );
}

#[test]
fn an_echo_is_found_in_short_sounds() {
    // Sounds that swell and die away, with long pauses between them: little
    // marks when their echo begins, and nothing can be learnt in the pauses.
    // It is found by the third of them all the same.
    let delays = [30.0f32, 100.0, 190.0, 330.0];
    let cases: Vec<(f32, u64)> = delays.into_iter().flat_map(|d| seeds(101).map(move |s| (d, s))).collect();
    for_cases("a short sound now and then (delay ms, seed)", &cases, |&(ms, seed)| {
        let rate = 16_000;
        let mut far = white(24 * rate as usize, 0.05, seed);
        for (i, v) in far.iter_mut().enumerate() {
            let t = i as f32 / rate as f32 % 1.5 / 0.3;
            *v *= if t < 1.0 { (core::f32::consts::PI * t).sin().powi(2) } else { 0.0 };
        }
        let n = far.len();
        let echo = delay(&convolve(&far, &room(rate, 0.25, 0.28, seed + 100)), (ms / 1000.0 * rate as f32) as usize);
        let scene = Scene { rate, far, echo, near: vec![0.0; n], noise: white(n, 0.001, seed + 200) };
        let mut aec = EchoCanceller::new(rate, 250);
        let mut found = None;
        for tenth in 0..240 {
            heard(&mut aec, &scene.part(0.1 * tenth as f32, 0.1 * (tenth + 1) as f32));
            if !aec.left.lost() {
                found.get_or_insert(tenth as f32 / 10.0);
            }
        }
        let above = most(&heard(&mut EchoCanceller::new(rate, 250), &scene).1);
        let mut t = Targets::new();
        t.check(found.is_some_and(|s| s <= 4.0), || format!("found after {found:?} s"));
        t.check(above < 3.0, || format!("{above:.1} dB above the echo"));
        (format!("found after {found:?} s; heard at most {above:.1} dB above the echo"), t.0)
    });
}

/// Notes of an instrument that plays between `low` and `high` Hz: each with a
/// few harmonics, which die away.
fn notes(rate: u32, seconds: f32, (low, high): (f32, f32), seed: u64) -> Vec<f32> {
    let mut rng = generator(seed);
    let mut out = vec![0.0; (seconds * rate as f32) as usize];
    let mut at = 0;
    while at < out.len() {
        let hz = low * (high / low).powf(rng.random::<f32>());
        let level = rng.random_range(0.05..0.15);
        for (i, v) in out[at..].iter_mut().take(rate as usize).enumerate() {
            let t = i as f32 / rate as f32;
            let tone = |n: i32| (core::f32::consts::TAU * n as f32 * hz * t).sin() / n as f32;
            *v += level * (t / 0.005).min(1.0) * (-4.0 * t).exp() * (1..=3).map(tone).sum::<f32>();
        }
        at += (rng.random_range(0.12..0.4) * rate as f32) as usize;
    }
    out
}

/// How long [`held_chords`] holds each of them, in seconds.
const CHORD_S: f32 = 2.4;

/// Music that holds its notes: chords of three notes, each of three voices
/// that are a little out of tune and beat; a soft hi-hat every 0.3 s; and
/// after two chords a tune.
fn held_chords(rate: u32, seconds: f32, seed: u64) -> Vec<f32> {
    let mut rng = generator(seed);
    let mut out = vec![0.0; (seconds * rate as f32) as usize];
    let chord = (CHORD_S * rate as f32) as usize;
    for start in (0..out.len()).step_by(chord) {
        let root = 110.0 * 2.0f32.powf(rng.random::<f32>());
        for note in [root, rng.random_range(1.19..1.26) * root, 1.5 * root] {
            for voice in [-0.004, 0.0, 0.004] {
                let hz = note * (1.0 + voice + rng.random_range(-0.001..0.001));
                let phase = rng.random::<f32>();
                // (It dies away while the next one begins.)
                for (i, v) in out[start..].iter_mut().take(chord + rate as usize / 2).enumerate() {
                    let t = i as f32 / rate as f32;
                    let level = 0.02 * (10.0 * t).min(1.0) * (2.0 * (CHORD_S - t) + 1.0).min(1.0);
                    let tone = |n: i32| (core::f32::consts::TAU * n as f32 * (hz * t + phase)).sin() / (n * n) as f32;
                    *v += level * (1..=6).map(tone).sum::<f32>();
                }
            }
        }
    }
    let hiss = white(out.len(), 0.004, seed + 1);
    for (i, (v, hiss)) in out.iter_mut().zip(hiss).enumerate() {
        *v += hiss * (-50.0 * (i as f32 / rate as f32 % 0.3)).exp();
    }
    let tune = notes(rate, seconds, (220.0, 900.0), seed + 2);
    for (v, tone) in out.iter_mut().skip(2 * chord).zip(tune) {
        *v += 0.2 * tone;
    }
    out
}

/// Held chords that come back from a loudspeaker `ms` later, half as loud,
/// and nothing else: there is no room, and no noise.
fn chord_scene(seconds: f32, ms: f32, seed: u64) -> Scene {
    let rate = 16_000;
    let far = held_chords(rate, seconds, seed);
    let n = far.len();
    let echo = delay(&far, (ms / 1000.0 * rate as f32) as usize).iter().map(|v| 0.5 * v).collect();
    Scene { rate, far, echo, near: vec![0.0; n], noise: vec![0.0; n] }
}

#[test]
fn the_echo_of_held_notes_is_found() {
    // A note that is held begins only once, wherever the frames cut it: only
    // the hi-hat shows how late its echo is.
    let cases: Vec<(f32, u64)> =
        (0..16).flat_map(|k| seeds(171).take(3).map(move |s| (270.0 + 3.7 * k as f32, s))).collect();
    for_cases("held chords (delay ms, seed)", &cases, |&(ms, seed)| {
        let scene = chord_scene(CHORD_S, ms, seed);
        let mut aec = EchoCanceller::new(scene.rate, 250);
        let block_ms = 1000.0 * aec.block as f32 / scene.rate as f32;
        let (mut found, mut wrong) = (None, 0);
        for step in 1..=(CHORD_S / 0.02) as usize {
            heard(&mut aec, &scene.part(0.02 * (step - 1) as f32, 0.02 * step as f32));
            if let Some(blocks) = aec.delay_est.estimate() {
                found = found.or(Some(0.02 * step as f32));
                wrong += usize::from((blocks * block_ms - ms).abs() > 2.0 * block_ms);
            }
        }
        let mut t = Targets::new();
        t.check(found.is_some_and(|s| s <= 1.0), || format!("found after {found:?} s"));
        t.check(wrong == 0, || format!("somewhere else {wrong} times"));
        (format!("found after {found:?} s, somewhere else {wrong} times"), t.0)
    });
}

#[test]
fn a_tune_after_held_chords_is_no_person() {
    // A filter that removes a chord can be wrong all the same, which only the
    // next notes show. Here the echo soon comes a little sooner, as when the
    // audio service puts the reference in step: before what the filter covers.
    let cases: Vec<(f32, u64)> = (0..8).flat_map(|k| seeds(171).map(move |s| (283.0 + 5.3 * k as f32, s))).collect();
    for_cases("the echo comes 30 ms sooner (delay ms before, seed)", &cases, |&(ms, seed)| {
        let seconds = 3.0 * CHORD_S;
        let (before, mut scene) = (chord_scene(seconds, ms, seed), chord_scene(seconds, ms - 30.0, seed));
        let sooner = 0.5 + ms / 1000.0;
        let at = scene.secs(sooner);
        scene.echo[..at].copy_from_slice(&before.echo[..at]);
        let mut aec = EchoCanceller::new(scene.rate, 250);
        heard(&mut aec, &scene.part(0.0, sooner));
        aec.moved();
        let above = most(&heard(&mut aec, &scene.part(sooner, seconds)).1);
        let mut t = Targets::new();
        t.check(above < 3.0, || format!("{above:.1} dB above the echo"));
        (format!("heard at most {above:.1} dB above the echo"), t.0)
    });
}

#[test]
fn a_delay_with_nothing_to_compare_counts_for_nothing() {
    // Soon after a first sound, nothing had played yet at most of the delays:
    // none of them seems to fit perfectly, or more than that.
    let cases: Vec<u64> = seeds(151).collect();
    for_cases("a sound starts (seed)", &cases, |&seed| {
        let rate = 16_000;
        let mut far = vec![0.0; rate as usize];
        far.extend(notes(rate, 1.0, (200.0, 2_000.0), seed));
        let n = far.len();
        let echo = delay(&convolve(&far, &room(rate, 0.25, 0.28, seed + 100)), 5_000);
        let scene = Scene { rate, far, echo, near: vec![0.0; n], noise: white(n, 0.0005, seed + 200) };
        let mut aec = EchoCanceller::new(rate, 250);
        let mut best = 0.0f32;
        for part in 0..100 {
            heard(&mut aec, &scene.part(0.02 * part as f32, 0.02 * (part + 1) as f32));
            best = aec.delay_est.correlations().fold(best, |m, v| m.max(v.abs()));
        }
        let mut t = Targets::new();
        t.check(best <= 1.001, || format!("a correlation of {best}"));
        (format!("the best correlation is {best:.2}"), t.0)
    });
}

#[test]
fn music_that_repeats_is_seldom_a_person() {
    // A sequencer plays the same bar again and again: the echo of one comes
    // along with the next, and only the first shows how late it is. A filter
    // that takes it for the echo of the bar that plays is wrong once the tune
    // changes.
    let delays = [150.0f32, 290.0, 310.0, 430.0];
    let cases: Vec<(f32, u64)> = delays.into_iter().flat_map(|d| seeds(141).map(move |s| (d, s))).collect();
    let alarms = AtomicUsize::new(0);
    for_cases("a bar of 0.3 s again and again (delay ms, seed)", &cases, |&(ms, seed)| {
        let rate = 16_000;
        let mut far = vec![0.0; rate as usize];
        for tune in 0..4 {
            let bar = notes(rate, 0.3, (200.0, 2_000.0), seed + tune);
            (0..8).for_each(|_| far.extend_from_slice(&bar));
        }
        let n = far.len();
        let echo = delay(&convolve(&far, &room(rate, 0.25, 0.28, seed + 100)), (ms / 1000.0 * rate as f32) as usize);
        let scene = Scene { rate, far, echo, near: vec![0.0; n], noise: white(n, 0.0005, seed + 200) };
        let above = most(&heard(&mut EchoCanceller::new(rate, 250), &scene).1);
        alarms.fetch_add(usize::from(above >= 3.0), Ordering::Relaxed);
        (format!("heard at most {above:.1} dB above the echo"), Vec::new())
    });
    let alarms = alarms.into_inner();
    println!("taken for a person {alarms} times of {}", cases.len());
    assert!(alarms * 4 <= cases.len(), "taken for a person {alarms} times of {}", cases.len());
}

#[test]
fn a_beat_is_seldom_taken_for_the_echo_of_the_last() {
    // The music plays already, so no first sound shows how late the echo is:
    // that of one beat comes along with the next, which a filter takes it for.
    // But a drummer is never quite the same, and the right delay proves better.
    let delays = [270.0f32, 280.0, 290.0, 300.0, 310.0, 320.0];
    let cases: Vec<(f32, u64)> = delays.into_iter().flat_map(|d| seeds(161).map(move |s| (d, s))).collect();
    let wrong = AtomicUsize::new(0);
    for_cases("nearly the same beat every 0.29 s (delay ms, seed)", &cases, |&(ms, seed)| {
        let rate = 16_000;
        let tones = |seed| notes(rate, 0.29, (150.0, 3_000.0), seed);
        let beat = tones(seed);
        let mut far = Vec::new();
        for i in 1..=28 {
            far.extend(beat.iter().zip(&tones(seed + i)).map(|(b, change)| b + 0.1 * change));
        }
        let n = far.len();
        let echo = delay(&convolve(&far, &room(rate, 0.25, 0.28, seed + 100)), (ms / 1000.0 * rate as f32) as usize);
        let scene = Scene { rate, far, echo, near: vec![0.0; n], noise: white(n, 0.0005, seed + 200) };
        let mut aec = EchoCanceller::new(rate, 250);
        heard(&mut aec, &scene.part(2.0, 8.0));
        let found = aec.echo_delay_ms();
        wrong.fetch_add(usize::from(found.is_none_or(|f| (f - ms).abs() > 10.0)), Ordering::Relaxed);
        (format!("found {found:?} ms"), Vec::new())
    });
    let wrong = wrong.into_inner();
    println!("found elsewhere {wrong} times of {}", cases.len());
    assert!(wrong * 2 <= cases.len(), "found elsewhere {wrong} times of {}", cases.len());
}

/// How loud the echo can be, measured in a room where a loudspeaker's sound
/// comes back `delay` blocks later, `gain` times as strong.
struct Measured {
    most: most::Most,
    far: Vec<[f32; left::BANDS]>,
    delay: usize,
    gain: f32,
    rng: rand_pcg::Pcg32,
}

impl Measured {
    const SPAN: usize = 90;

    fn new(delay: usize, gain: f32) -> Measured {
        let most = most::Most::new(16_000, 128, Self::SPAN, 1.0);
        Measured { most, far: Vec::new(), delay, gain, rng: generator(131) }
    }

    /// Words are played for so many seconds, over which someone is so loud.
    /// Returns by how much the limit is over the echo (over a syllable) at the
    /// least, and over the loudest echo at the most, in dB (nothing while
    /// there is no limit).
    fn play(&mut self, seconds: f32, person: f32) -> Option<(f64, f64)> {
        let (mut echo, mut loudest, mut limit, mut least) = (0.0f32, 0.0f32, 0.0f32, None);
        for block in 0..(125.0 * seconds) as usize {
            // Syllables of 0.2 s, each fifth a pause, louder in some bands.
            let mut x = [0.0; left::BANDS];
            if (block / 25) % 5 < 4 {
                x.fill_with(|| 1e3 * self.rng.random::<f32>());
                x[block / 25 % 4] *= 10.0;
            }
            self.far.push(x);
            let late = self.far.len().checked_sub(1 + self.delay);
            let back = late.map_or([0.0; left::BANDS], |i| self.far[i].map(|x| self.gain * x));
            self.most.update(&x, Some(&back.map(|e| e + person + 1.0)));
            echo += 0.1 * (back.iter().sum::<f32>() - echo);
            loudest = loudest.max(echo);
            let power = self.most.power();
            if power < f32::MAX {
                limit = limit.max(power);
                let over = if echo > 0.1 * loudest { db(f64::from(power / echo)) } else { f64::MAX };
                least = Some(least.unwrap_or(f64::MAX).min(over));
            }
        }
        least.map(|least| (least, db(f64::from(limit / loudest))))
    }
}

#[test]
fn the_microphone_tells_how_loud_an_echo_can_be() {
    for (delay, gain) in [(3, 0.1), (3, 40.0), (40, 1.0), (80, 40.0)] {
        let mut room = Measured::new(delay, gain);
        assert_eq!(room.play(1.6, 0.0), None, "said too soon");
        let (least, most) = room.play(20.0, 0.0).unwrap();
        println!("{delay} blocks, x {gain}: {least:.1} to {most:.1} dB over the echo");
        assert!(least > -1.0, "{delay} blocks, x {gain}: the echo is {:.1} dB louder", -least);
        assert!(most < 10.0, "{delay} blocks, x {gain}: {most:.1} dB over the loudest is no limit");
        // Someone who talks for a while is not taken for a part of it, and a
        // loudspeaker that is turned up is heard out.
        let (_, talk) = room.play(6.0, 1e5 * gain).unwrap();
        println!("  while someone talks: up to {talk:.1} dB");
        assert!(talk < 10.0, "{delay} blocks, x {gain}: {talk:.1} dB while someone talks");
        room.play(20.0, 0.0);
        room.gain *= 10.0;
        room.play(16.0, 0.0);
        let (least, _) = room.play(4.0, 0.0).unwrap();
        println!("  after it was turned up: from {least:.1} dB");
        assert!(least > -1.0, "{delay} blocks, x {gain}: turned up, the echo is {:.1} dB louder", -least);
    }
}

#[test]
fn nothing_played_or_heard_tells_nothing_of_the_echo() {
    // A microphone that has not started is no proof that it hears nothing of
    // what is played.
    let mut most = most::Most::new(16_000, 128, Measured::SPAN, 1.0);
    for _ in 0..500 {
        most.update(&[100.0; left::BANDS], None);
    }
    assert_eq!(most.power(), f32::MAX);
    // Once it has, an echo that does not come (the user wears headphones)
    // cannot be loud.
    for _ in 0..500 {
        most.update(&[100.0; left::BANDS], Some(&[1.0; left::BANDS]));
    }
    assert!(!most.silent());
    assert!(most.power() < 2.0 * left::BANDS as f32, "{}", most.power());
    // Soon after the last sound nothing can come of it any more; the canceller
    // stops counting blocks then, so it says so itself.
    for rested in [false, true] {
        most.update(&[100.0; left::BANDS], Some(&[1.0; left::BANDS]));
        assert!(!most.silent() && most.power() > 0.0);
        if rested {
            most.rest();
        } else {
            (0..2 * Measured::SPAN).for_each(|_| most.update(&[0.0; left::BANDS], Some(&[1.0; left::BANDS])));
        }
        assert!(most.silent(), "rested: {rested}");
        assert!(most.power() < 1e-3, "rested: {rested}: {}", most.power());
    }
}

#[test]
fn a_new_instrument_is_no_person() {
    // Music at first only plays where the filter soon knows the echo, then an
    // instrument joins in where it has learnt nothing yet.
    let cases: Vec<u64> = seeds(111).collect();
    for_cases("another instrument joins in (seed)", &cases, |&seed| {
        let rate = 16_000;
        let mut far = notes(rate, 16.0, (90.0, 250.0), seed);
        for start in [6.0f32, 11.0] {
            let high = notes(rate, 1.0, (1_200.0 * start / 6.0, 1_500.0 * start / 6.0), seed + start as u64);
            for (v, h) in far[(start * rate as f32) as usize..].iter_mut().zip(&high) {
                *v += h;
            }
        }
        let n = far.len();
        let echo = delay(&convolve(&speaker(&far), &room(rate, 0.3, 0.33, seed + 100)), 1_500);
        let scene = Scene { rate, far, echo, near: vec![0.0; n], noise: white(n, 0.0005, seed + 200) };
        let mut aec = EchoCanceller::new(rate, 250);
        let (out, above) = heard(&mut aec, &scene);
        let (before, joined) = (most(&above[100..600]), most(&above[600..]));
        let erle = erle(&scene, &out, 3.0, 6.0);
        let mut t = Targets::new();
        t.check(erle >= 10.0, || format!("ERLE {erle:.1} dB"));
        t.check(before < 3.0 && joined < 3.0, || format!("{before:.1} / {joined:.1} dB above the echo"));
        (format!("ERLE {erle:.1} dB; heard {before:.1} dB above the echo before, {joined:.1} dB after"), t.0)
    });
}

/// A voice whose echo comes `ms` later, `gain` times as loud; and someone who
/// speaks along from 8 to 14 s, louder, `theirs` ms after what plays.
fn speaks_along(gain: f32, ms: f32, theirs: f32, seed: u64) -> Scene {
    let mut scene = far_only(16_000, 20.0, ms, 0.25, seed);
    scene.echo.iter_mut().for_each(|v| *v *= gain);
    let words = speech(scene.rate, 20.0, Voice { level: 0.3, ..MALE }, MONOLOGUE, seed).samples;
    let words = delay(&words, scene.secs(theirs / 1000.0));
    let talk = scene.span(8.0, 14.0);
    scene.near[talk.clone()].copy_from_slice(&words[talk]);
    scene
}

/// How often, of 60 times while they speak, a filter is elsewhere than before.
fn away_while_they_speak(scene: &Scene) -> usize {
    let mut aec = EchoCanceller::new(scene.rate, 250);
    let (mut place, mut away) = (0, 0);
    for tenth in 0..140 {
        heard(&mut aec, &scene.part(0.1 * tenth as f32, 0.1 * (tenth + 1) as f32));
        if tenth < 80 {
            place = aec.delay;
        } else if aec.delay.abs_diff(place).max(aec.sh_delay.abs_diff(place)) > 1 {
            away += 1;
        }
    }
    away
}

#[test]
fn someone_who_talks_does_not_move_the_filter() {
    // They speak along with the voice, a quarter of a second later and louder
    // than it: their words seem to be its echo. Once they are done, the voice
    // is not taken for them.
    let cases: Vec<(f32, u64)> = [0.4, 1.0].into_iter().flat_map(|g| seeds(121).map(move |s| (g, s))).collect();
    for_cases("someone speaks along with the voice (gain of the echo, seed)", &cases, |&(gain, seed)| {
        let scene = speaks_along(gain, 40.0, 290.0, seed);
        let away = away_while_they_speak(&scene);
        let above = heard(&mut EchoCanceller::new(scene.rate, 250), &scene).1;
        let (talk, after) = (most(&above[850..1400]), most(&above[1450..]));
        let mut t = Targets::new();
        t.check(away == 0, || format!("the filters were elsewhere {away} times of 60"));
        t.check(talk >= 10.0, || format!("they stand out by {talk:.1} dB"));
        t.check(after < 3.0, || format!("{after:.1} dB above the echo afterwards"));
        (format!("they stand out by {talk:.1} dB; {after:.1} dB afterwards; filters away {away} times of 60"), t.0)
    });
}

#[test]
fn who_talks_just_ahead_of_the_echo_seldom_moves_the_filter() {
    // Their words seem to be an echo that starts a little before what the
    // filter covers. One that has met many sounds knows better.
    let cases: Vec<(f32, u64)> = [1.0, 2.0].into_iter().flat_map(|g| seeds(121).map(move |s| (g, s))).collect();
    let moved = AtomicUsize::new(0);
    for_cases("someone speaks 24 ms ahead of the echo (gain of the echo, seed)", &cases, |&(gain, seed)| {
        let away = away_while_they_speak(&speaks_along(gain, 120.0, 96.0, seed));
        moved.fetch_add(usize::from(away > 0), Ordering::Relaxed);
        (format!("filters away {away} times of 60"), Vec::new())
    });
    let moved = moved.into_inner();
    println!("moved {moved} times of {}", cases.len());
    assert!(moved * 4 <= cases.len(), "moved {moved} times of {}", cases.len());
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
