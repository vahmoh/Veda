// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `calculator::entry`.

use super::*;

fn entry(text: &str) -> Entry {
    let mut e = Entry::new(false);
    e.set(text);
    e
}

fn kinds(text: &str) -> Vec<(Kind, &str)> {
    segments(text, false).into_iter().map(|s| (s.kind, &text[s.range])).collect()
}

#[test]
fn text_splits_into_units() {
    use Kind::*;
    assert_eq!(
        kinds("12.5×sin(30)+√2²"),
        [
            (Number, "12.5"),
            (Operator, "×"),
            (Name, "sin("),
            (Number, "30"),
            (Close, ")"),
            (Operator, "+"),
            (Prefix, "√"),
            (Number, "2"),
            (Postfix, "²")
        ]
    );
    assert_eq!(kinds("sin⁻¹(1)")[0], (Name, "sin⁻¹("));
    assert_eq!(kinds("log₂(8)")[0], (Name, "log₂("));
    assert_eq!(kinds("2 mod 3"), [(Number, "2"), (Space, " "), (Name, "mod"), (Space, " "), (Number, "3")]);
    assert_eq!(kinds("1E+5π"), [(Number, "1E+5"), (Name, "π")]);
    let hex = |t: &'static str| segments(t, true).into_iter().map(|s| (s.kind, &t[s.range])).collect::<Vec<_>>();
    assert_eq!(hex("FF AND 1"), [(Number, "FF"), (Space, " "), (Name, "AND"), (Space, " "), (Number, "1")]);
}

#[test]
fn backspace_removes_digits_and_whole_names() {
    let mut e = entry("12×sin(30");
    e.backspace();
    assert_eq!(e.text(), "12×sin(3");
    e.backspace();
    e.backspace();
    assert_eq!(e.text(), "12×", "the function and its parenthesis go together");
    e.backspace();
    assert_eq!(e.text(), "12");
    let mut e = entry("FF AND ");
    e.programmer = true;
    e.backspace();
    assert_eq!(e.text(), "FF", "a word with its spaces");
    let mut e = entry("");
    assert!(!e.backspace());
    let mut e = entry("5³√8");
    e.set_cursor(5);
    assert_eq!(e.cursor(), 1 + "³".len(), "back to a character's start");
    e.set_cursor(1 + "³√".len());
    e.backspace();
    assert_eq!(e.text(), "58", "³√ is one unit");
}

#[test]
fn the_caret_moves_by_units() {
    let mut e = entry("12×sin(30)");
    e.left();
    assert_eq!(e.cursor(), "12×sin(30".len());
    e.left();
    e.left();
    e.left();
    assert_eq!(e.cursor(), "12×".len());
    e.left();
    assert_eq!(e.cursor(), 2);
    e.insert("5");
    assert_eq!(e.text(), "125×sin(30)");
    e.right();
    assert_eq!(e.cursor(), "125×".len());
    e.home();
    e.delete();
    assert_eq!(e.text(), "25×sin(30)");
    e.end();
    assert!(e.at_end());
    let mut e = entry("2 mod 3");
    e.set_cursor(6);
    e.left();
    assert_eq!(e.cursor(), 1, "past the word and its spaces");
    e.right();
    assert_eq!(e.cursor(), 6);
}

#[test]
fn operands_before_the_caret() {
    let op = |t: &str| entry(t).operand_before().map(|r| String::from(&t[r]));
    assert_eq!(op("2+35").as_deref(), Some("35"));
    assert_eq!(op("2×(3+4)").as_deref(), Some("(3+4)"));
    assert_eq!(op("1+sin(30)²").as_deref(), Some("sin(30)²"));
    assert_eq!(op("1+√9").as_deref(), Some("√9"));
    assert_eq!(op("4!").as_deref(), Some("4!"));
    assert_eq!(op("2π").as_deref(), Some("π"));
    assert_eq!(op("2+").as_deref(), None);
    assert_eq!(op("sin(").as_deref(), None);
    assert_eq!(op("").as_deref(), None);
    assert_eq!(op("((1)+2)").as_deref(), Some("((1)+2)"));
}

#[test]
fn signs_toggle() {
    let toggle = |t: &str| {
        let mut e = entry(t);
        e.toggle_sign();
        (String::from(e.text()), e.cursor())
    };
    assert_eq!(toggle("3").0, "\u{2212}3");
    assert_eq!(toggle("\u{2212}3").0, "3");
    assert_eq!(toggle("5×3").0, "5×\u{2212}3");
    assert_eq!(toggle("5×\u{2212}3").0, "5×3");
    assert_eq!(toggle("5\u{2212}3").0, "5\u{2212}(\u{2212}3)");
    assert_eq!(toggle("5\u{2212}(\u{2212}3)").0, "5\u{2212}3");
    assert_eq!(toggle("2+(1+2)").0, "2+(\u{2212}(1+2))");
    assert_eq!(toggle("2+").0, "2+\u{2212}");
    let (text, cursor) = toggle("12");
    assert_eq!(cursor, text.len());
    // A subtraction's minus is not a sign.
    assert_eq!(toggle("8\u{2212}2").0, "8\u{2212}(\u{2212}2)");
}

#[test]
fn functions_apply_to_the_number_before_them() {
    let apply = |t: &str, f: &str| {
        let mut e = entry(t);
        e.apply(f);
        (String::from(e.text()), e.cursor())
    };
    assert_eq!(apply("9", "√"), ("√9".into(), "√9".len()));
    assert_eq!(apply("2+30", "sin("), ("2+sin(30)".into(), "2+sin(30)".len()));
    assert_eq!(apply("2+(1+3)", "√"), ("2+√(1+3)".into(), "2+√(1+3)".len()));
    assert_eq!(apply("2+", "sin("), ("2+sin(".into(), "2+sin(".len()));
    assert_eq!(apply("", "√"), ("√".into(), "√".len()));
}

#[test]
fn helpers() {
    let mut e = entry("1.5+2");
    assert_eq!(e.number_at_cursor(), Some("2"));
    e.set_cursor(2);
    assert_eq!(e.number_at_cursor(), Some("1.5"));
    assert_eq!(entry("2 + ").operators_before(), Some(1..4));
    assert_eq!(entry("2 mod").operators_before(), Some(1..5));
    assert_eq!(entry("5×\u{2212}").operators_before(), Some(1..1 + "×\u{2212}".len()));
    assert_eq!(entry("2").operators_before(), None);
    assert_eq!(entry("sin(2×(3").open_parens_before(), 2);
    let mut e = entry("\u{E000}+1");
    e.set_cursor(ANS_MARK.len_utf8());
    assert_eq!(e.shown("0.5"), ("0.5+1".into(), 3));
    assert_eq!(kinds("\u{E000}2")[0].0, Kind::Name);
}
