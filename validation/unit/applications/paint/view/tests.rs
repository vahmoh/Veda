// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::view`.

use super::*;

const VIEWPORT: Rect = Rect::new(100, 50, 800, 600);

#[test]
fn fitting_and_centring() {
    let v = View::fit(VIEWPORT, 400, 300);
    assert_eq!(v.zoom, 1.0, "small pictures at 100%");
    assert_eq!(v.picture_rect(VIEWPORT, 400, 300), Rect::new(300, 200, 400, 300));
    let v = View::fit(VIEWPORT, 3000, 1000);
    assert!(v.zoom < 0.26 && v.zoom > 0.25);
    let r = v.picture_rect(VIEWPORT, 3000, 1000);
    assert!(VIEWPORT.contains_rect(&r));
}

#[test]
fn the_point_under_the_pointer_stays() {
    let mut v = View::fit(VIEWPORT, 400, 300);
    let before = v.to_picture(VIEWPORT, 420.0, 260.0);
    v.zoom_at(VIEWPORT, 4.0, 420.0, 260.0);
    let after = v.to_picture(VIEWPORT, 420.0, 260.0);
    assert!((before.0 - after.0).abs() < 1e-3 && (before.1 - after.1).abs() < 1e-3);
    let (sx, sy) = v.to_screen(VIEWPORT, after.0, after.1);
    assert!((sx - 420.0).abs() < 1e-3 && (sy - 260.0).abs() < 1e-3);
}

#[test]
fn scrolling_stops_at_the_edges() {
    let mut v = View { zoom: 4.0, origin: (0.0, 0.0) };
    v.scroll(10_000.0, -10_000.0);
    v.clamp(VIEWPORT, 400, 300);
    assert_eq!(v.origin, (MARGIN, 600.0 - MARGIN - 1200.0));
}

#[test]
fn zoom_steps() {
    let v = View { zoom: 1.0, origin: (0.0, 0.0) };
    assert_eq!(v.step(true), 1.5);
    assert_eq!(v.step(false), 0.75);
    assert_eq!(View { zoom: 0.9, ..v }.step(true), 1.0);
    assert_eq!(View { zoom: 32.0, ..v }.step(true), MAX_ZOOM);
    assert_eq!(View { zoom: MIN_ZOOM, ..v }.step(false), MIN_ZOOM);
}
