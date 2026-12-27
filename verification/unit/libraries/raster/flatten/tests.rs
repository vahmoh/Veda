// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `raster::flatten`.

use super::*;
use alloc::vec::Vec;

fn dist_to_polyline(p: Point, poly: &[Point]) -> f32 {
    let mut best = f32::MAX;
    for w in poly.windows(2) {
        let (a, b) = (w[0], w[1]);
        let ab = b - a;
        let t = if ab.length_squared() > 0.0 { ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
        best = best.min((a + ab * t - p).length());
    }
    best
}

#[test]
fn cubic_within_tolerance() {
    let (p0, p1, p2, p3) =
        (Point::new(0.0, 0.0), Point::new(30.0, 100.0), Point::new(170.0, -60.0), Point::new(200.0, 40.0));
    for &tol in &[0.05f32, 0.2, 1.0] {
        let mut poly = Vec::from([p0]);
        flatten_cubic(p0, p1, p2, p3, tol, &mut |p| poly.push(p));
        assert_eq!(*poly.last().unwrap(), p3);
        for i in 0..=1000 {
            let t = i as f32 / 1000.0;
            let mt = 1.0 - t;
            let q = p0 * (mt * mt * mt) + p1 * (3.0 * mt * mt * t) + p2 * (3.0 * mt * t * t) + p3 * (t * t * t);
            assert!(dist_to_polyline(q, &poly) <= tol * 1.01 + 1e-3, "tol {tol} t {t}");
        }
    }
}

#[test]
fn quad_within_tolerance_and_degenerate() {
    let (p0, p1, p2) = (Point::new(0.0, 0.0), Point::new(50.0, 80.0), Point::new(100.0, 0.0));
    let mut poly = Vec::from([p0]);
    flatten_quad(p0, p1, p2, 0.2, &mut |p| poly.push(p));
    for i in 0..=500 {
        let t = i as f32 / 500.0;
        let mt = 1.0 - t;
        let q = p0 * (mt * mt) + p1 * (2.0 * mt * t) + p2 * (t * t);
        assert!(dist_to_polyline(q, &poly) <= 0.21);
    }
    // A straight "curve" is a single segment; NaN does not explode.
    assert_eq!(quad_segments(p0, Point::new(50.0, 0.0), p2, 0.2), 1);
    assert_eq!(cubic_segments(p0, Point::new(f32::NAN, 0.0), p2, p2, 0.2), 1);
    assert_eq!(cubic_segments(p0, Point::new(1e30, 0.0), p2, p2, 0.2), MAX_SEGMENTS);
}
