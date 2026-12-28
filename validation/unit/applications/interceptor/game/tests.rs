// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::game`.

use super::*;
use crate::driver::{Police, Suspect};
use crate::env::{TimeOfDay, Weather};

fn game() -> Game {
    Game::new(World::new(), Environment::new(TimeOfDay::Day, Weather::Clear))
}

fn run(g: &mut Game, secs: f32) {
    for _ in 0..(secs / STEP) as usize {
        g.update(STEP);
    }
}

#[test]
fn the_keys_drive_the_car_after_a_reset() {
    let mut g = game();
    g.place_player(400.0, 0.0);
    // Put back on the road, then driven: it goes forward, the player
    // at the wheel.
    g.reset_player();
    assert!(matches!(g.player().role, Role::Player));
    g.keys.up = true;
    run(&mut g, 2.0);
    let v = &g.player().vehicle;
    assert!(v.speed() > 8.0 && v.gear >= 1, "going {} m/s in gear {}", v.speed(), v.gear);
    // Let go and put back again: the same car stands where it was put.
    g.keys = Keys::default();
    let id = g.player().id;
    g.reset_player();
    assert_eq!(g.player().id, id);
    let at = g.player().vehicle.pos;
    run(&mut g, 2.0);
    assert!(g.player().vehicle.pos.distance(at) < 0.05, "it rolled {} m", g.player().vehicle.pos.distance(at));
}

#[test]
fn the_clock_counts_steps_and_the_pictures_time_wraps_unseen() {
    let mut g = game();
    run(&mut g, 2.5);
    assert_eq!(g.clock(), g.steps() as f64 / 120.0);
    // Hours on, the light bars flash as they did, a whole number of
    // bursts later.
    let t = 70.0 * 3600.0;
    for k in 0..64 {
        // (Clear of the flashes' edges.)
        let dt = (f64::from(k) + 0.5) / 64.0;
        assert_eq!(light_bar(t + dt), light_bar(dt), "{dt}");
    }
    assert_eq!(crate::render::shader_time(crate::render::TIME_WRAP * 3.0 + 0.25), 0.25);
}

#[test]
fn a_parked_car_stays_put() {
    let mut g = game();
    // Stopping from speed on its brakes, then held on them.
    let mut car = Car::on_road(&g.world, Kind::Saloon, 300.0, 5.7, false, 12.0);
    car.role = Role::Parked;
    let id = g.add_car(car);
    run(&mut g, 8.0);
    let i = g.index(id).unwrap();
    let at = g.cars[i].vehicle.pos;
    run(&mut g, 4.0);
    let v = &g.cars[i].vehicle;
    assert!(v.pos.distance(at) < 0.05 && v.gear >= 1, "a parked car moved {} m", v.pos.distance(at));
}

#[test]
fn taking_a_car_off_leaves_the_others_and_what_refers_to_them_right() {
    let mut g = game();
    g.start_traffic();
    let me = g.player().id;
    // A suspect, a police car after it, and another car between them
    // in the list.
    let s = g.player().place(&g.world).0;
    let mut suspect = Car::on_road(&g.world, Kind::Coupe, s + 60.0, 2.1, false, 20.0);
    suspect.role = Role::Suspect(Suspect::new(2.1, 0.9, 0.3, me, 3));
    let suspect = g.add_car(suspect);
    let other = g.add_car(Car::on_road(&g.world, Kind::Van, s + 300.0, 5.7, false, 0.0));
    let mut unit = Car::on_road(&g.world, Kind::Police, s - 20.0, 5.7, false, 20.0);
    unit.role = Role::Police(Police::new(5.7, suspect, 1.0));
    let unit = g.add_car(unit);
    g.set_autopilot(true, Some(suspect));
    run(&mut g, 1.0);
    // A crash this frame naming the car taken off.
    let impact = Impact { point: Vec3::ZERO, normal: Vec2::X, speed: 6.0, impulse: 100.0, slide: 0.0 };
    g.events.push(Event::Crash { a: other, b: Some(unit), impact });
    let before = g.cars.len();
    g.remove_car(other);
    assert_eq!(g.cars.len(), before - 1);
    assert!(g.index(other).is_none() && g.car(other).is_none());
    // The others are where their numbers say.
    for id in [me, suspect, unit] {
        assert_eq!(g.car(id).map(|c| c.id), Some(id));
    }
    assert_eq!(g.player().id, me);
    // What follows the game hears of the crash, and finds a car gone.
    let mut sound = crate::sound::Sound::new();
    let mut effects = crate::effects::Effects::new();
    let _ = sound.update(&g, 1.0, 1.0 / 60.0);
    effects.update(&g, g.camera.eye, 1.0 / 60.0);
    // Taking the suspect off: those after it drive on, finding it gone.
    g.remove_car(suspect);
    for _ in 0..240 {
        g.update(STEP);
        let _ = sound.update(&g, 1.0, STEP);
    }
    assert!(g.car(unit).is_some() && g.cars.iter().all(|c| c.vehicle.pos.is_finite()));
    // New cars never take a number that was given.
    let new = g.add_car(Car::on_road(&g.world, Kind::Saloon, s + 500.0, 2.1, false, 0.0));
    assert!(![me, suspect, other, unit].contains(&new));
}
