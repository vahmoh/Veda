// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `calculator::number`.

use super::*;

fn q(n: i128, d: i128) -> Number {
    Number::fraction(n, d).unwrap()
}

fn approx_eq(n: Number, x: f64) -> bool {
    let v = n.to_f64();
    (v - x).abs() <= 1e-12 * x.abs().max(1.0)
}

#[test]
fn fractions_stay_exact() {
    let tenth = q(1, 10);
    assert_eq!(tenth.add(q(2, 10)).unwrap(), q(3, 10));
    assert_eq!(q(1, 3).mul(Number::int(3)).unwrap(), Number::ONE);
    assert_eq!(Number::int(7).div(Number::int(2)).unwrap(), q(7, 2));
    assert_eq!(q(1, 2).sub(q(1, 2)).unwrap(), Number::ZERO);
    assert_eq!(Number::int(1).div(Number::ZERO), Err(CalcError::DivisionByZero));
    // Too large for 128 bits: the float, not a wrong fraction.
    let big = Number::int(i128::MAX / 2);
    let sum = big.add(big).unwrap().add(big).unwrap();
    assert!(!sum.is_exact() && approx_eq(sum, 1.5 * i128::MAX as f64));
    // Denominators too fine for long division become floats.
    let tiny = Number::ONE.div(Number::int(10).powi(37).unwrap()).unwrap();
    assert!(!tiny.is_exact() && approx_eq(tiny, 1e-37));
    assert!(Number::int(i128::MIN).to_f64() < 0.0);
}

#[test]
fn multiples_of_pi_stay_exact() {
    let two_pi = Number::PI.mul(Number::int(2)).unwrap();
    assert_eq!(two_pi, Number::Pi(Ratio::from_integer(2)));
    assert_eq!(two_pi.div(Number::PI).unwrap(), Number::int(2));
    assert_eq!(Number::PI.sub(Number::PI).unwrap(), Number::ZERO);
    assert!(approx_eq(Number::PI.add(Number::ONE).unwrap(), core::f64::consts::PI + 1.0));
    assert!(!Number::PI.mul(Number::PI).unwrap().is_exact());
}

#[test]
fn powers_and_roots() {
    assert_eq!(Number::int(2).powi(10).unwrap(), Number::int(1024));
    assert_eq!(Number::int(2).powi(-2).unwrap(), q(1, 4));
    assert_eq!(q(2, 3).powi(3).unwrap(), q(8, 27));
    assert_eq!(Number::ZERO.powi(0).unwrap(), Number::ONE);
    assert_eq!(Number::ZERO.powi(-1), Err(CalcError::DivisionByZero));
    assert_eq!(Number::int(8).pow(q(1, 3)).unwrap(), Number::int(2));
    assert_eq!(Number::int(-8).pow(q(1, 3)).unwrap(), Number::int(-2));
    assert_eq!(Number::int(-8).pow(q(2, 3)).unwrap(), Number::int(4));
    assert_eq!(Number::int(-4).pow(q(1, 2)), Err(CalcError::Domain));
    assert_eq!(q(9, 4).sqrt().unwrap(), q(3, 2));
    assert_eq!(Number::int(-1).sqrt(), Err(CalcError::Domain));
    assert!(approx_eq(Number::int(2).sqrt().unwrap(), core::f64::consts::SQRT_2));
    assert_eq!(Number::int(-27).root(3).unwrap(), Number::int(-3));
    assert!(approx_eq(Number::int(-2).pow(q(1, 3)).unwrap(), -libm::cbrt(2.0)));
    assert!(approx_eq(Number::int(2).pow(Number::Approx(0.5)).unwrap(), core::f64::consts::SQRT_2));
    assert!(approx_eq(Number::E.pow(Number::int(2)).unwrap(), libm::exp(2.0)));
    // Large powers become floats, then overflow.
    assert!(!Number::int(10).powi(40).unwrap().is_exact());
    assert_eq!(Number::int(10).powi(400), Err(CalcError::Overflow));
    assert_eq!(Number::int(2).powi(i128::MAX).err(), Some(CalcError::Overflow));
    assert_eq!(Number::ONE.powi(i128::MIN).unwrap(), Number::ONE);
}

#[test]
fn factorials() {
    assert_eq!(Number::int(0).factorial().unwrap(), Number::ONE);
    assert_eq!(Number::int(5).factorial().unwrap(), Number::int(120));
    assert_eq!(Number::int(33).factorial().unwrap(), Number::int(8_683_317_618_811_886_495_518_194_401_280_000_000));
    assert!(approx_eq(Number::int(34).factorial().unwrap(), 2.952_327_990_396_041_4e38));
    assert!(Number::int(170).factorial().is_ok());
    assert_eq!(Number::int(171).factorial(), Err(CalcError::Overflow));
    assert_eq!(Number::int(-1).factorial(), Err(CalcError::Domain));
    assert!(approx_eq(q(1, 2).factorial().unwrap(), 0.886_226_925_452_758));
}

#[test]
fn logarithms() {
    assert_eq!(Number::int(1000).log(Number::int(10)).unwrap(), Number::int(3));
    assert_eq!(q(1, 1000).log(Number::int(10)).unwrap(), Number::int(-3));
    assert_eq!(q(1, 8).log(Number::int(2)).unwrap(), Number::int(-3));
    assert_eq!(Number::ONE.ln().unwrap(), Number::ZERO);
    assert!(approx_eq(Number::int(2).log(Number::int(10)).unwrap(), libm::log10(2.0)));
    assert!(approx_eq(Number::E.ln().unwrap(), 1.0));
    assert_eq!(Number::ZERO.ln(), Err(CalcError::Domain));
    assert_eq!(Number::int(-5).log(Number::int(10)), Err(CalcError::Domain));
    assert_eq!(Number::int(5).log(Number::ONE), Err(CalcError::Domain));
}

#[test]
fn exact_angles() {
    use AngleUnit::*;
    let sin = |x: Number, u| x.trig(Trig::Sin, u).unwrap();
    assert_eq!(sin(Number::int(30), Degrees), q(1, 2));
    assert_eq!(sin(Number::int(180), Degrees), Number::ZERO);
    assert_eq!(sin(Number::int(-90), Degrees), Number::int(-1));
    assert_eq!(sin(Number::int(3630), Degrees), q(1, 2), "ten turns and 30°");
    assert_eq!(sin(Number::PI, Radians), Number::ZERO);
    assert_eq!(sin(q(1, 6).mul(Number::PI).unwrap(), Radians), q(1, 2));
    assert_eq!(Number::int(100).trig(Trig::Sin, Gradians).unwrap(), Number::ONE);
    assert_eq!(Number::int(60).trig(Trig::Cos, Degrees).unwrap(), q(1, 2));
    assert_eq!(Number::PI.trig(Trig::Cos, Radians).unwrap(), Number::int(-1));
    assert_eq!(Number::int(45).trig(Trig::Tan, Degrees).unwrap(), Number::ONE);
    assert_eq!(Number::int(135).trig(Trig::Tan, Degrees).unwrap(), Number::int(-1));
    assert_eq!(Number::int(90).trig(Trig::Tan, Degrees), Err(CalcError::Undefined));
    assert_eq!(Number::int(-270).trig(Trig::Tan, Degrees), Err(CalcError::Undefined));
    // Other angles are floats, computed within a turn.
    assert!(approx_eq(sin(Number::int(60), Degrees), 3f64.sqrt() / 2.0));
    let far = Number::int(360 * 10i128.pow(17) + 40);
    assert!(approx_eq(sin(far, Degrees), libm::sin(40f64.to_radians())), "within a turn, however far");
    assert!(approx_eq(sin(Number::ONE, Radians), libm::sin(1.0)));
    assert!(approx_eq(Number::Approx(0.5).trig(Trig::Cos, Radians).unwrap(), libm::cos(0.5)));
}

#[test]
fn exact_inverse_angles() {
    use AngleUnit::*;
    assert_eq!(q(1, 2).inverse_trig(Trig::Sin, Degrees).unwrap(), Number::int(30));
    assert_eq!(q(1, 2).inverse_trig(Trig::Sin, Radians).unwrap(), Number::Pi(Ratio::new(1, 6)));
    assert_eq!(q(-1, 2).inverse_trig(Trig::Cos, Degrees).unwrap(), Number::int(120));
    assert_eq!(Number::ONE.inverse_trig(Trig::Cos, Gradians).unwrap(), Number::ZERO);
    assert_eq!(Number::ONE.inverse_trig(Trig::Tan, Degrees).unwrap(), Number::int(45));
    assert_eq!(Number::int(-1).inverse_trig(Trig::Tan, Radians).unwrap(), Number::Pi(Ratio::new(-1, 4)));
    assert_eq!(Number::int(2).inverse_trig(Trig::Sin, Degrees), Err(CalcError::Domain));
    assert!(approx_eq(Number::int(2).inverse_trig(Trig::Tan, Radians).unwrap(), libm::atan(2.0)));
    // Round trips.
    let a = q(1, 2).inverse_trig(Trig::Sin, Radians).unwrap();
    assert_eq!(a.trig(Trig::Sin, Radians).unwrap(), q(1, 2));
}

#[test]
fn remainders_floors_and_choices() {
    assert_eq!(Number::int(7).modulo(Number::int(3)).unwrap(), Number::int(1));
    assert_eq!(Number::int(-7).modulo(Number::int(3)).unwrap(), Number::int(2));
    assert_eq!(Number::int(7).modulo(Number::int(-3)).unwrap(), Number::int(-2));
    assert_eq!(q(7, 2).modulo(Number::int(1)).unwrap(), q(1, 2));
    assert_eq!(Number::int(5).modulo(Number::ZERO), Err(CalcError::DivisionByZero));
    assert!(approx_eq(Number::Approx(5.5).modulo(Number::int(2)).unwrap(), 1.5));
    assert_eq!(q(7, 2).floor().unwrap(), Number::int(3));
    assert_eq!(q(-7, 2).ceil().unwrap(), Number::int(-3));
    assert_eq!(q(5, 2).round().unwrap(), Number::int(3));
    assert_eq!(q(-5, 2).round().unwrap(), Number::int(-3));
    assert_eq!(choose(Number::int(5), Number::int(2), false).unwrap(), Number::int(10));
    assert_eq!(choose(Number::int(5), Number::int(2), true).unwrap(), Number::int(20));
    assert_eq!(choose(Number::int(60), Number::int(30), false).unwrap(), Number::int(118_264_581_564_861_424));
    assert_eq!(choose(Number::int(3), Number::int(5), false).unwrap(), Number::ZERO);
    assert_eq!(choose(q(1, 2), Number::int(1), false), Err(CalcError::NotInteger));
    assert_eq!(gcd(Number::int(12), Number::int(18)).unwrap(), Number::int(6));
    assert_eq!(lcm(Number::int(4), Number::int(6)).unwrap(), Number::int(12));
    assert_eq!(lcm(Number::int(-4), Number::int(6)).unwrap(), Number::int(12));
}

#[test]
fn floats_never_give_nan_or_negative_zero() {
    assert_eq!(approx(f64::NAN), Err(CalcError::Domain));
    assert_eq!(approx(f64::INFINITY), Err(CalcError::Overflow));
    assert_eq!(approx(-0.0).unwrap(), Number::Approx(0.0));
    assert!(Number::Approx(0.0).neg().to_f64().is_sign_positive());
    assert_eq!(Number::Approx(1e308).mul(Number::int(10)), Err(CalcError::Overflow));
}
