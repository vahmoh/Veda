// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::text`.

use super::*;
use crate::brush::filled;

const INTER: &[u8] = include_bytes!("../../../../../implementation/ports/fonts/Inter-Regular.otf");

fn text() -> Text {
    let mut t = Text::new();
    t.add_font(INTER);
    t
}

#[test]
fn typing_and_moving() {
    let mut b = TextBox::new((10, 10), 200, 20.0, 0, Color::BLACK);
    b.insert("Hello");
    b.insert("\nWorld");
    b.home();
    assert_eq!(b.cursor, 6);
    b.backspace();
    assert_eq!(b.text, "HelloWorld");
    b.end();
    b.left();
    b.delete();
    assert_eq!(b.text, "HelloWorl");
    b.right();
    assert_eq!(b.cursor, b.text.len());
    b.insert("é");
    b.left();
    b.delete();
    assert_eq!(b.text, "HelloWorl");
}

#[test]
fn text_wraps_and_draws_in_its_box() {
    let mut t = text();
    let mut b = TextBox::new((5, 5), 60, 16.0, 0, Color::BLACK);
    b.insert("one two three four five");
    let lines = b.lines(&t);
    assert!(lines.len() >= 3, "{lines:?}");
    let bounds = b.bounds(&t);
    assert_eq!((bounds.x, bounds.y, bounds.w), (5, 5, 60));
    let mut p = filled(100, 120, 0xFFFF_FFFF);
    let reach = b.reach(&t);
    b.draw(&mut t, &mut p, reach);
    let inked: Vec<(i32, i32)> =
        (0..120).flat_map(|y| (0..100).map(move |x| (x, y))).filter(|&(x, y)| p.get(x, y) != 0xFFFF_FFFF).collect();
    assert!(inked.len() > 50);
    assert!(inked.iter().all(|&(x, y)| reach.contains(x, y)));
    // The caret at the end is on the last line.
    let (_, cy, h) = b.caret(&t);
    assert!((cy - (5.0 + (lines.len() - 1) as f32 * h)).abs() < 0.01);
    // A click near the start puts the caret there.
    assert_eq!(b.index_at(&t, 5.0, 6.0), 0);
    b.background = Some(Color::hex(0x00FF00));
    let mut p = filled(100, 120, 0xFFFF_FFFF);
    b.draw(&mut t, &mut p, reach);
    assert_eq!(p.get(6, 6), 0xFF00_FF00);
}
