// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::audio`.

use super::*;

/// The root mean square of a signal.
pub(crate) fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

fn rms16(x: &[i16]) -> f32 {
    let s: f64 = x.iter().map(|&v| (v as f64) * (v as f64)).sum();
    ((s / x.len().max(1) as f64).sqrt() / 32768.0) as f32
}

#[test]
fn placing_falls_off_pans_and_shifts() {
    let ears = Listener { pos: Vec3::ZERO, vel: Vec3::ZERO, right: Vec3::X };
    let near = ears.place(&Emitter { pos: Vec3::new(0.0, 0.0, -5.0), vel: Vec3::ZERO }, 10.0);
    let far = ears.place(&Emitter { pos: Vec3::new(0.0, 0.0, -200.0), vel: Vec3::ZERO }, 10.0);
    assert!(near.gain > far.gain * 5.0);
    assert!(far.cutoff < near.cutoff);
    let right = ears.place(&Emitter { pos: Vec3::new(20.0, 0.0, 0.0), vel: Vec3::ZERO }, 10.0);
    assert!(right.pan > 0.8);
    // Coming closer at 30 m/s: higher; going away: lower.
    let coming = ears.place(&Emitter { pos: Vec3::new(0.0, 0.0, -50.0), vel: Vec3::new(0.0, 0.0, 30.0) }, 10.0);
    let going = ears.place(&Emitter { pos: Vec3::new(0.0, 0.0, -50.0), vel: Vec3::new(0.0, 0.0, -30.0) }, 10.0);
    assert!(coming.doppler > 1.08 && going.doppler < 0.93, "{} {}", coming.doppler, going.doppler);
}

#[test]
fn a_scene_makes_sound_and_silence_is_silent() {
    let mut m = Mixer::new();
    let mut out = alloc::vec![0i16; 4096];
    m.render(&mut out);
    assert_eq!(rms16(&out), 0.0, "sound out of nothing");
    let ears = Listener { pos: Vec3::ZERO, vel: Vec3::ZERO, right: Vec3::X };
    let car = Emitter { pos: Vec3::new(0.0, 0.5, -6.0), vel: Vec3::ZERO };
    let engine = EngineState {
        key: 1,
        emitter: car,
        layout: Layout::V8,
        rpm: 3000.0,
        redline: 6800.0,
        load: 0.7,
        limiter: false,
        boost: false,
        own: true,
    };
    let scene = Scene {
        listener: ears,
        engines: [engine].into_iter().collect(),
        sirens: [SirenState { key: 1, emitter: car, wail: Wail::Wail, own: true }].into_iter().collect(),
        volume: 1.0,
        ..Scene::default()
    };
    m.set_scene(scene);
    for _ in 0..40 {
        m.render(&mut out);
    }
    let level = rms16(&out);
    assert!(level > 0.02 && level < 0.9, "level {level}");
    assert!(out.iter().all(|&v| v != i16::MIN), "clipped");
    m.cue(Cue::Crash { emitter: car, strength: 1.0 });
    m.cue(Cue::Win);
    for _ in 0..20 {
        m.render(&mut out);
    }
    // A volume that is not a number (a garbled setting) is silence,
    // and does not silence what comes after it.
    m.set_scene(Scene { volume: f32::NAN, ..scene });
    for _ in 0..200 {
        m.render(&mut out);
    }
    assert_eq!(rms16(&out), 0.0);
    m.set_scene(scene);
    for _ in 0..40 {
        m.render(&mut out);
    }
    assert!(rms16(&out) > 0.02, "silent after a volume that was not a number");
}

#[test]
fn a_pan_moves_across_a_block_between_its_ends() {
    let p = Panning::new(-0.6, 0.8);
    assert_eq!(p.at(0.0), pan_gains(-0.6));
    let ((l, r), (l1, r1)) = (p.at(1.0), pan_gains(0.8));
    assert!((l - l1).abs() < 1e-6 && (r - r1).abs() < 1e-6);
    // Between, as the pan law has it for as far as a pan moves in a
    // block (a car crossing in front of the ears at speed).
    let (l, r) = Panning::new(0.10, 0.16).at(0.5);
    let (l0, r0) = pan_gains(0.13);
    assert!((l - l0).abs() < 1e-3 && (r - r0).abs() < 1e-3, "{l} {r} against {l0} {r0}");
}

#[test]
fn a_scene_holds_as_many_sounds_as_are_heard() {
    let tire = |key| TireState { key, emitter: Emitter::default(), slip: 0.0, speed: 10.0 };
    let tires: Sounds<TireState, TIRES> = (0..10).map(tire).collect();
    assert_eq!(tires.len(), TIRES);
    assert!(tires.iter().map(|t| t.key).eq(0..TIRES as u64));
    let mut few = Sounds::<TireState, 2>::new();
    assert!(few.push(tire(1)) && few.push(tire(2)) && !few.push(tire(3)));
}
