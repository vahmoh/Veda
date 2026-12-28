// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::physics`.

use super::*;
use crate::carmodel::Kind;
use crate::vehicle::Controls;

#[test]
fn a_rear_corner_hit_spins_the_car() {
    // b drives along +z; a, alongside on its left with its nose by b's
    // rear wheel, steers into b's rear quarter: b turns (a PIT).
    let mut b = Vehicle::new(Kind::Coupe, Vec3::new(0.0, 0.0, 10.0), 0.0);
    b.set_speed(25.0);
    let mut a = Vehicle::new(Kind::Police, Vec3::new(2.8, 0.0, 6.5), -0.3);
    a.set_speed(26.0);
    let flat = |_: Vec3| Ground { height: 0.0, normal: Vec3::Y, grip: 1.0 };
    let mut hit = None;
    for _ in 0..120 {
        a.step(&Controls::default(), 1.0 / 120.0, &flat);
        b.step(&Controls::default(), 1.0 / 120.0, &flat);
        if let Some(i) = collide_cars(&mut a, &mut b) {
            hit.get_or_insert(i);
        }
    }
    let hit = hit.expect("they never touched");
    assert!(hit.speed > 1.0, "closing at {}", hit.speed);
    assert!(b.yaw_rate.abs() > 0.3 || (b.yaw - 0.0).abs() > 0.3, "b did not turn: yaw {} rate {}", b.yaw, b.yaw_rate);
}

#[test]
fn walls_hold_cars_and_bounce_them() {
    let world = World::new();
    let road = &world.road;
    // A car driving straight at the wall from the middle of the road.
    let s = 400.0;
    let (p, f, r, _) = road.frame(s);
    let yaw_out = libm::atan2f(r.x, r.z);
    let mut v = Vehicle::new(Kind::Police, p + r * 5.0, yaw_out);
    v.set_speed(15.0);
    let mut hint = road.locate(v.pos, None).index;
    let mut crashed = false;
    for _ in 0..240 {
        let g = |q: Vec3| world.ground(q, hint);
        v.step(&Controls::default(), 1.0 / 120.0, &g);
        crashed |= collide_walls(&world, &mut v, hint).is_some();
        hint = road.locate(v.pos, Some(hint)).index;
    }
    assert!(crashed, "it never reached the wall");
    let at = road.locate(v.pos, Some(hint));
    let (_, wall) = road.widths(at.s);
    assert!(at.lateral.abs() < wall, "through the wall: {}", at.lateral);
    let _ = f;
}

#[test]
fn two_corners_in_a_wall_push_the_car_out_once() {
    // Nose first into the wall of a straight, both front corners 20 cm
    // into it: it comes back to the wall, not twice as far.
    let world = World::new();
    let road = &world.road;
    let s = (0..road.len())
        .map(|i| i as f32 * road.spacing())
        .find(|&s| {
            (-30..=30).all(|d| road.curvature(s + d as f32).abs() < 2e-4)
                && (-30..=30).all(|d| !road.divided(s + d as f32))
        })
        .expect("a straight");
    let (p, _, r, _) = road.frame(s);
    let (_, wall) = road.widths(s);
    let mut v = Vehicle::new(Kind::Police, p, libm::atan2f(r.x, r.z));
    let reach = v.chassis.middle + v.chassis.half_length;
    v.pos = p + r * (wall + 0.2 - reach);
    let hint = road.locate(v.pos, None).index;
    let deepest = |v: &Vehicle| {
        let lateral = |c: &Vec2| road.locate(Vec3::new(c.x, v.pos.y, c.y), Some(hint)).lateral;
        v.corners().iter().map(lateral).fold(f32::MIN, f32::max)
    };
    assert!((deepest(&v) - (wall + 0.2)).abs() < 0.02, "{} into a wall at {wall}", deepest(&v));
    assert!(collide_walls(&world, &mut v, hint).is_none(), "standing, it hit nothing");
    assert!((deepest(&v) - wall).abs() < 0.02, "pushed out to {} from a wall at {wall}", deepest(&v));
}
