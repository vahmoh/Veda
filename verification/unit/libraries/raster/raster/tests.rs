// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `raster::raster`.

use super::*;
use alloc::vec;

fn total(mask: &Mask) -> f64 {
    mask.data.iter().map(|&v| v as f64 / 255.0).sum()
}

fn rel_err(a: f64, b: f64) -> f64 {
    ((a - b) / b).abs()
}

fn fill(path: &Path, t: &Transform, rule: FillRule, w: u32, h: u32) -> Mask {
    Rasterizer::new().render_mask(path, t, rule, w, h)
}

#[test]
fn axis_aligned_rect_exact() {
    let mut p = Path::new();
    p.rect(10.25, 20.5, 30.0, 15.75);
    let m = fill(&p, &Transform::IDENTITY, FillRule::NonZero, 64, 64);
    assert!(rel_err(total(&m), 30.0 * 15.75) < 0.002, "area {}", total(&m));
    assert_eq!(m.get(20, 30), 255);
    assert_eq!(m.get(5, 5), 0);
    assert_eq!(m.get(41, 30), 0);
    // Left column is 75% covered, top row 50%, bottom row (y=36) 25%.
    assert!((m.get(10, 30) as i32 - 191).abs() <= 1, "{}", m.get(10, 30));
    assert!((m.get(20, 20) as i32 - 128).abs() <= 1, "{}", m.get(20, 20));
    assert!((m.get(20, 36) as i32 - 64).abs() <= 1, "{}", m.get(20, 36));
    // Corner pixel: 0.75 * 0.5.
    assert!((m.get(10, 20) as i32 - 96).abs() <= 1, "{}", m.get(10, 20));
    // Half-pixel square.
    let mut q = Path::new();
    q.rect(0.5, 0.0, 1.0, 1.0);
    let m = fill(&q, &Transform::IDENTITY, FillRule::NonZero, 4, 1);
    assert_eq!(&m.data[..], &[128, 128, 0, 0]);
}

#[test]
fn rotated_squares() {
    for i in 0..24 {
        let angle = i as f32 * 0.27;
        let mut p = Path::new();
        p.rect(-10.0, -10.0, 20.0, 20.0);
        let t = Transform::rotate(angle).then_translate(32.3, 31.7);
        let m = fill(&p, &t, FillRule::NonZero, 64, 64);
        assert!(rel_err(total(&m), 400.0) < 0.003, "angle {angle}: {}", total(&m));
        assert_eq!(m.get(32, 32), 255);
    }
    // Thin rotated sliver: the area must still be exact.
    let mut p = Path::new();
    p.rect(0.0, 0.0, 50.0, 0.3);
    let t = Transform::rotate(0.4).then_translate(5.0, 5.0);
    let m = fill(&p, &t, FillRule::NonZero, 64, 64);
    assert!(rel_err(total(&m), 15.0) < 0.01, "{}", total(&m));
}

#[test]
fn circles() {
    for &r in &[1.5f32, 4.0, 10.25, 30.0] {
        let mut p = Path::new();
        p.circle(32.4, 32.2, r);
        let expected = core::f64::consts::PI * (r as f64) * (r as f64);
        let perimeter = 2.0 * core::f64::consts::PI * r as f64;
        // Flattening places the polyline inside the curve, at most `tolerance` away: the area
        // may be smaller by up to ~2/3 * perimeter * tolerance, never noticeably larger.
        for &tol in &[0.2f32, 0.05, 0.01] {
            let mut ras = Rasterizer::new();
            ras.set_tolerance(tol);
            let a = total(&ras.render_mask(&p, &Transform::IDENTITY, FillRule::NonZero, 64, 64));
            let max_loss = perimeter * tol as f64 * 0.67 + expected * 0.003;
            assert!(a <= expected * 1.003 && expected - a <= max_loss, "r {r} tol {tol}: {a} vs {expected}");
        }
    }
}

#[test]
fn fill_rules_on_overlaps() {
    let mut p = Path::new();
    p.rect(10.0, 10.0, 30.0, 30.0);
    p.rect(25.0, 25.0, 30.0, 30.0);
    let nz = fill(&p, &Transform::IDENTITY, FillRule::NonZero, 64, 64);
    let eo = fill(&p, &Transform::IDENTITY, FillRule::EvenOdd, 64, 64);
    assert!(rel_err(total(&nz), 1575.0) < 0.001);
    assert!(rel_err(total(&eo), 1350.0) < 0.001);
    assert_eq!(nz.get(30, 30), 255);
    assert_eq!(eo.get(30, 30), 0);
    // Opposite orientation: the overlap cancels under the non-zero rule too.
    let mut q = Path::new();
    q.rect(10.0, 10.0, 30.0, 30.0);
    q.polygon(&[Point::new(25.0, 25.0), Point::new(25.0, 55.0), Point::new(55.0, 55.0), Point::new(55.0, 25.0)]);
    let nz = fill(&q, &Transform::IDENTITY, FillRule::NonZero, 64, 64);
    assert_eq!(nz.get(30, 30), 0);
    // Overlapping glyph-like contours (a plus sign from two bars, a stem through a bowl):
    // the union is filled without holes or seams under the non-zero rule.
    let mut plus = Path::new();
    plus.rect(5.3, 17.6, 30.0, 6.2);
    plus.rect(17.4, 4.9, 5.8, 30.0);
    let m = fill(&plus, &Transform::IDENTITY, FillRule::NonZero, 40, 40);
    let union = 30.0 * 6.2 + 5.8 * 30.0 - 6.2 * 5.8;
    assert!(rel_err(total(&m), union) < 0.003, "{} vs {union}", total(&m));
    assert_eq!(m.get(20, 20), 255);
    assert_eq!(m.get(18, 20), 255);
    let mut bowl = Path::new();
    bowl.circle(20.0, 20.0, 10.0);
    bowl.rect(8.0, 2.0, 4.0, 36.0); // stem overlapping the bowl's left side
    let m = fill(&bowl, &Transform::IDENTITY, FillRule::NonZero, 40, 40);
    for y in 3..37 {
        assert_eq!(m.get(9, y), 255, "stem pixel at y {y}");
    }
    assert_eq!(m.get(14, 20), 255);
    // An identical contour drawn twice keeps a solid interior (edge pixels where coincident
    // edges overlap can become slightly heavier, as with FreeType's area accumulation).
    let mut a = Path::new();
    a.circle(20.0, 20.0, 9.3);
    let once = fill(&a, &Transform::IDENTITY, FillRule::NonZero, 40, 40);
    let a2 = {
        let mut b = a.clone();
        b.append(&a);
        b
    };
    let twice = fill(&a2, &Transform::IDENTITY, FillRule::NonZero, 40, 40);
    for (o, t) in once.data.iter().zip(&twice.data) {
        assert!(*t >= *o && (*o != 255 || *t == 255));
    }
}

#[test]
fn star_even_odd_has_hole() {
    let mut p = Path::new();
    let pts: Vec<Point> = (0..5)
        .map(|i| {
            let a = -core::f32::consts::FRAC_PI_2 + i as f32 * 4.0 * core::f32::consts::PI / 5.0;
            let (s, c) = libm::sincosf(a);
            Point::new(50.0 + 40.0 * c, 50.0 + 40.0 * s)
        })
        .collect();
    p.polygon(&pts);
    let nz = fill(&p, &Transform::IDENTITY, FillRule::NonZero, 100, 100);
    let eo = fill(&p, &Transform::IDENTITY, FillRule::EvenOdd, 100, 100);
    assert_eq!(nz.get(50, 50), 255);
    assert_eq!(eo.get(50, 50), 0);
    assert_eq!(eo.get(50, 20), 255);
    assert!(total(&nz) > total(&eo));
}

/// Renders `path` into a large reference mask and into a small mask shifted so that the shape
/// crosses every border; the overlapping pixels must agree.
#[test]
fn clipping_matches_unclipped_reference() {
    let mut p = Path::new();
    p.circle(0.0, 0.0, 30.0);
    p.rect(-35.0, -5.0, 70.0, 10.0);
    p.cubic_to(80.0, -60.0, -70.0, 90.0, 10.0, 40.0);
    let reference = fill(&p, &Transform::translate(100.0, 100.0), FillRule::EvenOdd, 200, 200);
    let mut r = Rasterizer::new();
    // Integral offsets so that small-mask pixels map exactly onto reference pixels.
    for &(ox, oy) in &[(-5i32, -7i32), (40, 3), (10, 45), (-20, 30), (12, 12), (31, 31), (-29, -29)] {
        let m = r.render_mask(&p, &Transform::translate(ox as f32, oy as f32), FillRule::EvenOdd, 32, 32);
        for y in 0..32i32 {
            for x in 0..32i32 {
                let (rx, ry) = (x + 100 - ox, y + 100 - oy);
                let expect = reference.get(rx as u32, ry as u32);
                let got = m.get(x as u32, y as u32);
                assert!(
                    (expect as i32 - got as i32).abs() <= 1,
                    "offset ({ox},{oy}) pixel ({x},{y}): {got} vs {expect}"
                );
            }
        }
    }
}

#[test]
fn clipped_rect_areas() {
    let mut p = Path::new();
    p.rect(-50.0, -50.0, 60.5, 60.5); // up to (10.5, 10.5)
    let m = fill(&p, &Transform::IDENTITY, FillRule::NonZero, 32, 32);
    assert!(rel_err(total(&m), 110.25) < 0.001);
    let mut q = Path::new();
    q.rect(25.5, 20.25, 100.0, 100.0);
    let m = fill(&q, &Transform::IDENTITY, FillRule::NonZero, 32, 32);
    assert!(rel_err(total(&m), 6.5 * 11.75) < 0.001);
    // Entirely outside on each side.
    for (x, y) in [(-200.0, 0.0), (200.0, 0.0), (0.0, -200.0), (0.0, 200.0)] {
        let mut s = Path::new();
        s.rect(x, y, 30.0, 30.0);
        let m = fill(&s, &Transform::IDENTITY, FillRule::NonZero, 32, 32);
        assert!(m.data.iter().all(|&v| v == 0));
    }
    // A shape covering the whole target.
    let mut s = Path::new();
    s.rect(-1000.0, -1000.0, 3000.0, 3000.0);
    let m = fill(&s, &Transform::IDENTITY, FillRule::NonZero, 32, 32);
    assert!(m.data.iter().all(|&v| v == 255));
}

#[test]
fn spans_are_ordered_and_solid_interiors() {
    let mut p = Path::new();
    p.rounded_rect(3.3, 2.7, 90.0, 60.0, [12.0; 4]);
    let mut r = Rasterizer::new();
    let mut last = (0u32, 0u32);
    let mut solid = 0;
    let mut first = true;
    r.fill(&p, &Transform::IDENTITY, FillRule::NonZero, (100, 70), |s| {
        assert!(s.len > 0 && s.x + s.len <= 100 && s.y < 70);
        if let Coverage::Mask(m) = s.coverage {
            assert_eq!(m.len() as u32, s.len);
        }
        if let Coverage::Solid(v) = s.coverage {
            assert!(v > 0);
            if v == 255 {
                solid += s.len;
            }
        }
        if !first {
            assert!(s.y > last.0 || (s.y == last.0 && s.x >= last.1), "spans out of order");
        }
        first = false;
        last = (s.y, s.x + s.len);
    });
    assert!(solid > 80 * 50, "interior should be solid spans: {solid}");
}

#[test]
fn robustness() {
    let mut r = Rasterizer::new();
    let mut p = Path::new();
    p.move_to(f32::NAN, 3.0);
    p.line_to(1e30, -1e30);
    p.cubic_to(f32::INFINITY, 0.0, 5.0, f32::NEG_INFINITY, 3.0, 3.0);
    p.quad_to(1e20, 1e20, -1e20, 7.0);
    let _ = r.render_mask(&p, &Transform::IDENTITY, FillRule::NonZero, 16, 16);
    let _ = r.render_mask(&p, &Transform::scale(1e30, 1e30), FillRule::EvenOdd, 16, 16);
    let _ = r.render_mask(&p, &Transform::IDENTITY, FillRule::NonZero, 0, 0);
    let mut big = Path::new();
    big.rect(0.0, 0.0, 10.0, 10.0);
    let _ = r.render_mask(&big, &Transform::IDENTITY, FillRule::NonZero, 1, 100_000);
    // Many overlapping contours.
    let mut many = Path::new();
    for _ in 0..2000 {
        many.rect(1.0, 1.0, 5.0, 5.0);
    }
    let m = r.render_mask(&many, &Transform::IDENTITY, FillRule::NonZero, 8, 8);
    assert_eq!(m.get(3, 3), 255);
    // An unclosed contour is closed implicitly.
    let mut open = Path::new();
    open.move_to(0.0, 0.0);
    open.line_to(8.0, 0.0);
    open.line_to(8.0, 8.0);
    let m = r.render_mask(&open, &Transform::IDENTITY, FillRule::NonZero, 8, 8);
    assert!(rel_err(total(&m), 32.0) < 0.01);
}

#[test]
fn performance_smoke() {
    // Large shapes must stay cheap: cost is proportional to the perimeter, interiors are
    // reported as solid spans. Prints timings (run with --nocapture).
    let mut r = Rasterizer::new();
    let mut spans = 0usize;
    let mut solid_px = 0u64;
    let mut p = Path::new();
    p.rounded_rect(10.5, 10.5, 1800.0, 1000.0, [24.0; 4]);
    p.circle(900.0, 540.0, 400.0);
    let t0 = std::time::Instant::now();
    for _ in 0..10 {
        r.fill(&p, &Transform::IDENTITY, FillRule::EvenOdd, (1920, 1080), |s| {
            spans += 1;
            if let Coverage::Solid(_) = s.coverage {
                solid_px += s.len as u64;
            }
        });
    }
    std::println!("10 x full-screen rrect+circle: {:?} ({spans} spans, {solid_px} solid px)", t0.elapsed());
    // A polyline chart with many segments, stroked.
    let mut chart = Path::new();
    chart.move_to(0.0, 500.0);
    for i in 1..2000 {
        let x = i as f32 * 0.9;
        let y = 500.0 + 200.0 * libm::sinf(i as f32 * 0.05) + 50.0 * libm::sinf(i as f32 * 0.7);
        chart.line_to(x, y);
    }
    let t1 = std::time::Instant::now();
    let mut n = 0usize;
    let style = StrokeStyle::new(2.0).with_join(crate::LineJoin::Round);
    r.stroke(&chart, &style, &Transform::IDENTITY, (1920, 1080), |_| n += 1);
    std::println!("stroke 2000-segment chart: {:?} ({n} spans)", t1.elapsed());
    let t2 = std::time::Instant::now();
    let outline = crate::stroke(&chart, &style, 0.2);
    let t3 = std::time::Instant::now();
    r.fill(&outline, &Transform::IDENTITY, FillRule::NonZero, (1920, 1080), |_| {});
    std::println!(
        "  stroker {:?} ({} verbs), fill {:?} ({} cells)",
        t3 - t2,
        outline.verbs().len(),
        t3.elapsed(),
        r.cells.capacity()
    );
    assert!(solid_px > 10 * 1_000_000);
}

#[test]
fn reuse_gives_identical_results() {
    let mut r = Rasterizer::new();
    let mut p = Path::new();
    p.circle(10.0, 10.0, 7.7);
    let a = r.render_mask(&p, &Transform::IDENTITY, FillRule::NonZero, 20, 20);
    let mut q = Path::new();
    q.rect(0.0, 0.0, 300.0, 300.0);
    let _ = r.render_mask(&q, &Transform::IDENTITY, FillRule::NonZero, 300, 300);
    let b = r.render_mask(&p, &Transform::IDENTITY, FillRule::NonZero, 20, 20);
    assert_eq!(a, b);
    let mut lines = Rasterizer::new();
    lines.reset(4, 4);
    lines.add_line(Point::new(1.0, 0.0), Point::new(1.0, 4.0));
    lines.add_line(Point::new(3.0, 4.0), Point::new(3.0, 0.0));
    let mut m = Mask::new(4, 4);
    lines.sweep(FillRule::NonZero, |s| m.blit_span(&s));
    assert_eq!(m.row(0), &[0, 255, 255, 0]);
    let _ = vec![0u8; 1];
}
