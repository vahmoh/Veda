// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `calculator::lexer`.

use super::*;

fn toks(text: &str) -> Vec<Tok> {
    tokenize(text, None).unwrap().into_iter().map(|t| t.tok).collect()
}

#[test]
fn signs_and_their_ascii_spellings_read_alike() {
    let n = |x| Tok::Num(Number::int(x));
    assert_eq!(toks("2×3÷4−1"), [n(2), Tok::Times, n(3), Tok::Divide, n(4), Tok::Minus, n(1)]);
    assert_eq!(toks("2*3/4-1"), toks("2×3÷4−1"));
    assert_eq!(toks("√9 + π"), [Tok::Sqrt, n(9), Tok::Plus, Tok::Word(Word::Pi)]);
    assert_eq!(
        toks("SQRT(9)+PI"),
        [Tok::Word(Word::Func(Func::Sqrt)), Tok::Open, n(9), Tok::Close, Tok::Plus, Tok::Word(Word::Pi)]
    );
    assert_eq!(toks("5²³√8"), [n(5), Tok::Square, Tok::Cbrt, n(8)]);
    assert_eq!(toks("2³"), [n(2), Tok::Cube]);
    assert_eq!(toks("4⁻¹"), [n(4), Tok::Inverse]);
    assert_eq!(toks("1<<2>>3"), [n(1), Tok::Shl, n(2), Tok::Shr, n(3)]);
}

#[test]
fn names() {
    let f = |f| Tok::Word(Word::Func(f));
    assert_eq!(toks("sin⁻¹(1)")[0], f(Func::Asin));
    assert_eq!(toks("tanh⁻¹ 0")[0], f(Func::Atanh));
    assert_eq!(toks("log₂(8)")[0], f(Func::Log2));
    assert_eq!(toks("log2(8)")[..2], [f(Func::Log2), Tok::Open]);
    assert_eq!(toks("log10(8)")[..2], [f(Func::Log), Tok::Open]);
    assert_eq!(toks("log 2")[0], f(Func::Log), "log of two");
    assert_eq!(toks("Ans mod 2")[..2], [Tok::Word(Word::Ans), Tok::Word(Word::Mod)]);
    assert_eq!(tokenize("2 + foo", None), Err(CalcError::Syntax(Syntax::UnknownName, 4)));
    assert_eq!(tokenize("2 # 3", None), Err(CalcError::Syntax(Syntax::Unexpected, 2)));
}

#[test]
fn exponents_and_e() {
    let n = |x| Tok::Num(x);
    assert_eq!(toks("2e3"), [n(Number::int(2000))]);
    assert_eq!(toks("2E−3"), [n(Number::fraction(2, 1000).unwrap())]);
    assert_eq!(toks("2e"), [n(Number::int(2)), Tok::Word(Word::E)]);
    assert_eq!(toks("2e+"), [n(Number::int(2)), Tok::Word(Word::E), Tok::Plus]);
    assert_eq!(tokenize("1.2.3", None), Err(CalcError::Syntax(Syntax::BadNumber, 0)));
    let spans: Vec<(usize, usize)> = tokenize("12 + 3.5", None).unwrap().iter().map(|t| (t.start, t.end)).collect();
    assert_eq!(spans, [(0, 2), (3, 4), (5, 8)]);
}

#[test]
fn numbers_in_a_base() {
    let hex = |t: &str| tokenize(t, Some(16)).map(|v| v.into_iter().map(|t| t.tok).collect::<Vec<_>>());
    let n = |x| Tok::Num(Number::int(x));
    assert_eq!(hex("FF AND 0f"), Ok(alloc::vec![n(255), Tok::Word(Word::And), n(15)]));
    assert_eq!(hex("add + dec"), Ok(alloc::vec![n(0xADD), Tok::Plus, n(0xDEC)]));
    assert_eq!(hex("ans xor 1"), Ok(alloc::vec![Tok::Word(Word::Ans), Tok::Word(Word::Xor), n(1)]));
    assert_eq!(tokenize("102", Some(2)), Err(CalcError::Syntax(Syntax::BadDigit, 2)));
    assert_eq!(tokenize("1 + zz", Some(16)), Err(CalcError::Syntax(Syntax::UnknownName, 4)));
    assert_eq!(tokenize("FFFFFFFFFFFFFFFF", Some(16)).map(|t| t[0].tok), Ok(n(u64::MAX as i128)));
    assert_eq!(tokenize("1FFFFFFFFFFFFFFFF", Some(16)), Err(CalcError::Overflow));
    assert_eq!(tokenize("777", Some(8)).map(|t| t[0].tok), Ok(n(0o777)));
}
