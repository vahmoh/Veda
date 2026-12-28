// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::driver`.

use super::*;
use crate::carmodel::Kind;
use crate::game::CarId;
use crate::vehicle::Ground;
use crate::world::World;

#[test]
fn a_driver_stuck_backs_out() {
    let world = World::new();
    let road = &world.road;
    let s = 400.0;
    let (p, f, r, _) = road.frame(s);
    let mut car = Vehicle::new(Kind::Saloon, p + r * 2.1, libm::atan2f(f.x, f.z));
    let place = Place { id: CarId(1), s, lateral: 2.1, along: 0.0, dir: 1.0, length: 4.6, siren: false };
    let mut pilot = Pilot::new(2.1);
    let dt = 1.0 / 120.0;
    // Wanting to go and going nowhere (held against something), it
    // backs out: in reverse, on the throttle.
    let mut c = Controls::default();
    for _ in 0..240 {
        c = pilot.drive(road, &car, &place, 2.1, 10.0, 6.5, 1.4, dt);
        if c.reverse {
            break;
        }
    }
    assert!(c.reverse && c.throttle > 0.5 && c.brake == 0.0, "{c:?}");
    let flat = |_: Vec3| Ground { height: 0.0, normal: Vec3::Y, grip: 1.0 };
    for _ in 0..120 {
        let c = pilot.drive(road, &car, &place, 2.1, 10.0, 6.5, 1.4, dt);
        car.step(&c, dt, &flat);
    }
    assert!(car.speed() < -0.5 && car.gear == -1, "going {} m/s in gear {}", car.speed(), car.gear);
}
