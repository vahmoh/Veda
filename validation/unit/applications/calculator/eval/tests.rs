// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `calculator::eval`.

use super::*;
use crate::lexer::tokenize;
use crate::parser::parse;

fn eval_with(text: &str, env: &Env) -> Result<Number, CalcError> {
    let tokens = tokenize(text, None)?;
    evaluate(&parse(&tokens, text.len())?, env)
}

fn eval(text: &str) -> Result<Number, CalcError> {
    eval_with(text, &Env::default())
}

fn q(n: i128, d: i128) -> Number {
    Number::fraction(n, d).unwrap()
}

fn near(text: &str, x: f64) {
    let v = eval(text).unwrap().to_f64();
    assert!((v - x).abs() <= 1e-12 * x.abs().max(1.0), "{text} = {v}, not {x}");
}

#[test]
fn arithmetic() {
    assert_eq!(eval("0.1+0.2").unwrap(), q(3, 10));
    assert_eq!(eval("2+3×4").unwrap(), Number::int(14));
    assert_eq!(eval("(2+3)×4").unwrap(), Number::int(20));
    assert_eq!(eval("1÷3×3").unwrap(), Number::ONE);
    assert_eq!(eval("2^10").unwrap(), Number::int(1024));
    assert_eq!(eval("−2²").unwrap(), Number::int(-4));
    assert_eq!(eval("(−2)²").unwrap(), Number::int(4));
    assert_eq!(eval("5!").unwrap(), Number::int(120));
    assert_eq!(eval("4⁻¹").unwrap(), q(1, 4));
    assert_eq!(eval("7 mod 3").unwrap(), Number::int(1));
    assert_eq!(eval("1÷0"), Err(CalcError::DivisionByZero));
    assert_eq!(eval("√−4"), Err(CalcError::Domain));
}

#[test]
fn percentages_as_calculators_have_them() {
    assert_eq!(eval("50+10%").unwrap(), Number::int(55));
    assert_eq!(eval("80−25%").unwrap(), Number::int(60));
    assert_eq!(eval("200×10%").unwrap(), Number::int(20));
    assert_eq!(eval("10%").unwrap(), q(1, 10));
    assert_eq!(eval("50÷10%").unwrap(), Number::int(500));
}

#[test]
fn functions() {
    assert_eq!(eval("sin(30)").unwrap(), q(1, 2));
    assert_eq!(eval("sin⁻¹(0.5)").unwrap(), Number::int(30));
    let rad = Env { angle: AngleUnit::Radians, ..Env::default() };
    assert_eq!(eval_with("sin(π)", &rad).unwrap(), Number::ZERO);
    assert_eq!(eval_with("cos(2π÷3)", &rad).unwrap(), q(-1, 2));
    assert_eq!(eval("log(1000)").unwrap(), Number::int(3));
    assert_eq!(eval("log(8, 2)").unwrap(), Number::int(3));
    assert_eq!(eval("log₂(1024)").unwrap(), Number::int(10));
    assert_eq!(eval("³√27").unwrap(), Number::int(3));
    assert_eq!(eval("root(32, 5)").unwrap(), Number::int(2));
    assert_eq!(eval("abs(−3.5)").unwrap(), q(7, 2));
    assert_eq!(eval("nCr(5, 2)").unwrap(), Number::int(10));
    assert_eq!(eval("gcd(12, 18)").unwrap(), Number::int(6));
    assert_eq!(eval("floor(−2.5)").unwrap(), Number::int(-3));
    assert_eq!(eval("round(2.5)").unwrap(), Number::int(3));
    assert_eq!(eval("cosh(0)").unwrap(), Number::ONE);
    near("ln(e)", 1.0);
    near("e^2", libm::exp(2.0));
    near("√2", core::f64::consts::SQRT_2);
    near("sinh(1)", libm::sinh(1.0));
    assert_eq!(eval("atanh(1)"), Err(CalcError::Domain));
    assert_eq!(eval("sin(1, 2)"), Err(CalcError::Arguments("sin", "one number")));
    assert_eq!(eval("gcd(4)"), Err(CalcError::Arguments("gcd", "two numbers")));
}

#[test]
fn ans_is_the_last_result() {
    let env = Env { ans: q(1, 3), ..Env::default() };
    assert_eq!(eval_with("Ans×3", &env).unwrap(), Number::ONE);
    assert_eq!(eval_with("2Ans", &env).unwrap(), q(2, 3));
    assert_eq!(eval("Ans+1").unwrap(), Number::ONE);
}

#[test]
fn bitwise_operators_belong_to_programmer_mode() {
    assert_eq!(eval("5 and 3"), Err(CalcError::NotInMode));
}

fn word(text: &str, size: WordSize) -> Result<i64, CalcError> {
    let tokens = tokenize(text, Some(16))?;
    evaluate_word(&parse(&tokens, text.len())?, size, 0)
}

#[test]
fn whole_numbers_of_a_size() {
    use WordSize::*;
    assert_eq!(word("FF + 1", Byte), Ok(0));
    assert_eq!(word("7F + 1", Byte), Ok(-128));
    assert_eq!(word("FF", Byte), Ok(-1));
    assert_eq!(word("FF", Word), Ok(255));
    assert_eq!(word("F0 AND 3C", Qword), Ok(0x30));
    assert_eq!(word("F0 OR 0F", Byte), Ok(-1));
    assert_eq!(word("F0 XOR FF", Qword), Ok(0x0F));
    assert_eq!(word("NOT 0", Dword), Ok(-1));
    assert_eq!(word("F NAND 3", Byte), Ok(!3));
    assert_eq!(word("1 << 4", Qword), Ok(16));
    assert_eq!(word("1 << 40", Dword), Ok(0));
    assert_eq!(word("80 >> 3", Byte), Ok(-16), "arithmetic: the sign stays");
    assert_eq!(word("81 ROL 1", Byte), Ok(3));
    assert_eq!(word("81 ROR 1", Byte), Ok(-64));
    assert_eq!(word("A ÷ 3", Qword), Ok(3));
    assert_eq!(word("−A mod 3", Qword), Ok(-1));
    assert_eq!(word("A ÷ 0", Qword), Err(CalcError::DivisionByZero));
    assert_eq!(word("2^A", Word), Ok(1024));
    assert_eq!(word("2^10", Word), Ok(0), "2^16 overflows a word");
    assert_eq!(word("10²", Qword), Ok(256));
    assert!(word("sin 1", Qword).is_err());
    assert_eq!(Qword.wrap(i64::MAX as i128 + 1), i64::MIN);
    assert_eq!(Byte.unsigned(-1), 255);
    assert_eq!(Qword.unsigned(-1), u64::MAX);
}

#[test]
fn rotations() {
    assert_eq!(rotate(0b1000_0001, 1, 8, true), 0b0000_0011);
    assert_eq!(rotate(0b1000_0001, 1, 8, false), 0b1100_0000);
    assert_eq!(rotate(1, 63, 64, true), 1 << 63);
    assert_eq!(rotate(0xAB, 0, 8, true), 0xAB);
}
