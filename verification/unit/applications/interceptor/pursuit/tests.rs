// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::pursuit`.

use super::*;
use crate::env::{Environment, TimeOfDay, Weather};
use crate::world::World;

fn wanted() -> Wanted {
    Wanted { kind: Kind::Coupe, paint: Vec3::new(0.5, 0.02, 0.02), skill: 0.95, aggression: 0.0 }
}

#[test]
fn rams_take_a_suspect_down() {
    let mut g = Game::new(World::new(), Environment::new(TimeOfDay::Day, Weather::Clear));
    let mut chase = Pursuit::start(&mut g, &wanted(), 30.0, 20.0);
    // The player's car rams it, again and again: put it right behind,
    // faster.
    let mut rams = 0;
    for _ in 0..40 {
        if !chase.on() {
            break;
        }
        let suspect = g.car(chase.suspect).expect("the suspect");
        let (s, l) = suspect.place(&g.world);
        let v = suspect.vehicle.speed();
        let p = g.player;
        g.cars[p].put(&g.world, s - 6.0, l, false, v + 14.0);
        for _ in 0..(0.6 / STEP) as usize {
            g.update_with(STEP, |g| chase.step(g));
        }
        rams += 1;
    }
    std::println!("{rams} rams, {} hits, state {:?}", chase.hits, chase.state);
    assert_eq!(chase.state, State::TakenDown);
    assert!((3..=12).contains(&rams), "{rams} rams");
}

#[test]
fn a_suspect_left_alone_escapes() {
    let mut g = Game::new(World::new(), Environment::new(TimeOfDay::Day, Weather::Clear));
    let mut chase = Pursuit::start(&mut g, &wanted(), 60.0, 30.0);
    // The player stays put.
    for _ in 0..(90.0 / STEP) as usize {
        g.update_with(STEP, |g| chase.step(g));
        if !chase.on() {
            break;
        }
    }
    assert_eq!(chase.state, State::Escaped);
}
