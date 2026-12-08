// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The world's scripts in the browser's own interface: its pages' titles,
//! their menus' entries and what their dialogs say are in any language,
//! while the interface's fonts are Latin, Greek and Cyrillic, laid out a
//! character at a time from left to right.
//!
//! * [`font_for`]: which of Noto's fonts, the ones pages are drawn with,
//!   has a character the interface's fonts lack.
//! * [`visual`]: a line with text written from right to left (Arabic,
//!   Persian, Hebrew...) in the order it is read on the screen, Arabic's
//!   letters in the forms they take joined to their neighbours.
//!
//! This is no shaping: the scripts whose letters combine otherwise (the
//! Indic ones' conjuncts and vowel signs before their consonants) show
//! each letter where it is written, readable and not right. Pages are
//! shaped by the engine's HarfBuzz; the interface waits for its own.

use alloc::string::String;
use alloc::vec::Vec;

/// A font of Noto's in the system image (`/system/fonts/noto`): its file,
/// and which font of the file (a collection's; 0 otherwise).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotoFont {
    pub file: &'static str,
    pub index: u32,
}

const fn noto(file: &'static str) -> NotoFont {
    NotoFont { file, index: 0 }
}

/// Noto's fonts the interface draws with, by [`font_for`]'s number.
pub const FONTS: [NotoFont; 24] = [
    // Chinese, Japanese and Korean in one collection, each region's forms
    // of the characters they share a font of it: Simplified Chinese's, as
    // pages get where they name no language (fontconfig's `fonts.conf`).
    NotoFont { file: "NotoSansCJK-VF.otf.ttc", index: 2 },
    noto("NotoSansArabic[wdth,wght].ttf"),
    noto("NotoSansHebrew[wdth,wght].ttf"),
    noto("NotoSansDevanagari[wdth,wght].ttf"),
    noto("NotoSansBengali[wdth,wght].ttf"),
    noto("NotoSansGurmukhi[wdth,wght].ttf"),
    noto("NotoSansGujarati[wdth,wght].ttf"),
    noto("NotoSansOriya[wdth,wght].ttf"),
    noto("NotoSansTamil[wdth,wght].ttf"),
    noto("NotoSansTelugu[wdth,wght].ttf"),
    noto("NotoSansKannada[wdth,wght].ttf"),
    noto("NotoSansMalayalam[wdth,wght].ttf"),
    noto("NotoSansSinhala[wdth,wght].ttf"),
    noto("NotoSansThai[wdth,wght].ttf"),
    noto("NotoSansLao[wdth,wght].ttf"),
    noto("NotoSansMyanmar[wdth,wght].ttf"),
    noto("NotoSansKhmer[wdth,wght].ttf"),
    noto("NotoSansGeorgian[wdth,wght].ttf"),
    noto("NotoSansArmenian[wdth,wght].ttf"),
    noto("NotoSansEthiopic[wdth,wght].ttf"),
    noto("NotoSansSymbols2-Regular.ttf"),
    noto("NotoSansSymbols[wght].ttf"),
    noto("NotoSansMath-Regular.ttf"),
    // The same collection's Japanese and Korean fonts are not listed: one
    // font has every character of the three languages.
    noto("NotoSerif[wdth,wght].ttf"),
];

const CJK: u8 = 0;
const ARABIC: u8 = 1;
const HEBREW: u8 = 2;
const SYMBOLS2: u8 = 20;
const SYMBOLS: u8 = 21;
const MATH: u8 = 22;
const SERIF: u8 = 23;

/// The ranges of characters and the font ([`FONTS`]) that has them, in
/// the characters' order.
const RANGES: [(u32, u32, u8); 62] = [
    (0x0250, 0x036f, SERIF),
    (0x0530, 0x058f, 18),
    (0x0590, 0x05ff, HEBREW),
    (0x0600, 0x06ff, ARABIC),
    (0x0750, 0x077f, ARABIC),
    (0x08a0, 0x08ff, ARABIC),
    (0x0900, 0x097f, 3),
    (0x0980, 0x09ff, 4),
    (0x0a00, 0x0a7f, 5),
    (0x0a80, 0x0aff, 6),
    (0x0b00, 0x0b7f, 7),
    (0x0b80, 0x0bff, 8),
    (0x0c00, 0x0c7f, 9),
    (0x0c80, 0x0cff, 10),
    (0x0d00, 0x0d7f, 11),
    (0x0d80, 0x0dff, 12),
    (0x0e00, 0x0e7f, 13),
    (0x0e80, 0x0eff, 14),
    (0x1000, 0x109f, 15),
    (0x10a0, 0x10ff, 17),
    (0x1100, 0x11ff, CJK),
    (0x1200, 0x139f, 19),
    (0x1780, 0x17ff, 16),
    (0x19e0, 0x19ff, 16),
    (0x1c90, 0x1cbf, 17),
    (0x1e00, 0x1fff, SERIF),
    (0x2070, 0x20cf, SERIF),
    (0x2100, 0x218f, SYMBOLS),
    (0x2190, 0x21ff, SYMBOLS2),
    (0x2200, 0x22ff, MATH),
    (0x2300, 0x23ff, SYMBOLS2),
    (0x2400, 0x245f, SYMBOLS2),
    (0x2460, 0x24ff, CJK),
    (0x2500, 0x25ff, SYMBOLS2),
    (0x2600, 0x26ff, SYMBOLS2),
    (0x2700, 0x27bf, SYMBOLS2),
    (0x27c0, 0x27ff, MATH),
    (0x2800, 0x28ff, SYMBOLS2),
    (0x2900, 0x2aff, MATH),
    (0x2b00, 0x2bff, SYMBOLS2),
    (0x2d00, 0x2d2f, 17),
    (0x2d80, 0x2ddf, 19),
    (0x2e80, 0x2fdf, CJK),
    (0x2ff0, 0x33ff, CJK),
    (0x3400, 0x4dbf, CJK),
    (0x4e00, 0x9fff, CJK),
    (0xa8e0, 0xa8ff, 3),
    (0xa960, 0xa97f, CJK),
    (0xa9e0, 0xa9ff, 15),
    (0xaa60, 0xaa7f, 15),
    (0xab00, 0xab2f, 19),
    (0xac00, 0xd7ff, CJK),
    (0xf900, 0xfaff, CJK),
    (0xfb13, 0xfb17, 18),
    (0xfb1d, 0xfb4f, HEBREW),
    (0xfb50, 0xfdff, ARABIC),
    (0xfe30, 0xfe4f, CJK),
    (0xfe70, 0xfeff, ARABIC),
    (0xff00, 0xffef, CJK),
    (0x1d400, 0x1d7ff, MATH),
    (0x1f000, 0x1f0ff, SYMBOLS2),
    (0x20000, 0x323af, CJK),
];

/// Which of [`FONTS`] has `c`, a character the interface's fonts may lack;
/// `None` for one that none of them is for (the interface's own, or an
/// emoji, which they cannot draw).
pub fn font_for(c: char) -> Option<usize> {
    let c = c as u32;
    let at = RANGES.partition_point(|&(_, last, _)| last < c);
    RANGES.get(at).filter(|&&(first, ..)| first <= c).map(|&(.., font)| font as usize)
}

/// A character's part in a line's order (the classes of Unicode's
/// bidirectional algorithm, UAX #9, that one line of a label needs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    /// A letter written from left to right.
    Left,
    /// One written from right to left (Hebrew's).
    Right,
    /// An Arabic letter: from right to left, and the digits after it are
    /// Arabic numbers.
    Arabic,
    /// A European digit (Persian's are of them).
    Digit,
    /// An Arabic digit.
    ArabicDigit,
    /// A sign of a number (`+`, `-`).
    Sign,
    /// What ends a number (`%`, a currency's sign).
    Unit,
    /// What stands inside a number (`.`, `,`, `:`, `/`).
    Separator,
    /// A mark on the letter before it.
    Mark,
    /// What takes no place (a joiner, an embedding's mark).
    Ignored,
    /// A blank.
    Blank,
    /// Punctuation and symbols, which go the way of what is around them.
    Neutral,
}

fn class(c: char) -> Class {
    use Class::*;
    match c as u32 {
        0x30..=0x39 | 0xb2 | 0xb3 | 0xb9 | 0x6f0..=0x6f9 | 0x2070 | 0x2074..=0x2079 | 0x2080..=0x2089 => Digit,
        0xff10..=0xff19 => Digit,
        0x2b | 0x2d | 0x207a | 0x207b | 0x208a | 0x208b | 0x2212 => Sign,
        0x23..=0x25 | 0xa2..=0xa5 | 0xb0 | 0xb1 | 0x609 | 0x60a | 0x66a | 0x2030..=0x2034 | 0x20a0..=0x20cf => Unit,
        0x2c | 0x2e | 0x2f | 0x3a | 0xa0 | 0x60c | 0x202f | 0x2044 => Separator,
        0x09..=0x0d | 0x1c..=0x20 | 0x85 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x205f | 0x3000 => Blank,
        0x00..=0x08 | 0x0e..=0x1b | 0x7f..=0x84 | 0x86..=0x9f | 0xad | 0x200b..=0x200d | 0x202a..=0x202e => Ignored,
        0x2060..=0x2064 | 0x2066..=0x206f | 0xfeff => Ignored,
        0x200e => Left,
        0x200f => Right,
        0x61c => Arabic,
        0x300..=0x36f | 0x483..=0x489 | 0x591..=0x5bd | 0x5bf | 0x5c1 | 0x5c2 | 0x5c4 | 0x5c5 | 0x5c7 => Mark,
        0x610..=0x61a | 0x64b..=0x65f | 0x670 | 0x6d6..=0x6dc | 0x6df..=0x6e4 | 0x6e7 | 0x6e8 | 0x6ea..=0x6ed => Mark,
        0x711 | 0x730..=0x74a | 0x7a6..=0x7b0 | 0x7eb..=0x7f3 | 0x816..=0x82d | 0x859..=0x85b => Mark,
        0x898..=0x89f | 0x8ca..=0x8e1 | 0x8e3..=0x8ff | 0xfb1e | 0xfe00..=0xfe0f | 0xfe20..=0xfe2f => Mark,
        0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20f0 => Mark,
        0x600..=0x605 | 0x660..=0x669 | 0x66b | 0x66c | 0x6dd | 0x890 | 0x891 | 0x8e2 => ArabicDigit,
        0x606 | 0x607 | 0x60e | 0x60f | 0x6de | 0x6e9 | 0xfd3e | 0xfd3f | 0xfdfd => Neutral,
        0x608 | 0x60b | 0x60d | 0x61b..=0x6ff | 0x700..=0x7bf | 0x860..=0x8ff => Arabic,
        0xfb50..=0xfdff | 0xfe70..=0xfefe => Arabic,
        0x590..=0x5ff | 0x7c0..=0x85f | 0xfb1d..=0xfb4f | 0x10800..=0x10fff | 0x1e800..=0x1efff => Right,
        0x21 | 0x22 | 0x26..=0x2a | 0x3b..=0x40 | 0x5b..=0x60 | 0x7b..=0x7e | 0xa1 | 0xa6..=0xa9 | 0xab | 0xac => {
            Neutral
        }
        0xae | 0xaf | 0xb4 | 0xb6..=0xb8 | 0xbb..=0xbf | 0xd7 | 0xf7 | 0x2b9 | 0x2ba | 0x2c2..=0x2cf => Neutral,
        0x2010..=0x2027 | 0x2035..=0x2043 | 0x2045..=0x205e | 0x2100..=0x2101 | 0x2103..=0x2106 => Neutral,
        0x2190..=0x2211 | 0x2213..=0x2335 | 0x237b..=0x2394 | 0x2396..=0x245f | 0x2500..=0x27ff => Neutral,
        0x2900..=0x2bff | 0x2e00..=0x2e7f | 0x3001..=0x3004 | 0x3008..=0x3020 | 0x3030 | 0x30fb => Neutral,
        0xfe10..=0xfe19 | 0xfe30..=0xfe4f | 0xff01..=0xff0f | 0xff1a..=0xff20 | 0xff3b..=0xff40 => Neutral,
        0xff5b..=0xff65 | 0xfffc | 0xfffd | 0x1f000..=0x1faff => Neutral,
        _ => Left,
    }
}

/// How an Arabic letter joins its neighbours.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Joining {
    /// To the letter before it and the one after it.
    Both,
    /// To the letter before it alone (alef, dal, reh, waw...).
    Before,
    /// To none; a letter whose joined forms the fonts have no characters
    /// for is drawn so too.
    Neither,
    /// A mark, which the letters join across.
    Across,
    /// It joins and has no forms of its own (the tatweel, the joiner).
    Causes,
}

/// An Arabic letter's joining, and where its forms' characters start
/// (Unicode's Arabic Presentation Forms: the letter alone, joined to the
/// one before it, then, of a letter that joins both, to the one after it
/// and to both).
fn joining(letter: char) -> (Joining, u32) {
    use Joining::*;
    let c = letter as u32;
    /// From alef with madda: the forms of each follow those of the one
    /// before, two of a letter that joins the one before it alone, four
    /// of the others.
    const BASIC: [(u32, bool); 35] = [
        (0x622, false),
        (0x623, false),
        (0x624, false),
        (0x625, false),
        (0x626, true),
        (0x627, false),
        (0x628, true),
        (0x629, false),
        (0x62a, true),
        (0x62b, true),
        (0x62c, true),
        (0x62d, true),
        (0x62e, true),
        (0x62f, false),
        (0x630, false),
        (0x631, false),
        (0x632, false),
        (0x633, true),
        (0x634, true),
        (0x635, true),
        (0x636, true),
        (0x637, true),
        (0x638, true),
        (0x639, true),
        (0x63a, true),
        (0x641, true),
        (0x642, true),
        (0x643, true),
        (0x644, true),
        (0x645, true),
        (0x646, true),
        (0x647, true),
        (0x648, false),
        (0x649, false),
        (0x64a, true),
    ];
    /// The letters of Persian, Urdu and their neighbours: the letter, its
    /// first form, and whether it joins both ways.
    const MORE: [(u32, u32, bool); 24] = [
        (0x671, 0xfb50, false),
        (0x679, 0xfb66, true),
        (0x67e, 0xfb56, true),
        (0x686, 0xfb7a, true),
        (0x688, 0xfb88, false),
        (0x691, 0xfb8c, false),
        (0x698, 0xfb8a, false),
        (0x6a4, 0xfb6a, true),
        (0x6a9, 0xfb8e, true),
        (0x6ad, 0xfbd3, true),
        (0x6af, 0xfb92, true),
        (0x6ba, 0xfb9e, false),
        (0x6be, 0xfbaa, true),
        (0x6c0, 0xfba4, false),
        (0x6c1, 0xfba6, true),
        (0x6c6, 0xfbd9, false),
        (0x6c7, 0xfbd7, false),
        (0x6c8, 0xfbdb, false),
        (0x6cb, 0xfbde, false),
        (0x6cc, 0xfbfc, true),
        (0x6d0, 0xfbe4, true),
        (0x6d2, 0xfbae, false),
        (0x6d3, 0xfbb0, false),
        (0x6d5, 0, false),
    ];
    if c == 0x640 || c == 0x200d {
        return (Causes, 0);
    }
    if class(letter) == Class::Mark {
        return (Across, 0);
    }
    if (0x622..=0x64a).contains(&c) {
        let mut forms = 0xfe81;
        for &(letter, both) in &BASIC {
            if letter == c {
                return (if both { Both } else { Before }, forms);
            }
            forms += if both { 4 } else { 2 };
        }
        return (Neither, 0);
    }
    match MORE.binary_search_by_key(&c, |&(letter, ..)| letter) {
        Ok(at) if MORE[at].1 != 0 => (if MORE[at].2 { Both } else { Before }, MORE[at].1),
        _ => (Neither, 0),
    }
}

/// Lam with the alef after it, which are written as one: the ligature
/// alone (joined to the letter before the lam, it is the character after).
fn lam_alef(alef: char) -> Option<u32> {
    match alef as u32 {
        0x622 => Some(0xfef5),
        0x623 => Some(0xfef7),
        0x625 => Some(0xfef9),
        0x627 => Some(0xfefb),
        _ => None,
    }
}

/// `line`'s characters, Arabic's letters in the forms they take joined to
/// their neighbours (still in the order they are written in).
fn joined(line: &str) -> Vec<char> {
    use Joining::*;
    let chars: Vec<char> = line.chars().collect();
    let kinds: Vec<Joining> = chars.iter().map(|&c| joining(c).0).collect();
    // The letter a letter may join: the next (or the one before) that is
    // no mark.
    let neighbour = |from: usize, forward: bool| -> Option<usize> {
        let mut at = from;
        loop {
            at = if forward { at.checked_add(1).filter(|&n| n < chars.len())? } else { at.checked_sub(1)? };
            if kinds[at] != Across {
                return Some(at);
            }
        }
    };
    let mut out = Vec::with_capacity(chars.len());
    let mut skip = false;
    for (i, &c) in chars.iter().enumerate() {
        if core::mem::take(&mut skip) {
            continue;
        }
        let (kind, forms) = joining(c);
        if !matches!(kind, Both | Before) {
            out.push(c);
            continue;
        }
        let before = neighbour(i, false).is_some_and(|p| matches!(kinds[p], Both | Causes));
        // Lam and the alef right after it are one.
        if c == '\u{644}'
            && let Some(ligature) = chars.get(i + 1).and_then(|&alef| lam_alef(alef))
        {
            out.push(char::from_u32(ligature + u32::from(before)).unwrap_or(c));
            skip = true;
            continue;
        }
        let after = kind == Both && neighbour(i, true).is_some_and(|n| matches!(kinds[n], Both | Before | Causes));
        let form = match (before, after) {
            (false, false) => 0,
            (true, false) => 1,
            (false, true) => 2,
            (true, true) => 3,
        };
        out.push(char::from_u32(forms + form).unwrap_or(c));
    }
    out
}

/// Whether `c` is written from right to left, or is a number of Arabic's.
fn right_to_left(c: char) -> bool {
    // Nothing below Hebrew is.
    c >= '\u{590}' && matches!(class(c), Class::Right | Class::Arabic | Class::ArabicDigit)
}

/// The other of a pair of brackets, which text written from right to left
/// shows in place of it.
fn mirrored(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        '‹' => '›',
        '›' => '‹',
        c => c,
    }
}

/// `line` in the order it is read on the screen, for an interface that
/// draws each character after the one before it, from left to right: what
/// is written from right to left turned around (Unicode's bidirectional
/// algorithm, for one line, whose direction is its first letter's; marks
/// of embeddings are passed over), Arabic's letters in their joined forms.
/// `None` when the line has nothing written from right to left: it is
/// shown as it is.
pub fn visual(line: &str) -> Option<String> {
    use Class::*;
    if !line.chars().any(right_to_left) {
        return None;
    }
    // What takes no place on the screen is left out (it has had its say in
    // the joining).
    let chars: Vec<char> = joined(line).into_iter().filter(|&c| class(c) != Ignored).collect();
    let mut classes: Vec<Class> = chars.iter().map(|&c| class(c)).collect();
    let marks: Vec<bool> = classes.iter().map(|&k| k == Mark).collect();
    let n = chars.len();
    // The line's direction: that of its first letter.
    let rtl = classes.iter().find(|k| matches!(k, Left | Right | Arabic)).is_some_and(|&k| k != Left);
    let edge = if rtl { Right } else { Left };

    // A mark is as the character it is on.
    for i in 0..n {
        if classes[i] == Mark {
            classes[i] = if i == 0 { edge } else { classes[i - 1] };
        }
    }
    // Digits after an Arabic letter are Arabic numbers; then Arabic
    // letters are letters from the right like any.
    let mut strong = edge;
    for k in classes.iter_mut() {
        match *k {
            Left | Right | Arabic => strong = *k,
            Digit if strong == Arabic => *k = ArabicDigit,
            _ => {}
        }
    }
    for k in classes.iter_mut().filter(|k| **k == Arabic) {
        *k = Right;
    }
    // One sign or separator between two digits is of the number.
    for i in 1..n.saturating_sub(1) {
        let (before, after) = (classes[i - 1], classes[i + 1]);
        match classes[i] {
            Sign if before == Digit && after == Digit => classes[i] = Digit,
            Separator if before == after && matches!(before, Digit | ArabicDigit) => classes[i] = before,
            _ => {}
        }
    }
    // Units beside a number are of it.
    let mut i = 0;
    while i < n {
        if classes[i] != Unit {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && classes[i] == Unit {
            i += 1;
        }
        if (start > 0 && classes[start - 1] == Digit) || (i < n && classes[i] == Digit) {
            classes[start..i].fill(Digit);
        }
    }
    // The signs, units and separators left are punctuation; and a number
    // among letters from the left is of them.
    let mut strong = edge;
    for k in classes.iter_mut() {
        match *k {
            Sign | Unit | Separator => *k = Neutral,
            Left | Right => strong = *k,
            Digit if strong == Left => *k = Left,
            _ => {}
        }
    }
    // Blanks and punctuation between two of a direction go that way (a
    // number counts as from the right), and the line's way otherwise.
    let way = |k: Class| if k == Left { Left } else { Right };
    let mut i = 0;
    while i < n {
        if !matches!(classes[i], Blank | Neutral) {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && matches!(classes[i], Blank | Neutral) {
            i += 1;
        }
        let before = if start == 0 { edge } else { way(classes[start - 1]) };
        let after = if i == n { edge } else { way(classes[i]) };
        classes[start..i].fill(if before == after { before } else { edge });
    }
    // How deep each character is in what is turned around: text from the
    // right in a line from the left once, a number in it twice.
    let mut levels: Vec<u8> = classes
        .iter()
        .map(|&k| match (rtl, k) {
            (false, Left) => 0,
            (false, Right) => 1,
            (false, _) => 2,
            (true, Right) => 1,
            (true, _) => 2,
        })
        .collect();
    // The blanks at the line's end are the line's.
    for i in (0..n).rev() {
        if class(chars[i]) != Blank {
            break;
        }
        levels[i] = u8::from(rtl);
    }
    // Brackets in text from the right face the other way.
    let shown: Vec<char> = (0..n).map(|i| if levels[i] % 2 == 1 { mirrored(chars[i]) } else { chars[i] }).collect();
    // Turn around every run as deep as each depth, the deepest first.
    let mut order: Vec<usize> = (0..n).collect();
    let deepest = levels.iter().copied().max().unwrap_or(0);
    for depth in (1..=deepest).rev() {
        let mut i = 0;
        while i < n {
            if levels[order[i]] < depth {
                i += 1;
                continue;
            }
            let start = i;
            while i < n && levels[order[i]] >= depth {
                i += 1;
            }
            order[start..i].reverse();
        }
    }
    // A mark turned around with its letter is before it: back after it, as
    // the interface draws marks.
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < n {
        let start = i;
        while i < n && marks[order[i]] && levels[order[i]] % 2 == 1 {
            i += 1;
        }
        // The letter the marks are on, then they, in their order.
        if i < n {
            out.push(shown[order[i]]);
        }
        out.extend(order[start..i].iter().rev().map(|&at| shown[at]));
        i += 1;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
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
}
