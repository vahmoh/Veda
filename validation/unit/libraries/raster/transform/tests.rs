// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `raster::transform`.

use super::*;

fn near(p: Point, x: f32, y: f32) -> bool {
    (p.x - x).abs() < 1e-4 && (p.y - y).abs() < 1e-4
}

#[test]
fn compose_and_invert() {
    let t = Transform::scale(2.0, 3.0).then_translate(10.0, 20.0);
    assert!(near(t.apply(Point::new(1.0, 1.0)), 12.0, 23.0));
    let r = Transform::rotate(core::f32::consts::FRAC_PI_2);
    // +x turns towards +y.
    assert!(near(r.apply(Point::new(1.0, 0.0)), 0.0, 1.0));
    let m = Transform::translate(5.0, 0.0).multiply(&Transform::scale(2.0, 2.0));
    // multiply: scale first, then translate.
    assert!(near(m.apply(Point::new(1.0, 1.0)), 7.0, 2.0));
    let full = t.then(&r).then_rotate(0.3).then_scale(0.5, 4.0);
    let inv = full.invert().unwrap();
    let p = Point::new(3.5, -7.25);
    let q = inv.apply(full.apply(p));
    assert!(near(q, p.x, p.y));
    assert!(Transform::scale(0.0, 1.0).invert().is_none());
    let ra = Transform::rotate_about(core::f32::consts::PI, 10.0, 10.0);
    assert!(near(ra.apply(Point::new(11.0, 10.0)), 9.0, 10.0));
}

#[test]
fn max_scale() {
    assert!((Transform::scale(2.0, 3.0).max_scale() - 3.0).abs() < 1e-5);
    assert!((Transform::rotate(0.7).then_scale(5.0, 5.0).max_scale() - 5.0).abs() < 1e-4);
    assert!((Transform::IDENTITY.max_scale() - 1.0).abs() < 1e-6);
}
