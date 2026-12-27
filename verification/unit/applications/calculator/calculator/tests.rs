// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `calculator::calculator`.

use super::*;

/// Presses keys written as text: digits, operators and `=` as typed, names in braces
/// (`{sqrt}`).
fn keys(c: &mut Calculator, script: &str) {
    let mut rest = script;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('{') {
            let end = after.find('}').unwrap();
            let key = match &after[..end] {
                "sqrt" => Key::SquareRoot,
                "cbrt" => Key::CubeRoot,
                "sq" => Key::Square,
                "inv" => Key::Reciprocal,
                "neg" => Key::Negate,
                "sin" => Key::Function(Func::Sin),
                "back" => Key::Backspace,
                "ce" => Key::ClearEntry,
                "c" => Key::Clear,
                "pi" => Key::Pi,
                "ms" => Key::MemoryStore,
                "mr" => Key::MemoryRecall,
                "m+" => Key::MemoryAdd,
                "root" => Key::Root,
                "left" => Key::Left,
                "exp" => Key::Exponent,
                "and" => Key::And,
                "not" => Key::Not,
                "shl" => Key::ShiftLeft,
                other => panic!("no key {other}"),
            };
            c.press(key);
            rest = &after[end + 1..];
        } else {
            let ch = rest.chars().next().unwrap();
            c.type_text(&rest[..ch.len_utf8()]);
            rest = &rest[ch.len_utf8()..];
        }
    }
}

fn run(script: &str) -> Screen {
    let mut c = Calculator::new();
    keys(&mut c, script);
    c.screen()
}

#[test]
fn typing_and_working_out() {
    let s = run("2+3*4");
    assert_eq!((s.main.as_str(), s.preview.as_deref()), ("2+3×4", Some("14")));
    let s = run("2+3*4=");
    assert_eq!((s.above.as_str(), s.main.as_str(), s.is_result), ("2+3×4 =", "14", true));
    assert_eq!(run("0.1+0.2=").main, "0.3");
    assert_eq!(run("1/3*3=").main, "1");
    assert_eq!(run("(1+2").ghost, 1);
    assert_eq!(run("(1+2=").above, "(1+2) =");
    assert_eq!(run("12").preview, None, "a lone number is no news");
    assert_eq!(run("1/0=").error.as_deref(), Some("Can't divide by zero"));
    assert_eq!(run("2+=").error.as_deref(), Some("Missing a number"));
}

#[test]
fn after_a_result() {
    assert_eq!(run("2+3=*2=").main, "10", "an operator carries the result on");
    assert_eq!(run("2+3=7").main, "7", "a number starts afresh");
    assert_eq!(run("2+3===").main, "11", "= repeats the last operation");
    assert_eq!(run("10/4==").main, "0.625");
    assert_eq!(run("1/3=*3=").main, "1", "the result carried on exactly");
    let s = run("1/3=+");
    assert_eq!(s.main, "0.3333333333333333+");
    assert_eq!(run("84={back}").main, "8", "a result is edited as digits");
    assert_eq!(run("9={sqrt}=").main, "3");
    assert_eq!(run("2+3={neg}").main, "\u{2212}5");
}

#[test]
fn keys_that_apply_to_the_number() {
    assert_eq!(run("9{sqrt}").main, "√9");
    assert_eq!(run("9{sqrt}=").main, "3");
    assert_eq!(run("30{sin}=").main, "0.5");
    assert_eq!(run("{sin}30=").main, "0.5");
    assert_eq!(run("5{sq}=").main, "25");
    assert_eq!(run("4{inv}=").main, "0.25");
    assert_eq!(run("{sq}").main, "", "nothing to square");
    assert_eq!(run("8{root}3=").main, "2");
    assert_eq!(run("27{cbrt}=").main, "3");
    assert_eq!(run("5{neg}").main, "\u{2212}5");
    assert_eq!(run("5-3{neg}").main, "5\u{2212}(\u{2212}3)");
    assert_eq!(run("2{pi}=").main, "6.28318530717959", "π's multiples are shown as floats are");
    assert_eq!(run("1.5{exp}3=").main, "1,500");
}

#[test]
fn operators_replace_one_another() {
    assert_eq!(run("5+*").main, "5×");
    assert_eq!(run("5*-").main, "5×\u{2212}");
    assert_eq!(run("5*-+").main, "5+");
    assert_eq!(run("+").main, "0+");
    assert_eq!(run("-5").main, "\u{2212}5");
    assert_eq!(run("(*").main, "(");
    assert_eq!(run("50+10%=").main, "55");
}

#[test]
fn points_and_clearing() {
    assert_eq!(run("1.2.3").main, "1.23");
    assert_eq!(run(".5").main, "0.5");
    assert_eq!(run("2+.").main, "2+0.");
    assert_eq!(run("12+34{ce}").main, "12+");
    assert_eq!(run("12+34{c}").main, "");
    assert_eq!(run("12+34{back}{back}{back}").main, "12");
    assert_eq!(run("1)").main, "1", "nothing to close");
    let s = run("12+34{left}{left}5");
    assert_eq!((s.main.as_str(), s.caret), ("12+534", Some(4)));
}

#[test]
fn memory() {
    let mut c = Calculator::new();
    keys(&mut c, "2+3={ms}{c}10*{mr}=");
    assert_eq!(c.screen().main, "50");
    keys(&mut c, "{m+}");
    assert_eq!(c.memory(), Some(Number::int(55)));
    keys(&mut c, "{c}1/3={ms}{c}{mr}*3=");
    assert_eq!(c.screen().main, "1", "memory keeps fractions exactly");
}

#[test]
fn history_recalls_results() {
    let mut c = Calculator::new();
    keys(&mut c, "2+3=4*5=");
    assert_eq!(c.history().len(), 2);
    assert_eq!(c.history()[0].expression, "2+3");
    c.recall_history(0);
    assert_eq!(c.screen().main, "5");
    keys(&mut c, "+1=");
    assert_eq!(c.screen().main, "6");
    for _ in 0..HISTORY_MAX + 5 {
        keys(&mut c, "1+1=");
    }
    assert_eq!(c.history().len(), HISTORY_MAX);
}

#[test]
fn scientific_settings() {
    let mut c = Calculator::new();
    c.set_mode(Mode::Scientific);
    c.angle = AngleUnit::Radians;
    keys(&mut c, "{pi}{sin}=");
    assert_eq!(c.screen().main, "0");
    c.style.scientific = true;
    keys(&mut c, "{c}1234=");
    assert_eq!(c.screen().main, "1.234E+3");
}

#[test]
fn programmer_mode() {
    let mut c = Calculator::new();
    c.set_mode(Mode::Programmer);
    c.set_base(Base::Hex);
    keys(&mut c, "FF{and}0F=");
    assert_eq!(c.screen().main, "F");
    assert_eq!(c.word_value(), Some(15));
    keys(&mut c, "{c}1{shl}4=");
    assert_eq!(c.screen().main, "10");
    c.set_base(Base::Dec);
    assert_eq!(c.expression(), "16");
    keys(&mut c, "{c}{not}0=");
    assert_eq!(c.screen().main, "\u{2212}1");
    c.set_base(Base::Hex);
    assert_eq!(c.screen().main, "FFFF FFFF FFFF FFFF");
    c.set_word_size(WordSize::Byte);
    keys(&mut c, "{c}7F+1=");
    assert_eq!(c.screen().main, "80");
    keys(&mut c, "{c}9");
    keys(&mut c, "G");
    assert_eq!(c.expression(), "9G", "not a digit: typed as text, an error at =");
    c.set_base(Base::Dec);
    keys(&mut c, "{c}12 and 10=");
    assert_eq!(c.screen().main, "8", "letters that are not digits of the base are words");
    c.set_base(Base::Hex);
    keys(&mut c, "{c}");
    c.set_base(Base::Bin);
    keys(&mut c, "1012");
    assert_eq!(c.expression(), "101", "digits beyond the base are refused");
    c.toggle_bit(1);
    assert_eq!(c.word_value(), Some(0b111));
    assert_eq!(format_word(-1, Base::Bin, WordSize::Byte, true), "1111 1111");
    assert_eq!(format_word(1_234_567, Base::Dec, WordSize::Qword, true), "1,234,567");
    assert_eq!(format_word(0x1F, Base::Oct, WordSize::Qword, false), "37");
}

#[test]
fn the_converter() {
    let mut c = Calculator::new();
    c.set_mode(Mode::Converter);
    c.converter.set_category(4); // Temperature: °C to °F.
    keys(&mut c, "{c}100");
    assert_eq!(c.screen().preview.as_deref(), Some("212"));
    c.converter.swap();
    assert_eq!(c.converter.input(), "212");
    assert_eq!(c.screen().preview.as_deref(), Some("100"));
    keys(&mut c, "{c}");
    assert_eq!(c.screen().main, "0");
    assert_eq!(c.screen().preview.as_deref(), Some("\u{2212}17.77777777777778"));
}

#[test]
fn pasting() {
    let mut c = Calculator::new();
    c.paste("1,234.5 * 2");
    assert_eq!(c.expression(), "1,234.5 × 2", "commas between operators are left alone");
    c.press(Key::Clear);
    c.paste("1,234.5");
    assert_eq!(c.expression(), "1234.5");
    c.press(Key::Clear);
    c.paste("sqrt(16) + pi");
    c.press(Key::Equals);
    assert_eq!(c.screen().main, "7.14159265358979");
}

#[test]
fn expressions_set_whole_are_written_with_the_keys_signs() {
    let mut c = Calculator::new();
    c.set_expression("12*(3+4)/2-1e-3");
    assert_eq!(c.expression(), "12×(3+4)÷2\u{2212}1e\u{2212}3");
    c.press(Key::Equals);
    assert_eq!(c.screen().main, "41.999");
    c.set_expression("2*PI + sqrt(16) + spin");
    assert_eq!(c.expression(), "2×π + √(16) + spin", "only whole names");
}

#[test]
fn errors_point_at_their_place() {
    let s = run("2+(3*)=");
    assert_eq!(s.error.as_deref(), Some("Missing a number"));
    assert_eq!(s.error_at, Some("2+(3×".len()));
    let mut c = Calculator::new();
    keys(&mut c, "2+");
    assert!(c.is_unfinished());
}
