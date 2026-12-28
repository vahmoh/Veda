// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `calculator::store`.

use super::*;
use crate::calculator::Key;

#[test]
fn what_is_saved_reads_back() {
    let mut c = Calculator::new();
    c.set_mode(Mode::Scientific);
    c.angle = AngleUnit::Radians;
    c.type_text("1/3=");
    c.press(Key::MemoryStore);
    c.type_text("2^0.5=");
    c.set_mode(Mode::Programmer);
    c.set_base(Base::Hex);
    c.set_word_size(WordSize::Word);
    c.type_text("FF+1=");
    c.converter.set_category(4);
    c.converter.set_to(2);
    let text = save(&c);
    let back = load(&text);
    assert_eq!(save(&back), text);
    assert_eq!(back.mode(), Mode::Programmer);
    assert_eq!(back.angle, AngleUnit::Radians);
    assert_eq!(back.memory(), Number::fraction(1, 3));
    assert_eq!(back.history().len(), 3);
    assert_eq!(back.history()[1].result, Number::Approx(core::f64::consts::SQRT_2));
    assert_eq!(back.history()[2].programmer, Some((Base::Hex, WordSize::Word)));
    assert_eq!((back.converter.category, back.converter.to), (4, 2));
    assert_eq!(back.ans(), Number::Approx(core::f64::consts::SQRT_2), "the last result carries on");
}

#[test]
fn damage_loses_only_what_it_damaged() {
    let c = load(
        "calculator 1\nmode nonsense\nangle gradians\nmemory 1/0\nhistory\tbad\t-\t-\t1+1\nhistory\t2/1\t-\t-\t1+1\nconverter 99 99\n",
    );
    assert_eq!(c.mode(), Mode::Standard);
    assert_eq!(c.angle, AngleUnit::Gradians);
    assert_eq!(c.memory(), None);
    assert_eq!(c.history().len(), 1);
    assert_eq!(c.history()[0].result, Number::int(2));
    let c = load("");
    assert_eq!(c.mode(), Mode::Standard);
    assert_eq!(read_number("pi 1/6"), Number::fraction(1, 6).unwrap().mul(Number::PI).ok());
    assert_eq!(read_number(&number_text(Number::Approx(0.1))), Some(Number::Approx(0.1)));
}
