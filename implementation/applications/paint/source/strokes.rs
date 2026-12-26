// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Strokes written as text, many at a time: how the voice agent paints a picture, each stroke
//! with a colour, a size, an opacity and a hardness of its own.
//!
//! A stroke is `colour size opacity hardness: x,y x,y ...`, the opacity and the hardness in
//! percent (`#8A5A32 24 60 40: 10,20 40,60 80,70`). Only the colour and a point have to be
//! there: a [`Style`] gives what the text leaves out.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::brush::{MAX_SIZE, Style};
use crate::color;

/// The most strokes painted at a time, and the most pixels they may go over together (a second
/// or so of work, for which the window waits): a picture of more is painted in several goes,
/// and the window shows each.
pub const MAX_STROKES: usize = 2000;
pub const MAX_PIXELS: f32 = 3e7;

/// A stroke: how it is drawn, and the points it goes along (at least one).
pub type Path = (Style, Vec<(f32, f32)>);

/// Numbers in pairs, however they are parted (`10,20 40,60` or `10, 20; 40, 60`).
pub fn points(text: &str) -> Option<Vec<(f32, f32)>> {
    let numbers: Vec<f32> = text
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .map(|p| p.parse().ok().filter(|v: &f32| v.is_finite()))
        .collect::<Option<_>>()?;
    let (pairs, odd) = numbers.as_chunks();
    odd.is_empty().then(|| pairs.iter().map(|&[x, y]| (x, y)).collect())
}

/// The stroke `text`, `style` giving what it leaves out.
pub fn parse(text: &str, style: Style) -> Result<Path, String> {
    let shown: String = text.chars().take(60).collect();
    let (how, path) = text.split_once(':').ok_or_else(|| format!("\"{shown}\" has no colon before its points"))?;
    // The colour may have a name of several words: the numbers at the end are not its own.
    let words: Vec<&str> = how.split_whitespace().collect();
    let number = |w: &&str| w.trim_end_matches('%').parse::<f32>().ok().filter(|v| v.is_finite());
    let count = words.iter().skip(1).rev().map_while(number).count().min(3);
    let (name, numbers) = words.split_at(words.len() - count);
    let mut numbers = numbers.iter().filter_map(number);
    let name = name.join(" ");
    let mut style = Style {
        color: color::parse(&name).ok_or_else(|| format!("\"{shown}\": there is no colour called \"{name}\""))?,
        ..style
    };
    if let Some(size) = numbers.next() {
        style.size = size.clamp(1.0, MAX_SIZE);
    }
    if let Some(opacity) = numbers.next() {
        style.opacity = percent(opacity);
    }
    if let Some(hardness) = numbers.next() {
        style.hardness = (hardness / 100.0).clamp(0.0, 1.0);
    }
    match points(path) {
        Some(p) if !p.is_empty() => Ok((style, p)),
        _ => Err(format!("\"{shown}\" needs points after its colon, each x,y")),
    }
}

/// An opacity in percent as [`Style`] has it (never nothing at all).
pub fn percent(opacity: f32) -> u8 {
    libm::roundf(opacity.clamp(1.0, 100.0) * 2.55) as u8
}

/// About how many pixels a stroke goes over.
pub fn pixels((style, points): &Path) -> f32 {
    let length: f32 = points.windows(2).map(|p| libm::hypotf(p[1].0 - p[0].0, p[1].1 - p[0].1) + 8.0).sum();
    (length + style.size) * (style.size + 4.0)
}

/// The strokes `texts`, `style` giving what they leave out: all of them, or why not.
pub fn parse_all(texts: &[String], style: Style) -> Result<Vec<Path>, String> {
    if texts.len() > MAX_STROKES {
        return Err(format!("{} strokes at a time are too many: paint at most {MAX_STROKES}, then more", texts.len()));
    }
    let mut paths = Vec::with_capacity(texts.len());
    let mut covered = 0.0;
    for text in texts {
        let path = parse(text, style)?;
        covered += pixels(&path);
        if covered > MAX_PIXELS {
            return Err(match paths.len() {
                0 => "a stroke so wide and long is too much at a time: paint it as several shorter ones".into(),
                n => format!("strokes so wide and long are too much at a time: paint the first {n}, then more"),
            });
        }
        paths.push(path);
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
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
}
