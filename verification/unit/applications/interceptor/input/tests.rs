// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::input`.

use super::*;

#[test]
fn keys_ramp_in_and_out() {
    let mut d = Driver::default();
    let k = Keys { up: true, left: true, ..Keys::default() };
    let c = d.update(k, 0.0, 0.05);
    assert!(c.throttle > 0.1 && c.throttle < 0.5);
    assert!(c.steer > 0.0 && c.steer < 0.5);
    for _ in 0..20 {
        d.update(k, 0.0, 0.05);
    }
    let c = d.update(k, 0.0, 0.05);
    assert_eq!((c.throttle, c.steer), (1.0, 1.0));
    // Let go: it centres within a fifth of a second.
    let mut c = c;
    for _ in 0..4 {
        c = d.update(Keys::default(), 0.0, 0.05);
    }
    assert_eq!(c.steer, 0.0);
    assert_eq!(c.throttle, 0.0);
}

#[test]
fn down_brakes_then_backs_up_and_up_goes_forward_again() {
    let mut d = Driver::default();
    let down = Keys { down: true, ..Keys::default() };
    // Rolling forward: the brakes.
    let c = (0..10).fold(Controls::default(), |_, _| d.update(down, 10.0, 0.05));
    assert!(!c.reverse && c.brake == 1.0 && c.throttle == 0.0, "{c:?}");
    // Stopped: backing up.
    let c = (0..10).fold(c, |_, _| d.update(down, 0.0, 0.05));
    assert!(c.reverse && c.throttle == 1.0 && c.brake == 0.0, "{c:?}");
    // Up while still rolling back brakes; stopped, it goes forward.
    let up = Keys { up: true, ..Keys::default() };
    let c = (0..10).fold(c, |_, _| d.update(up, -3.0, 0.05));
    assert!(c.reverse && c.brake == 1.0 && c.throttle == 0.0, "{c:?}");
    let c = (0..10).fold(c, |_, _| d.update(up, 0.0, 0.05));
    assert!(!c.reverse && c.throttle == 1.0, "{c:?}");
}

#[test]
fn the_keyboard_backs_a_car_up() {
    use crate::prelude::*;
    use crate::vehicle::{Ground, Vehicle};
    let flat = |_: Vec3| Ground { height: 0.0, normal: Vec3::Y, grip: 1.0 };
    let mut v = Vehicle::new(crate::carmodel::Kind::Police, Vec3::ZERO, 0.0);
    v.set_speed(10.0);
    let mut d = Driver::default();
    let down = Keys { down: true, ..Keys::default() };
    for _ in 0..(5.0 * 120.0) as usize {
        let c = d.update(down, v.speed(), 1.0 / 120.0);
        v.step(&c, 1.0 / 120.0, &flat);
    }
    assert!(v.speed() < -2.0 && v.gear == -1, "going {} m/s in gear {}", v.speed(), v.gear);
}
