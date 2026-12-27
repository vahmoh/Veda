// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::effects`.

use super::*;
use crate::env::{Environment, TimeOfDay, Weather};
use crate::game::STEP;
use crate::world::World;

#[test]
fn a_sliding_car_smokes_and_marks_the_road() {
    let mut g = Game::new(World::new(), Environment::new(TimeOfDay::Day, Weather::Clear));
    let p = g.player;
    g.cars[p].put(&g.world, 300.0, 2.1, false, 25.0);
    let mut fx = Effects::new();
    // Handbrake and steering: the tail slides.
    g.keys.handbrake = true;
    g.keys.left = true;
    for _ in 0..60 {
        g.update(STEP * 2.0);
        g.frame(STEP * 2.0);
        fx.update(&g, g.camera.eye, STEP * 2.0);
    }
    let (skids, made) = fx.skids();
    let smoke = fx.particles.iter().filter(|p| p.kind == Kind::Smoke).count();
    std::println!("{made} skid segments, {smoke} smoke");
    assert!(made > 10 && skids.len() as u64 == made.min(MAX_SKIDS as u64));
    assert!(smoke > 5);
    for s in skids {
        assert!(s.a.distance(s.b) < 4.0 && s.dark > 0.0 && s.a.is_finite());
    }
    // Smoke rises and fades away.
    g.keys = Default::default();
    for _ in 0..400 {
        g.update(STEP * 2.0);
        fx.update(&g, g.camera.eye, STEP * 2.0);
    }
    assert!(fx.particles.iter().all(|p| p.kind != Kind::Smoke || p.age < p.life));
}

#[test]
fn the_oldest_particle_makes_way() {
    // Puffs made one after another (each told by its size), more than
    // there is room for: the first made give way.
    let mut fx = Effects::new();
    let puff = |k: usize| Particle {
        kind: Kind::Smoke,
        pos: Vec3::ZERO,
        vel: Vec3::ZERO,
        age: 0.0,
        life: 2.0,
        size: k as f32,
        floor: 0.0,
    };
    for k in 0..MAX_PARTICLES + 10 {
        fx.add(puff(k));
    }
    let p = fx.particles();
    assert_eq!(p.len(), MAX_PARTICLES);
    assert!(p.iter().map(|p| p.size as usize).eq(10..MAX_PARTICLES + 10));
}

#[test]
fn crashes_throw_sparks_that_fall() {
    let mut g = Game::new(World::new(), Environment::new(TimeOfDay::Night, Weather::Clear));
    let p = g.player;
    // Straight into the wall of a bend at speed.
    g.cars[p].put(&g.world, 300.0, 2.1, false, 30.0);
    g.cars[p].vehicle.yaw += 0.6;
    g.keys.up = true;
    let mut fx = Effects::new();
    let mut most = 0;
    for _ in 0..240 {
        g.update(STEP);
        fx.update(&g, g.cars[p].vehicle.pos, STEP);
        most = most.max(fx.particles.iter().filter(|p| p.kind == Kind::Spark).count());
    }
    std::println!("at most {most} sparks");
    assert!(most >= 4);
    assert!(fx.particles.len() <= MAX_PARTICLES);
}
