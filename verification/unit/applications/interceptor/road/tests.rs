// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::road`.

use super::*;

/// A rounded square, 400 m a side.
fn square() -> Road {
    let c = |x: f32, z: f32, section| ControlPoint { x, z, y: 10.0, section };
    Road::new(&[
        c(0.0, 0.0, Section::City),
        c(200.0, -20.0, Section::City),
        c(400.0, 0.0, Section::Hills),
        c(420.0, 200.0, Section::Hills),
        c(400.0, 400.0, Section::Bridge),
        c(200.0, 420.0, Section::Bridge),
        c(0.0, 400.0, Section::Port),
        c(-20.0, 200.0, Section::Port),
    ])
}

#[test]
fn samples_are_evenly_spaced_round_the_loop() {
    let road = square();
    assert!(road.length() > 1300.0 && road.length() < 1700.0, "{}", road.length());
    for i in 0..road.len() as isize {
        let d = road.sample(i).pos.xz().distance(road.sample(i + 1).pos.xz());
        assert!((d - road.spacing()).abs() < 0.15, "step {i}: {d}");
    }
    assert!((road.spacing() - SPACING).abs() < 0.05);
}

#[test]
fn frames_are_orthonormal_and_right_is_to_the_right() {
    let road = square();
    for s in road.samples() {
        assert!((s.forward.length() - 1.0).abs() < 1e-3);
        assert!(s.forward.dot(s.right).abs() < 1e-3);
        assert!(s.up.y > 0.95);
        // Looking along +x, the right is +z (y up, right-handed).
        let flat = Vec3::new(s.forward.x, 0.0, s.forward.z).normalize();
        let r = Vec3::new(s.right.x, 0.0, s.right.z).normalize();
        assert!((flat.cross(Vec3::Y) - r).length() < 0.05);
    }
    // The square goes round clockwise seen from above (x right, z
    // down), so it turns right, mostly.
    let total: f32 = road.samples().iter().map(|s| s.curvature * road.spacing()).sum();
    assert!((total - core::f32::consts::TAU).abs() < 0.1, "total turning {total}");
}

#[test]
fn locate_finds_the_point_it_was_given() {
    let road = square();
    for k in 0..40 {
        let s = k as f32 * road.length() / 40.0 + 0.7;
        for lateral in [-12.0, -3.0, 0.0, 5.5, 9.0] {
            let p = road.point(s, lateral);
            for hint in [None, Some(road.locate(p, None).index)] {
                let at = road.locate(p, hint);
                assert!(road.delta(s, at.s).abs() < 0.3, "s {s} found {}", at.s);
                assert!((at.lateral - lateral).abs() < 0.3, "lateral {lateral} found {}", at.lateral);
                assert!((at.height - p.y).abs() < 0.05);
            }
        }
    }
    // A stale hint far away still finds it.
    let p = road.point(500.0, 2.0);
    let at = road.locate(p, Some(0));
    assert!(road.delta(500.0, at.s).abs() < 0.3);
}

#[test]
fn cross_sections_blend_between_sections() {
    let road = square();
    let walls: Vec<f32> = road.samples().iter().map(|s| s.wall).collect();
    for w in walls.windows(2) {
        assert!((w[0] - w[1]).abs() < 0.5, "a step in the walls: {w:?}");
    }
    // The bridge is divided, the city is not.
    assert!(road.samples().iter().any(|s| s.section == Section::Bridge && s.median > 0.99));
    assert!(road.samples().iter().any(|s| s.section == Section::City && s.median < 0.01));
}

#[test]
fn delta_and_wrap() {
    let road = square();
    let l = road.length();
    assert!((road.wrap(-1.0) - (l - 1.0)).abs() < 1e-3);
    assert!((road.delta(l - 5.0, 5.0) - 10.0).abs() < 1e-3);
    assert!((road.delta(5.0, l - 5.0) + 10.0).abs() < 1e-3);
    assert_eq!(Road::lane_center(0, 1.0), MEDIAN + LANE_WIDTH * 0.5);
    assert!(Road::lane_center(1, -1.0) < -5.0);
}
