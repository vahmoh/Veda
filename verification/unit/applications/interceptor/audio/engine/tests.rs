// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::audio::engine`.

use super::*;
use crate::audio::Emitter;
use crate::audio::tests::rms;
use alloc::vec;
use glam::Vec3;

fn run(layout: Layout, rpm: f32, load: f32) -> f32 {
    let sines = SineTable::new();
    let ears = Listener { pos: Vec3::ZERO, vel: Vec3::ZERO, right: Vec3::X };
    let e = EngineState {
        key: 1,
        emitter: Emitter { pos: Vec3::new(0.0, 0.0, -10.0), vel: Vec3::ZERO },
        layout,
        rpm,
        redline: 7000.0,
        load,
        limiter: false,
        boost: false,
        own: false,
    };
    let mut v = Voice::new(3);
    v.start(1);
    let engines = [e].into_iter().collect();
    let (mut l, mut r) = (vec![0.0; 1024], vec![0.0; 1024]);
    for _ in 0..30 {
        l.fill(0.0);
        r.fill(0.0);
        v.render(&sines, &ears, &engines, &mut l, &mut r);
    }
    assert!(l.iter().chain(&r).all(|x| x.is_finite()));
    rms(&l)
}

#[test]
fn engines_rev_and_take_load() {
    for layout in [Layout::I4, Layout::Diesel, Layout::Flat6, Layout::V6, Layout::V8, Layout::V8Charged, Layout::V12] {
        let idle = run(layout, 850.0, 0.05);
        let cruise = run(layout, 3000.0, 0.4);
        let flat_out = run(layout, 6500.0, 1.0);
        std::println!("{layout:?}: idle {idle:.3}, cruising {cruise:.3}, flat out {flat_out:.3}");
        assert!(idle > 0.002 && idle < cruise && cruise < flat_out && flat_out < 0.5, "{layout:?}");
    }
}
