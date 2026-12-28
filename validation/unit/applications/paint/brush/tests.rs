// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::brush`.

use super::*;

const WHITE: u32 = 0xFFFF_FFFF;

fn draw(style: Style, points: &[(f32, f32)], picture: &mut Bitmap, history: &mut History) -> Rect {
    history.begin("Stroke", picture);
    let mut s = Stroke::new(style, picture.width, picture.height);
    for &(x, y) in points {
        let r = s.to(x, y);
        history.touch(picture, r);
        s.composite(picture, history, r);
    }
    let r = s.finish();
    history.touch(picture, r);
    s.composite(picture, history, r);
    history.commit();
    s.bounds()
}

fn brush(size: f32, opacity: u8) -> Style {
    Style { tip: Tip::Brush, size, hardness: 1.0, opacity, color: Color::hex(0xFF0000) }
}

#[test]
fn a_brush_stroke_covers_its_path() {
    let mut p = filled(100, 60, WHITE);
    let mut h = History::new(1 << 24);
    // Off the pixel grid, so that the edge crosses pixels.
    let bounds = draw(brush(10.0, 255), &[(10.0, 30.3), (50.0, 30.3), (90.0, 30.3)], &mut p, &mut h);
    // Along the path: the colour; well off it: untouched; at its edge: blended.
    assert_eq!(p.get(50, 30), 0xFFFF_0000);
    assert_eq!(p.get(12, 30), 0xFFFF_0000);
    assert_eq!(p.get(89, 30), 0xFFFF_0000);
    assert_eq!(p.get(50, 10), WHITE);
    assert_eq!(p.get(50, 37), WHITE);
    let edge = p.get(50, 35);
    assert!(edge != WHITE && edge != 0xFFFF_0000, "{edge:08x}");
    assert!(bounds.contains(10, 30) && bounds.contains(90, 30) && !bounds.contains(50, 50));
    h.undo(&mut p);
    assert!(p.pixels.iter().all(|&px| px == WHITE));
}

#[test]
fn a_translucent_stroke_crossing_itself_does_not_darken() {
    let mut p = filled(80, 80, WHITE);
    let mut h = History::new(1 << 24);
    let path = [(10.0, 40.0), (70.0, 40.0), (70.0, 41.0), (10.0, 41.0), (40.0, 10.0), (40.0, 70.0)];
    draw(brush(6.0, 128), &path, &mut p, &mut h);
    let crossing = p.get(40, 40);
    let once = p.get(20, 40);
    assert_eq!(crossing, once, "{crossing:08x} {once:08x}");
    assert_eq!((once >> 16) & 0xFF, 255);
    assert!((once & 0xFF).abs_diff(127) <= 1, "half red over white: {once:08x}");
}

#[test]
fn the_eraser_takes_paint_away() {
    let mut p = filled(40, 40, WHITE);
    let mut h = History::new(1 << 24);
    let eraser = Style { tip: Tip::Eraser, ..brush(8.0, 255) };
    draw(eraser, &[(5.0, 20.0), (35.0, 20.0)], &mut p, &mut h);
    assert_eq!(p.get(20, 20), 0, "transparent");
    assert_eq!(p.get(20, 5), WHITE);
    let half = Style { opacity: 128, ..eraser };
    let mut p = filled(40, 40, WHITE);
    draw(half, &[(5.0, 20.0), (35.0, 20.0)], &mut p, &mut h);
    assert!((p.get(20, 20) >> 24).abs_diff(127) <= 1);
}

#[test]
fn the_pencil_sets_whole_pixels() {
    let mut p = filled(20, 20, WHITE);
    let mut h = History::new(1 << 24);
    let pencil = Style { tip: Tip::Pencil, size: 1.0, hardness: 1.0, opacity: 255, color: Color::BLACK };
    draw(pencil, &[(2.5, 2.5), (12.5, 7.5)], &mut p, &mut h);
    let black = p.pixels.iter().filter(|&&px| px == 0xFF00_0000).count();
    let other = p.pixels.iter().filter(|&&px| px != 0xFF00_0000 && px != WHITE).count();
    assert_eq!((black, other), (11, 0), "one pixel a column, nothing in between");
    assert_eq!(p.get(2, 2), 0xFF00_0000);
    assert_eq!(p.get(12, 7), 0xFF00_0000);
}

#[test]
fn the_airbrush_builds_up_paint() {
    let mut p = filled(60, 60, WHITE);
    let mut h = History::new(1 << 24);
    h.begin("Spray", &p);
    let style = Style { tip: Tip::Airbrush, size: 20.0, hardness: 0.0, opacity: 255, color: Color::BLACK };
    let mut s = Stroke::new(style, 60, 60);
    let r = s.to(30.0, 30.0);
    h.touch(&p, r);
    s.composite(&mut p, &h, r);
    let darkness = |p: &Bitmap| p.pixels.iter().map(|px| 255 - (px & 0xFF)).sum::<u32>();
    let first = darkness(&p);
    let r = s.spray(500_000_000);
    h.touch(&p, r);
    s.composite(&mut p, &h, r);
    assert!(darkness(&p) > first * 3, "{} after {first}", darkness(&p));
    // Nothing beyond the tip.
    assert_eq!(p.get(30, 5), WHITE);
    assert_eq!(p.get(5, 30), WHITE);
}

/// How much paint the pixels of column `x` from `y0` to `y1` have (0 to 255 each), of red
/// over white.
fn paint_down(p: &Bitmap, x: i32, y0: i32, y1: i32) -> Vec<u32> {
    (y0..y1).map(|y| 255 - (p.get(x, y) & 0xFF)).collect()
}

#[test]
fn the_oil_brush_runs_dry_into_streaks() {
    let mut p = filled(2400, 80, WHITE);
    let mut h = History::new(1 << 26);
    let oil = Style { tip: Tip::Oil, ..brush(40.0, 255) };
    draw(oil, &[(40.0, 40.0), (800.0, 40.0), (2360.0, 40.0)], &mut p, &mut h);
    // It starts full, a little thicker and thinner across.
    let start = paint_down(&p, 60, 24, 56);
    assert!(start.iter().all(|&c| c > 170), "{start:?}");
    assert!(start.iter().max() > start.iter().min(), "{start:?}");
    // Further on it is streaks with the picture between them, thinner still at the end,
    // but it never stops.
    let (middle, end) = (paint_down(&p, 700, 24, 56), paint_down(&p, 2300, 24, 56));
    assert!(middle.iter().any(|&c| c > 170) && middle.iter().any(|&c| c < 30), "{middle:?}");
    let sum = |c: &[u32]| c.iter().sum::<u32>();
    assert!(sum(&start) > sum(&middle) && sum(&middle) > sum(&end) && sum(&end) > 0);
}

#[test]
fn the_oil_brush_bends_without_gaps() {
    let mut p = filled(200, 200, WHITE);
    let mut h = History::new(1 << 24);
    let oil = Style { tip: Tip::Oil, ..brush(30.0, 255) };
    // Half a circle, before any bristle is dry.
    let at = |i: i32, r: f32| {
        let a = i as f32 * core::f32::consts::PI / 24.0;
        (100.0 + r * libm::cosf(a), 100.0 + r * libm::sinf(a))
    };
    let path: Vec<(f32, f32)> = (0..=24).map(|i| at(i, 60.0)).collect();
    draw(oil, &path, &mut p, &mut h);
    for i in 0..=24 {
        for r in [50.0, 60.0, 70.0] {
            let (x, y) = at(i, r);
            let px = p.get(x as i32, y as i32);
            assert!(px & 0xFF < 160, "at {x}, {y}: {px:08x}");
        }
    }
    assert_eq!(p.get(100, 100), WHITE);
    // The same stroke is the same picture; put down and lifted, the brush leaves a dab.
    let mut again = filled(200, 200, WHITE);
    draw(oil, &path, &mut again, &mut h);
    assert_eq!(p.pixels, again.pixels);
    let mut dab = filled(60, 60, WHITE);
    draw(oil, &[(30.0, 30.0)], &mut dab, &mut h);
    assert!(dab.get(30, 30) != WHITE && dab.get(30, 20) != WHITE && dab.get(30, 50) == WHITE);
}

#[test]
fn soft_tips_fade_to_their_edge() {
    let mut p = filled(60, 60, WHITE);
    let mut h = History::new(1 << 24);
    let soft = Style { hardness: 0.0, ..brush(40.0, 255) };
    draw(soft, &[(30.0, 30.0)], &mut p, &mut h);
    let red = |x: i32| 255 - (p.get(x, 30) & 0xFF);
    assert_eq!(red(30), 255, "the middle");
    assert!(red(30) > red(40) && red(40) > red(46) && red(46) > red(49), "{} {} {}", red(40), red(46), red(49));
    assert_eq!(red(51), 0, "beyond the edge");
}

#[test]
fn strokes_stay_on_the_picture() {
    let mut p = filled(30, 20, WHITE);
    let mut h = History::new(1 << 24);
    for tip in [Tip::Pencil, Tip::Brush, Tip::Oil, Tip::Airbrush, Tip::Eraser] {
        let style = Style { tip, size: 25.0, hardness: 0.5, opacity: 255, color: Color::BLACK };
        draw(style, &[(-50.0, -50.0), (15.0, 10.0), (500.0, 300.0), (-9e9, 9e9)], &mut p, &mut h);
    }
    let s = line(brush(4.0, 255), 30, 20, (0.0, 0.0), (29.0, 19.0));
    assert!(s.bounds().contains(15, 10));
    assert_eq!(clip_segment((-10.0, 5.0), (30.0, 5.0), (0.0, 0.0, 20.0, 10.0)), Some(((0.0, 5.0), (20.0, 5.0))));
    assert_eq!(clip_segment((-10.0, 50.0), (30.0, 50.0), (0.0, 0.0, 20.0, 10.0)), None);
}
