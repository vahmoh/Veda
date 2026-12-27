// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::strokes`.

use alloc::string::ToString;
use alloc::vec;

use gfx::Color;

use super::*;
use crate::brush::Tip;

const STYLE: Style = Style { tip: Tip::Oil, size: 8.0, hardness: 0.85, opacity: 255, color: Color::BLACK };

#[test]
fn a_stroke_reads_from_its_text() {
    let (style, path) = parse("#8A5A32 24 60 40: 10,20 40.5,60 80,-7", STYLE).unwrap();
    assert_eq!((style.color, style.size, style.opacity), (Color::hex(0x8A5A32), 24.0, 153));
    assert_eq!((style.hardness, style.tip), (0.4, Tip::Oil));
    assert_eq!(path, vec![(10.0, 20.0), (40.5, 60.0), (80.0, -7.0)]);
    // What is left out is the style's; a colour may be a name of two words, or all digits.
    let (style, path) = parse("dark blue: 1,2", STYLE).unwrap();
    assert_eq!((style.size, style.opacity, path.len()), (8.0, 255, 1));
    assert_eq!(style.color, color::parse("dark blue").unwrap());
    assert_eq!(parse("dark blue 12 50%: 1, 2; 3, 4", STYLE).unwrap().0.opacity, 128);
    assert_eq!(parse("123456 9: 1 2 3 4", STYLE).unwrap().0.color, Color::hex(0x123456));
    // A tip's range holds.
    let (style, _) = parse("red 9000 900 -5: 1,2", STYLE).unwrap();
    assert_eq!((style.size, style.opacity, style.hardness), (MAX_SIZE, 255, 0.0));
}

#[test]
fn what_is_wrong_with_a_stroke_is_said() {
    for (text, why) in [
        ("red 10,20", "no colon"),
        ("blurple 4: 1,2", "no colour called \"blurple\""),
        (": 1,2", "no colour called \"\""),
        ("red:", "needs points"),
        ("red: 1,2 3", "needs points"),
        ("red: 1,x", "needs points"),
        ("red: 1,inf", "needs points"),
    ] {
        let said = parse(text, STYLE).unwrap_err();
        assert!(said.contains(why), "{text}: {said}");
    }
}

#[test]
fn so_many_at_a_time_and_no_more() {
    let one = "red: 1,2".to_string();
    assert_eq!(parse_all(&vec![one.clone(); MAX_STROKES], STYLE).unwrap().len(), MAX_STROKES);
    assert!(parse_all(&vec![one.clone(); MAX_STROKES + 1], STYLE).unwrap_err().contains("too many"));
    // As many wide ones are too much work, however few points they have.
    let wide = "red 400: 0,0 2000,0".to_string();
    assert!((pixels(&parse(&wide, STYLE).unwrap()) - 2408.0 * 404.0).abs() < 1.0);
    assert_eq!(parse_all(&vec![wide.clone(); 30], STYLE).unwrap().len(), 30);
    assert!(parse_all(&vec![wide; 40], STYLE).unwrap_err().contains("paint the first 30"));
    // Painting fewer does not help one that is too much by itself.
    let huge = "red: 0,0 1e30,0 0,1e30".to_string();
    assert!(parse_all(&[one.clone(), huge.clone()], STYLE).unwrap_err().contains("paint the first 1,"));
    assert!(parse_all(&[huge], STYLE).unwrap_err().contains("several shorter ones"));
    assert!(parse_all(&[one, "red".into()], STYLE).is_err(), "all of them, or none");
}
