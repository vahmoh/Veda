// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `raster::stroke`.

use super::*;
use crate::raster::{FillRule, Mask, Rasterizer};
use crate::transform::Transform;

fn area(path: &Path, w: u32, h: u32) -> f64 {
    let mut r = Rasterizer::new();
    r.set_tolerance(0.005);
    let m: Mask = r.render_mask(path, &Transform::IDENTITY, FillRule::NonZero, w, h);
    m.data.iter().map(|&v| v as f64 / 255.0).sum()
}

fn check(got: f64, expected: f64, what: &str) {
    assert!(((got - expected) / expected).abs() < 0.01, "{what}: {got} vs {expected}");
}

#[test]
fn line_caps() {
    let mut p = Path::new();
    p.line(20.0, 30.0, 80.0, 30.0);
    let pi = core::f64::consts::PI;
    let s = StrokeStyle::new(8.0);
    check(area(&stroke(&p, &s, 0.05), 100, 60), 60.0 * 8.0, "butt");
    let sq = s.with_cap(LineCap::Square);
    check(area(&stroke(&p, &sq, 0.05), 100, 60), 68.0 * 8.0, "square");
    let rd = s.with_cap(LineCap::Round);
    check(area(&stroke(&p, &rd, 0.05), 100, 60), 60.0 * 8.0 + pi * 16.0, "round");
    // Diagonal line keeps its area.
    let mut d = Path::new();
    d.line(10.0, 10.0, 70.0, 50.0);
    let len = (60.0f64 * 60.0 + 40.0 * 40.0).sqrt();
    check(area(&stroke(&d, &s, 0.05), 100, 60), len * 8.0, "diagonal");
}

#[test]
fn closed_square_joins() {
    let mut p = Path::new();
    p.rect(20.0, 20.0, 40.0, 40.0);
    let w = 6.0f64;
    let miter = StrokeStyle::new(w as f32);
    // Outer square 46x46 minus inner square 34x34.
    check(area(&stroke(&p, &miter, 0.05), 80, 80), 46.0 * 46.0 - 34.0 * 34.0, "miter");
    let bevel = miter.with_join(LineJoin::Bevel);
    let corner = 4.0 * (w / 2.0) * (w / 2.0) / 2.0;
    check(area(&stroke(&p, &bevel, 0.05), 80, 80), 46.0 * 46.0 - 34.0 * 34.0 - corner, "bevel");
    let round = miter.with_join(LineJoin::Round);
    let rounded = 4.0 * (w / 2.0) * (w / 2.0) * (1.0 - core::f64::consts::PI / 4.0);
    check(area(&stroke(&p, &round, 0.05), 80, 80), 46.0 * 46.0 - 34.0 * 34.0 - rounded, "round");
    // A wide stroke that swallows the hole: everything is covered.
    let mut q = Path::new();
    q.rect(40.0, 40.0, 40.0, 40.0);
    let fat = StrokeStyle::new(50.0);
    check(area(&stroke(&q, &fat, 0.05), 120, 120), 90.0 * 90.0, "fat");
}

#[test]
fn miter_limit_and_polyline() {
    // A sharp V: with a high limit the miter tip extends far, with limit 1 it is beveled.
    let mut p = Path::new();
    p.polyline(&[Point::new(10.0, 80.0), Point::new(40.0, 10.0), Point::new(70.0, 80.0)]);
    let s = StrokeStyle::new(6.0).with_miter_limit(10.0);
    let long = stroke(&p, &s, 0.05);
    let short = stroke(&p, &s.with_miter_limit(1.0), 0.05);
    let top_long = long.bounds().unwrap().y0;
    let top_short = short.bounds().unwrap().y0;
    assert!(top_long < top_short - 3.0, "{top_long} {top_short}");
    assert!(area(&long, 100, 100) > area(&short, 100, 100));
}

#[test]
fn curves_and_dots() {
    let mut c = Path::new();
    c.circle(50.0, 50.0, 30.0);
    let s = StrokeStyle::new(4.0);
    let pi = core::f64::consts::PI;
    check(area(&stroke(&c, &s, 0.02), 100, 100), pi * (32.0f64 * 32.0 - 28.0 * 28.0), "ring");
    let mut dot = Path::new();
    dot.move_to(10.0, 10.0);
    dot.line_to(10.0, 10.0);
    check(area(&stroke(&dot, &s.with_cap(LineCap::Round), 0.02), 20, 20), pi * 4.0, "round dot");
    check(area(&stroke(&dot, &s.with_cap(LineCap::Square), 0.02), 20, 20), 16.0, "square dot");
    assert!(stroke(&dot, &s, 0.02).is_empty());
    // Degenerate styles produce nothing.
    assert!(stroke(&c, &StrokeStyle::new(0.0), 0.1).is_empty());
    assert!(stroke(&c, &StrokeStyle::new(f32::NAN), 0.1).is_empty());
}

#[test]
fn hairpin_turn() {
    // Going forward and straight back must not leave holes.
    let mut p = Path::new();
    p.polyline(&[Point::new(10.0, 20.0), Point::new(60.0, 20.0), Point::new(30.0, 20.0)]);
    for join in [LineJoin::Miter, LineJoin::Round, LineJoin::Bevel] {
        let s = StrokeStyle::new(6.0).with_join(join);
        let a = area(&stroke(&p, &s, 0.05), 80, 40);
        let base = 50.0 * 6.0;
        assert!(a >= base * 0.99, "{join:?}: {a}");
    }
}
