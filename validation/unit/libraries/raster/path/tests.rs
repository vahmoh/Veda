// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `raster::path`.

use super::*;
use alloc::vec;

#[test]
fn builder_semantics() {
    let mut p = Path::new();
    p.line_to(1.0, 2.0); // acts as move_to
    p.line_to(3.0, 4.0);
    p.close();
    p.line_to(5.0, 6.0); // re-opens at (1, 2)
    assert_eq!(p.verbs(), &[Verb::MoveTo, Verb::LineTo, Verb::Close, Verb::MoveTo, Verb::LineTo]);
    assert_eq!(p.points()[2], Point::new(1.0, 2.0));
    p.move_to(0.0, 0.0);
    p.move_to(7.0, 7.0); // collapses
    assert_eq!(p.verbs().iter().filter(|v| **v == Verb::MoveTo).count(), 3);
    assert_eq!(p.current_point(), Some(Point::new(7.0, 7.0)));
    let els: Vec<PathEl> = p.iter().collect();
    assert_eq!(els.len(), 6);
}

#[test]
fn shapes_and_bounds() {
    let mut p = Path::new();
    p.rounded_rect(10.0, 20.0, 100.0, 50.0, [10.0, 0.0, 40.0, 30.0]);
    let b = p.bounds().unwrap();
    assert_eq!((b.x0, b.y0, b.x1, b.y1), (10.0, 20.0, 110.0, 70.0));
    let mut c = Path::new();
    c.circle(0.0, 0.0, 5.0);
    let b = c.bounds().unwrap();
    assert!((b.x0 + 5.0).abs() < 1e-5 && (b.y1 - 5.0).abs() < 1e-5);
    let mut a = Path::new();
    a.arc(0.0, 0.0, 10.0, 0.0, core::f32::consts::PI);
    let last = a.points().last().unwrap();
    assert!((last.x + 10.0).abs() < 1e-4 && last.y.abs() < 1e-4);
    assert_eq!(a.verbs().len(), 3); // move + 2 quarter arcs
}

/// How [`Path::embolden`] moves the points of one closed polygon, written
/// out plainly: each point by its nearest different neighbours.
fn embolden_reference(pts: &[Point], strength: f32) -> Vec<Point> {
    let n = pts.len();
    let area: f64 =
        (0..n).map(|i| pts[i].x as f64 * pts[(i + 1) % n].y as f64 - pts[(i + 1) % n].x as f64 * pts[i].y as f64).sum();
    let sign = if area > 0.0 { 1.0 } else { -1.0 };
    let mut out = pts.to_vec();
    for i in 0..n {
        let p = pts[i];
        let prev = (1..n).map(|k| pts[(i + n - k) % n]).find(|&q| q != p);
        let next = (1..n).map(|k| pts[(i + k) % n]).find(|&q| q != p);
        let (Some(prev), Some(next)) = (prev, next) else { continue };
        let (ui, uo) = ((p - prev).normalize().unwrap(), (next - p).normalize().unwrap());
        let mut shift = Point::new(ui.y, -ui.x) * sign + Point::new(uo.y, -uo.x) * sign;
        let d = 1.0 + ui.dot(uo);
        if d > 1e-3 {
            shift = shift * (1.0 / d);
        }
        if shift.length_squared() > 4.0 {
            shift = shift * (2.0 / libm::sqrtf(shift.length_squared()));
        }
        out[i] = p + shift * (strength * 0.5);
    }
    out
}

#[test]
fn repeated_points_move_with_their_neighbours() {
    let corners = [Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(12.0, 7.0), Point::new(3.0, 9.0)];
    // Every corner repeated from once to four times, the run of the first
    // also split across the contour's start.
    for repeats in [[1, 1, 1, 1], [2, 1, 3, 1], [4, 4, 1, 2], [1, 3, 3, 3]] {
        for rotate in 0..4 {
            let mut pts: Vec<Point> =
                corners.iter().zip(repeats).flat_map(|(&c, k)| core::iter::repeat_n(c, k)).collect();
            let turn = rotate.min(pts.len() - 1);
            pts.rotate_left(turn);
            let mut p = Path::new();
            p.polygon(&pts);
            p.embolden(2.0, 2.0);
            assert_eq!(p.points(), &embolden_reference(&pts, 2.0)[..], "{repeats:?} rotated {rotate}");
        }
    }
}

#[test]
fn emboldening_a_contour_of_one_point_repeated_takes_one_pass() {
    // Malformed glyphs may repeat a point any number of times: each run
    // is walked once (walked from every point, this took a minute).
    let started = std::time::Instant::now();
    let mut pts = alloc::vec![Point::new(5.0, 5.0); 200_000];
    pts.extend([Point::new(9.0, 5.0), Point::new(9.0, 9.0)]);
    let mut p = Path::new();
    p.polygon(&pts);
    p.embolden(1.0, 1.0);
    let moved = p.points()[0];
    assert!(moved != Point::new(5.0, 5.0) && moved.is_finite());
    assert!(p.points()[..200_000].iter().all(|&q| q == moved));
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    // A contour of one point alone stays where it is.
    let mut q = Path::new();
    q.polygon(&alloc::vec![Point::new(1.0, 2.0); 1000]);
    q.rect(10.0, 10.0, 5.0, 5.0);
    q.embolden(1.0, 1.0);
    assert!(q.points()[..1000].iter().all(|&r| r == Point::new(1.0, 2.0)));
}

#[test]
fn embolden_grows_square() {
    let mut p = Path::new();
    p.polygon(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0), Point::new(0.0, 10.0)]);
    p.embolden(2.0, 2.0);
    let b = p.bounds().unwrap();
    assert!((b.x0 + 1.0).abs() < 1e-5 && (b.x1 - 11.0).abs() < 1e-5);
    assert!((b.y0 + 1.0).abs() < 1e-5 && (b.y1 - 11.0).abs() < 1e-5);
    // Reversed orientation must also grow.
    let mut q = Path::new();
    let mut pts = vec![Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0), Point::new(0.0, 10.0)];
    pts.reverse();
    q.polygon(&pts);
    q.embolden(2.0, 0.0);
    let b = q.bounds().unwrap();
    assert!((b.x0 + 1.0).abs() < 1e-5 && (b.x1 - 11.0).abs() < 1e-5 && b.y0.abs() < 1e-5);
}
