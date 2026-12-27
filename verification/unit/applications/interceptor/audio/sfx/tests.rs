// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::audio::sfx`.

use super::*;
use crate::audio::Emitter;
use crate::audio::tests::rms;
use alloc::vec;
use glam::Vec3;

#[test]
fn every_cue_sounds_and_ends() {
    let sines = SineTable::new();
    let ears = Listener { pos: Vec3::ZERO, vel: Vec3::ZERO, right: Vec3::X };
    let near = Emitter { pos: Vec3::new(3.0, 0.0, -5.0), vel: Vec3::ZERO };
    let cues = [
        Cue::Crash { emitter: near, strength: 1.0 },
        Cue::Crash { emitter: near, strength: 0.2 },
        Cue::Horn { emitter: near, secs: 0.4 },
        Cue::Move,
        Cue::Select,
        Cue::Back,
        Cue::Count { last: false },
        Cue::Count { last: true },
        Cue::Radio,
        Cue::Win,
        Cue::Lose,
        Cue::Boost,
    ];
    for cue in cues {
        let mut c = Cues::new();
        c.start(cue, &ears);
        let (mut l, mut r) = (vec![0.0; 4800], vec![0.0; 4800]);
        c.render(&sines, 1.0, &mut l, &mut r);
        let level = rms(&l).max(rms(&r));
        let peak = l.iter().chain(&r).fold(0.0f32, |m, v| m.max(v.abs()));
        std::println!("{cue:?}: RMS {level:.3}, peak {peak:.3}");
        assert!(level > 0.003 && peak < 1.5, "{cue:?}: RMS {level}, peak {peak}");
        for _ in 0..60 {
            c.render(&sines, 1.0, &mut l, &mut r);
        }
        assert!(c.active.is_empty(), "{cue:?} never ended");
    }
}

#[test]
fn tyres_squeal_when_they_slide() {
    let sines = SineTable::new();
    let ears = Listener { pos: Vec3::ZERO, vel: Vec3::ZERO, right: Vec3::X };
    let level = |slip: f32| {
        let mut t = Tire::new(9);
        t.start(4);
        let s = TireState {
            key: 4,
            emitter: Emitter { pos: Vec3::new(0.0, 0.0, -6.0), vel: Vec3::ZERO },
            slip,
            speed: 20.0,
        };
        let tires = [s].into_iter().collect();
        let (mut l, mut r) = (vec![0.0; 2048], vec![0.0; 2048]);
        for _ in 0..20 {
            l.fill(0.0);
            r.fill(0.0);
            t.render(&sines, &ears, &tires, &mut l, &mut r);
        }
        rms(&l)
    };
    let (rolling, sliding) = (level(0.0), level(8.0));
    std::println!("rolling {rolling:.3}, sliding {sliding:.3}");
    assert!(rolling > 0.005 && sliding > rolling * 2.0);
}
