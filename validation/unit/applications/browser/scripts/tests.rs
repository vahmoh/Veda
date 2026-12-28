// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `browser::scripts`.

use super::*;

fn show(line: &str) -> String {
    visual(line).unwrap_or_else(|| String::from(line))
}

#[test]
fn a_font_for_each_script() {
    assert_eq!(font_for('a'), None);
    assert_eq!(font_for('é'), None);
    assert_eq!(font_for('Я'), None);
    assert_eq!(font_for('😀'), None);
    let file = |c| font_for(c).map(|at| FONTS[at].file);
    assert_eq!(file('日'), Some("NotoSansCJK-VF.otf.ttc"));
    assert_eq!(file('한'), Some("NotoSansCJK-VF.otf.ttc"));
    assert_eq!(file('あ'), Some("NotoSansCJK-VF.otf.ttc"));
    assert_eq!(file('，'), Some("NotoSansCJK-VF.otf.ttc"));
    assert_eq!(file('𠀀'), Some("NotoSansCJK-VF.otf.ttc"));
    assert_eq!(file('ب'), Some("NotoSansArabic[wdth,wght].ttf"));
    assert_eq!(file('ﻼ'), Some("NotoSansArabic[wdth,wght].ttf"));
    assert_eq!(file('ש'), Some("NotoSansHebrew[wdth,wght].ttf"));
    assert_eq!(file('ह'), Some("NotoSansDevanagari[wdth,wght].ttf"));
    assert_eq!(file('ก'), Some("NotoSansThai[wdth,wght].ttf"));
    assert_eq!(file('ქ'), Some("NotoSansGeorgian[wdth,wght].ttf"));
    assert_eq!(file('→'), Some("NotoSansSymbols2-Regular.ttf"));
    assert_eq!(file('∑'), Some("NotoSansMath-Regular.ttf"));
    // The ranges are in order, apart from each other, each of a font
    // there is.
    assert!(RANGES.windows(2).all(|w| w[0].1 < w[1].0));
    assert!(RANGES.iter().all(|&(first, last, font)| first <= last && (font as usize) < FONTS.len()));
}

#[test]
fn text_from_the_left_is_as_it_is() {
    assert_eq!(visual(""), None);
    assert_eq!(visual("Veda — the free encyclopedia (2026)"), None);
    assert_eq!(visual("日本語 한국어 हिन्दी Ελληνικά"), None);
}

#[test]
fn hebrew_is_turned_around() {
    assert_eq!(show("שלום"), "םולש");
    assert_eq!(show("abc שלום def"), "abc םולש def");
    // A line that starts from the right is read from its right end.
    assert_eq!(show("שלום abc"), "abc םולש");
    assert_eq!(show("ויקיפדיה 2026"), "2026 הידפיקיו");
    assert_eq!(show("ויקיפדיה (עברית)"), "(תירבע) הידפיקיו");
    // In a line from the left, the punctuation after it is the line's.
    assert_eq!(show("Hebrew: שלום!"), "Hebrew: םולש!");
    assert_eq!(show("example.org/wiki/שלום_עולם#top"), "example.org/wiki/םלוע_םולש#top");
}

#[test]
fn arabic_letters_join() {
    // seen, lam with alef, meem: سلام.
    assert_eq!(show("سلام"), "\u{fee1}\u{fefc}\u{feb3}");
    // beh alone, then at a word's start, middle and end: ببب.
    assert_eq!(show("ب"), "\u{fe8f}");
    assert_eq!(show("ببب"), "\u{fe90}\u{fe92}\u{fe91}");
    // dal joins the letter before it alone: بدب.
    assert_eq!(show("بدب"), "\u{fe8f}\u{feaa}\u{fe91}");
    // Lam with alef at a word's start: لا.
    assert_eq!(show("لا"), "\u{fefb}");
    // Persian's letters, and its joiner that keeps two apart: می‌گویم.
    assert_eq!(show("می\u{200c}گویم"), "\u{fee2}\u{fbfe}\u{feee}\u{fb94}\u{fbfd}\u{fee3}");
    // A mark is on its letter still, and the letters join across it.
    assert_eq!(show("بَب"), "\u{fe90}\u{fe91}\u{64e}");
    // A tatweel joins.
    assert_eq!(show("بـ"), "\u{640}\u{fe91}");
}

#[test]
fn numbers_keep_their_order() {
    // Persian's digits, and Arabic's.
    assert_eq!(show("سال ۲۰۲۶"), "۲۰۲۶ \u{fedd}\u{fe8e}\u{feb3}");
    assert_eq!(show("١٢٣ ب"), "\u{fe8f} ١٢٣");
    assert_eq!(show("ب 12:30"), "12:30 \u{fe8f}");
    assert_eq!(show("ב 50% ב"), "ב 50% ב");
    assert_eq!(show("abc 123 שלום"), "abc 123 םולש");
}

#[test]
fn a_page_title_in_persian() {
    // «ویکی‌پدیا، دانشنامهٔ آزاد»: read from the right end.
    let shown = show("ویکی\u{200c}پدیا - Wikipedia");
    assert!(shown.starts_with("Wikipedia - "), "{shown}");
    assert_eq!(shown.chars().count(), "ویکیپدیا - Wikipedia".chars().count());
    // What was cut short has its ellipsis where the reading ends: at
    // the left.
    assert!(show("ویکی…").starts_with('…'));
}
