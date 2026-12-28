// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `calculator::format`.

use super::*;

fn q(n: i128, d: i128) -> Number {
    Number::fraction(n, d).unwrap()
}

fn show(n: Number) -> String {
    format(n, &Style::default())
}

#[test]
fn fractions_in_decimal() {
    assert_eq!(show(q(3, 10)), "0.3");
    assert_eq!(show(q(1, 3)), "0.3333333333333333");
    assert_eq!(show(q(2, 3)), "0.6666666666666667");
    assert_eq!(show(q(-7, 2)), "\u{2212}3.5");
    assert_eq!(show(q(1, 8)), "0.125");
    assert_eq!(show(Number::int(1_234_567)), "1,234,567");
    assert_eq!(show(q(1_234_567_891, 1000)), "1,234,567.891");
    assert_eq!(show(Number::int(0)), "0");
    assert_eq!(show(q(1, 10_000_000)), "0.0000001");
    assert_eq!(show(q(1, 100_000_000)), "1E\u{2212}8");
    assert_eq!(show(q(999_999_999_999_999_999, 1_000_000_000_000_000_000)), "1");
    assert_eq!(show(q(99_999_999_999_999_999, 10)), "1E+16", "rounded beyond the digits shown");
}

#[test]
fn whole_numbers_in_full_up_to_twenty_one_digits() {
    assert_eq!(show(Number::int(2_432_902_008_176_640_000)), "2,432,902,008,176,640,000");
    let style = Style { grouping: false, ..Style::default() };
    assert_eq!(format(Number::int(10i128.pow(20)), &style), "100000000000000000000");
    assert_eq!(format(Number::int(10i128.pow(21)), &style), "1E+21");
    assert_eq!(format(Number::int(2i128.pow(100)), &style), "1.267650600228229E+30");
    assert_eq!(format(Number::int(-(10i128.pow(30))), &Style::PLAIN), "-1E+30");
}

#[test]
fn floats_hide_their_binary_rounding() {
    assert_eq!(show(Number::Approx(0.1 + 0.2)), "0.3");
    assert_eq!(show(Number::Approx(1.1 * 1.1)), "1.21");
    assert_eq!(show(Number::Approx(core::f64::consts::SQRT_2)), "1.4142135623731");
    assert_eq!(show(Number::Approx(core::f64::consts::PI)), "3.14159265358979");
    assert_eq!(show(Number::PI), "3.14159265358979");
    assert_eq!(show(Number::Approx(1.5e300)), "1.5E+300");
    assert_eq!(show(Number::Approx(-2.5e-12)), "\u{2212}2.5E\u{2212}12");
    assert_eq!(show(Number::Approx(123_456_789_012_345.6)), "123,456,789,012,346");
    assert_eq!(show(Number::Approx(9_999_999_999_999_998.0)), "1E+16");
}

#[test]
fn scientific_on_request() {
    let sci = Style { scientific: true, ..Style::default() };
    assert_eq!(format(Number::int(1234), &sci), "1.234E+3");
    assert_eq!(format(q(1, 4), &sci), "2.5E\u{2212}1");
    assert_eq!(format(Number::int(0), &sci), "0");
}

#[test]
fn rounding_carries_and_halves_go_up() {
    let three = Style { digits: 3, ..Style::default() };
    assert_eq!(format(q(9995, 10_000), &three), "1");
    assert_eq!(format(q(1235, 10_000), &three), "0.124");
    assert_eq!(format(q(-1235, 10_000), &three), "\u{2212}0.124");
    assert_eq!(format(q(1, 3), &three), "0.333");
    assert_eq!(format(q(99_950, 1), &three), "99,950", "whole numbers in full");
    assert_eq!(format(q(999_951, 10), &three), "1E+5");
}

#[test]
fn fractions_as_fractions() {
    assert_eq!(fraction_text(q(3, 4), &Style::PLAIN).as_deref(), Some("3/4"));
    assert_eq!(fraction_text(q(-10_001, 3), &Style::default()).as_deref(), Some("\u{2212}10,001/3"));
    assert_eq!(fraction_text(Number::int(4), &Style::PLAIN), None);
    assert_eq!(fraction_text(Number::PI, &Style::PLAIN), None);
    assert_eq!(fraction_text(q(1, 10_000_000), &Style::PLAIN), None);
}

#[test]
fn literals_read_exactly() {
    assert_eq!(parse_decimal("12.5"), Some(q(25, 2)));
    assert_eq!(parse_decimal(".5"), Some(q(1, 2)));
    assert_eq!(parse_decimal("5."), Some(Number::int(5)));
    assert_eq!(parse_decimal("6.02E23"), Some(Number::int(602_000_000_000_000_000_000_000)));
    assert_eq!(parse_decimal("1e\u{2212}3"), Some(q(1, 1000)));
    assert_eq!(parse_decimal("1E+2"), Some(Number::int(100)));
    assert_eq!(parse_decimal("0.1"), Some(q(1, 10)));
    // Too many digits for a fraction: the float.
    let long = parse_decimal("3.14159265358979323846264338327950288419716939937510").unwrap();
    assert!(!long.is_exact() && (long.to_f64() - core::f64::consts::PI).abs() < 1e-15);
    assert!(!parse_decimal("1E300").unwrap().is_exact());
    assert_eq!(parse_decimal("1E400"), None, "beyond the floats");
    for bad in ["", ".", "1.2.3", "1E", "E5", "1E+", "12a", "-1"] {
        assert_eq!(parse_decimal(bad), None, "{bad}");
    }
}

#[test]
fn text_that_reads_back_the_same() {
    assert_eq!(exact_text(q(1, 8)), "0.125");
    assert_eq!(exact_text(Number::int(42)), "42");
    assert_eq!(exact_text(q(-5, 2)), "(\u{2212}2.5)");
    assert_eq!(exact_text(q(1, 3)), "(1÷3)");
    assert_eq!(exact_text(q(-1, 3)), "(\u{2212}1÷3)");
    assert_eq!(exact_text(Number::PI), "(π)");
    assert_eq!(exact_text(q(1, 6).mul(Number::PI).unwrap()), "(π÷6)");
    assert_eq!(exact_text(Number::int(-2).mul(Number::PI).unwrap()), "(\u{2212}2π)");
    assert_eq!(exact_text(Number::Approx(core::f64::consts::SQRT_2)), "1.4142135623730951");
    assert_eq!(exact_text(Number::Approx(-1.5e-20)), "(\u{2212}1.5E\u{2212}20)");
    assert_eq!(exact_text(q(1, 10i128.pow(12))), "1E\u{2212}12");
}
