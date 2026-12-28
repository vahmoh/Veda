// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::shapes`.

use super::*;
use crate::brush::filled;

fn shape(kind: Kind, paint: Paint) -> Shape {
    Shape {
        kind,
        a: (10.0, 10.0),
        b: (50.0, 40.0),
        paint,
        width: 3.0,
        outline: Color::hex(0xFF0000),
        fill: Color::hex(0x0000FF),
    }
}

#[test]
fn every_shape_paints_within_its_bounds() {
    for kind in Kind::ALL {
        for paint in [Paint::Outline, Paint::Fill, Paint::Both] {
            let s = shape(kind, paint);
            let mut b = filled(80, 60, 0);
            s.draw_into(&mut b);
            let painted: Vec<(i32, i32)> =
                (0..60).flat_map(|y| (0..80).map(move |x| (x, y))).filter(|&(x, y)| b.get(x, y) != 0).collect();
            assert!(painted.len() > 30, "{kind:?} {paint:?}: {} pixels", painted.len());
            let bounds = s.bounds();
            assert!(painted.iter().all(|&(x, y)| bounds.contains(x, y)), "{kind:?} {paint:?} beyond {bounds:?}");
        }
    }
}

#[test]
fn outlines_and_insides() {
    let mut b = filled(80, 60, 0);
    shape(Kind::Rectangle, Paint::Both).draw_into(&mut b);
    assert_eq!(b.get(30, 25), 0xFF00_00FF, "the inside, in the second colour");
    assert_eq!(b.get(10, 25), 0xFFFF_0000, "the outline");
    assert_eq!(b.get(5, 25), 0, "outside");
    let mut b = filled(80, 60, 0);
    shape(Kind::Ellipse, Paint::Outline).draw_into(&mut b);
    assert_eq!(b.get(30, 25), 0, "an outline only");
    let mut b = filled(80, 60, 0);
    shape(Kind::Ellipse, Paint::Fill).draw_into(&mut b);
    assert_eq!(b.get(30, 25), 0xFFFF_0000, "filled with the first colour");
}

#[test]
fn shift_makes_squares_and_straight_lines() {
    assert_eq!(constrain(Kind::Rectangle, (0.0, 0.0), (30.0, -10.0)), (30.0, -30.0));
    assert_eq!(constrain(Kind::Ellipse, (5.0, 5.0), (-5.0, 25.0)), (-15.0, 25.0));
    let (x, y) = constrain(Kind::Line, (0.0, 0.0), (10.0, 1.0));
    assert!((x - 10.05).abs() < 0.01 && y.abs() < 1e-4, "horizontal: {x} {y}");
    let (x, y) = constrain(Kind::Line, (0.0, 0.0), (10.0, 8.0));
    assert!((x - y).abs() < 1e-4, "diagonal: {x} {y}");
}

#[test]
fn shapes_by_name() {
    assert_eq!(Kind::named("rounded rectangle"), Some(Kind::RoundedRectangle));
    assert_eq!(Kind::named("Circle"), Some(Kind::Ellipse));
    assert_eq!(Kind::named("right-triangle"), Some(Kind::RightTriangle));
    assert_eq!(Kind::named("STAR"), Some(Kind::Star));
    assert_eq!(Kind::named("blob"), None);
}

#[test]
fn arrows_point_the_way_they_were_dragged() {
    let mut right = shape(Kind::Arrow, Paint::Fill);
    let mut b = filled(80, 60, 0);
    right.draw_into(&mut b);
    // The tip is at the far end of the drag, mid-height.
    assert_ne!(b.get(48, 25), 0);
    assert_eq!(b.get(12, 12), 0, "the shaft is narrower than the head");
    (right.a, right.b) = (right.b, right.a);
    let mut b = filled(80, 60, 0);
    right.draw_into(&mut b);
    assert_ne!(b.get(12, 25), 0);
}
