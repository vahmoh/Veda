// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::vehicle`.

use super::*;

fn flat(_: Vec3) -> Ground {
    Ground { height: 0.0, normal: Vec3::Y, grip: 1.0 }
}

/// Drives with `c` for `secs`, calling `each` every step.
fn drive(v: &mut Vehicle, c: Controls, secs: f32, mut each: impl FnMut(&Vehicle, f32)) {
    let dt = 1.0 / 120.0;
    let mut t = 0.0;
    while t < secs {
        v.step(&c, dt, &flat);
        t += dt;
        each(v, t);
        assert!(v.vel.x.is_finite() && v.vel.y.is_finite() && v.yaw.is_finite(), "the state went bad");
    }
}

/// Seconds from a standstill to 100 km/h flat out, with the engine at
/// `power`.
fn to_100(kind: Kind, power: f32) -> f32 {
    let mut v = Vehicle::new(kind, Vec3::ZERO, 0.0);
    v.power = power;
    let mut at = None;
    drive(&mut v, Controls { throttle: 1.0, ..Controls::default() }, 20.0, |v, t| {
        if at.is_none() && v.speed() >= 100.0 / 3.6 {
            at = Some(t);
        }
    });
    at.expect("never reached 100 km/h")
}

#[test]
fn the_interceptor_accelerates_brakes_and_tops_out_plausibly() {
    let mut v = Vehicle::new(Kind::Police, Vec3::ZERO, 0.0);
    let mut to_100 = None;
    let full = Controls { throttle: 1.0, ..Controls::default() };
    drive(&mut v, full, 60.0, |v, t| {
        if to_100.is_none() && v.speed() >= 100.0 / 3.6 {
            to_100 = Some(t);
        }
    });
    let to_100 = to_100.expect("never reached 100 km/h");
    let top = v.speed() * 3.6;
    std::println!("0-100 km/h in {to_100:.1} s, top speed {top:.0} km/h, gear {}", v.gear);
    assert!((3.0..6.0).contains(&to_100), "0-100 in {to_100} s");
    assert!((220.0..300.0).contains(&top), "top speed {top} km/h");
    // From 100 km/h to a stop.
    v.set_speed(100.0 / 3.6);
    let start = v.pos;
    let mut stopped = None;
    drive(&mut v, Controls { brake: 1.0, ..Controls::default() }, 6.0, |v, t| {
        if stopped.is_none() && v.speed() < 0.1 {
            stopped = Some((t, v.pos.distance(start)));
        }
    });
    let (t, d) = stopped.expect("never stopped");
    std::println!("100-0 km/h in {t:.1} s, {d:.0} m");
    assert!((25.0..50.0).contains(&d), "stopped in {d} m");
}

#[test]
fn more_power_accelerates_harder() {
    // The nitrous, and a held-back engine.
    let (normal, boosted, tired) = (to_100(Kind::Police, 1.0), to_100(Kind::Police, 1.5), to_100(Kind::Police, 0.7));
    std::println!("0-100 km/h in {normal:.2} s, {boosted:.2} s boosted, {tired:.2} s held back");
    assert!(boosted < normal * 0.85, "boosted {boosted} s, {normal} s without");
    assert!(tired > normal * 1.15, "held back {tired} s, {normal} s without");
}

#[test]
fn it_turns_and_holds_a_corner() {
    let mut v = Vehicle::new(Kind::Police, Vec3::ZERO, 0.0);
    v.set_speed(15.0);
    // A steady left turn at 15 m/s: the yaw rate is positive, the car
    // keeps its speed roughly and does not spin.
    let c = Controls { throttle: 0.35, steer: 0.6, ..Controls::default() };
    drive(&mut v, c, 6.0, |_, _| {});
    assert!(v.yaw_rate > 0.2, "yaw rate {}", v.yaw_rate);
    assert!(v.sideways().abs() < 3.0, "sliding at {} m/s", v.sideways());
    // Lateral acceleration within the tyres' grip.
    let lat = v.speed() * v.yaw_rate;
    assert!(lat < 1.3 * G, "{lat} m/s² sideways");
}

#[test]
fn the_handbrake_swings_the_tail() {
    let mut v = Vehicle::new(Kind::Police, Vec3::ZERO, 0.0);
    v.set_speed(20.0);
    let c = Controls { steer: 1.0, handbrake: true, ..Controls::default() };
    let mut most = 0.0f32;
    drive(&mut v, c, 1.2, |v, _| most = most.max(v.sideways().abs()));
    assert!(most > 3.0, "only {most} m/s sideways");
    // Let go, straighten up: it recovers.
    drive(&mut v, Controls { throttle: 0.5, ..Controls::default() }, 4.0, |_, _| {});
    assert!(v.sideways().abs() < 1.5, "still sliding at {}", v.sideways());
}

#[test]
fn straight_at_speed_it_stays_straight() {
    let mut v = Vehicle::new(Kind::Coupe, Vec3::ZERO, 0.3);
    v.set_speed(60.0);
    drive(&mut v, Controls { throttle: 1.0, ..Controls::default() }, 5.0, |_, _| {});
    assert!((v.yaw - 0.3).abs() < 0.01, "drifted to {}", v.yaw);
}

#[test]
fn the_brakes_hold_it_and_only_asking_reverses() {
    // Rolling, then held on the brakes: it stops and stays put, in a
    // forward gear.
    let mut v = Vehicle::new(Kind::Saloon, Vec3::ZERO, 0.0);
    v.set_speed(8.0);
    drive(&mut v, Controls { brake: 1.0, ..Controls::default() }, 6.0, |_, _| {});
    let stopped = v.pos;
    drive(&mut v, Controls { brake: 1.0, ..Controls::default() }, 6.0, |_, _| {});
    assert!(v.pos.distance(stopped) < 0.01 && v.speed() == 0.0, "crept {} m", v.pos.distance(stopped));
    assert!(v.gear >= 1);
    // Asked to reverse while rolling forward, the throttle brakes it
    // first; then it backs up.
    let mut w = Vehicle::new(Kind::Saloon, Vec3::ZERO, 0.0);
    w.set_speed(6.0);
    let back = Controls { throttle: 1.0, reverse: true, ..Controls::default() };
    let mut slowed = false;
    drive(&mut w, back, 4.0, |w, _| slowed |= w.gear > 0 && w.braking > 0.9);
    assert!(slowed && w.speed() < -1.0 && w.gear == -1, "reversing at {} in gear {}", w.speed(), w.gear);
    // And forward again.
    drive(&mut w, Controls { throttle: 1.0, ..Controls::default() }, 4.0, |_, _| {});
    assert!(w.speed() > 1.0 && w.gear >= 1);
}

#[test]
fn every_kind_drives_and_crashes_as_it_is_drawn() {
    for kind in Kind::ALL {
        let shape = kind.shape();
        let model = crate::carmodel::build(kind);
        let (yaw, pos) = (0.7, Vec3::new(3.0, 0.0, -2.0));
        let mut v = Vehicle::new(kind, pos, yaw);
        v.pitch = 0.02;
        let m = v.transform();
        // Its box is its body's: its corners are the drawn body's (in
        // car space, the mirrors and the police's push bar aside).
        let (lo, hi) = model.body.bounds();
        let ends = [Vec2::new(hi.x, hi.z), Vec2::new(lo.x, hi.z), Vec2::new(lo.x, lo.z)];
        let to_car = Pose { pitch: 0.0, ..Pose::of(&v) }.transform(v.chassis.middle).inverse();
        let [fl, fr, rr, _] = v.corners();
        for (corner, end) in [fl, fr, rr].into_iter().zip(ends) {
            let at = to_car.transform_point3(Vec3::new(corner.x, pos.y, corner.y));
            let off = (at.xz() - end).abs();
            assert!(
                off.x < 0.12 && off.y < 0.12,
                "{kind:?}: a corner at {} in car space, the body's at {end}",
                at.xz()
            );
        }
        assert!((v.chassis.half_length * 2.0 - shape.length).abs() < 1e-4);
        // Its wheels touch the road under its drawn tyres.
        for (w, at) in v.wheel_points().into_iter().zip(model.wheels) {
            let drawn = m.transform_point3(at - Vec3::Y * shape.wheel_radius).xz();
            assert!(w.distance(drawn) < 0.05, "{kind:?}: wheel at {w}, drawn at {drawn}");
        }
        assert_eq!(v.chassis.wheel_radius, shape.wheel_radius);
    }
}

#[test]
fn over_a_crest_it_flies_and_lands() {
    let mut v = Vehicle::new(Kind::Police, Vec3::ZERO, 0.0);
    v.set_speed(40.0);
    // A ramp up then a drop.
    let ramp = |p: Vec3| {
        let z = p.z;
        let h = if z < 20.0 { z * 0.15 } else { (3.0 - (z - 20.0) * 0.3).max(0.0) };
        let slope = if z < 20.0 {
            -0.15
        } else if h > 0.0 {
            0.3
        } else {
            0.0
        };
        Ground { height: h, normal: Vec3::new(0.0, 1.0, slope).normalize(), grip: 1.0 }
    };
    let mut flew = false;
    let dt = 1.0 / 120.0;
    for _ in 0..360 {
        v.step(&Controls { throttle: 0.5, ..Controls::default() }, dt, &ramp);
        flew |= v.airborne;
    }
    assert!(flew, "never left the ground");
    assert!(!v.airborne && v.pos.y.abs() < 0.01, "still in the air");
}
