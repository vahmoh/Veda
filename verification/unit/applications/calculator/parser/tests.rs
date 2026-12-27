// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `calculator::parser`.

use super::*;
use crate::lexer::tokenize;
use alloc::format;
use alloc::string::String;

/// The tree as a string of nested calls, for comparing.
fn tree(text: &str) -> String {
    fn show(n: &Node) -> String {
        match &n.expr {
            Expr::Num(x) => format!("{}", x.to_f64()),
            Expr::Ans => "ans".into(),
            Expr::Neg(a) => format!("neg({})", show(a)),
            Expr::Not(a) => format!("not({})", show(a)),
            Expr::Bin(op, a, b) => format!("{op:?}({}, {})", show(a), show(b)),
            Expr::Post(op, a) => format!("{op:?}({})", show(a)),
            Expr::Call(f, args) => {
                let args: alloc::vec::Vec<String> = args.iter().map(show).collect();
                format!("{f:?}({})", args.join(", "))
            }
        }
    }
    match tokenize(text, None).and_then(|t| parse(&t, text.len())) {
        Ok(n) => show(&n),
        Err(e) => format!("error {e:?}"),
    }
}

#[test]
fn precedence_and_associativity() {
    assert_eq!(tree("2+3×4"), "Add(2, Mul(3, 4))");
    assert_eq!(tree("2^3^2"), "Pow(2, Pow(3, 2))");
    assert_eq!(tree("−2^2"), "neg(Pow(2, 2))");
    assert_eq!(tree("−2×3"), "Mul(neg(2), 3)");
    assert_eq!(tree("8÷4÷2"), "Div(Div(8, 4), 2)");
    assert_eq!(tree("2^−3"), "Pow(2, neg(3))");
    assert_eq!(tree("−3!"), "neg(Factorial(3))");
    assert_eq!(tree("2^3!"), "Pow(2, Factorial(3))");
    assert_eq!(tree("50+10%"), "Add(50, Percent(10))");
    assert_eq!(tree("7 mod 3 + 1"), "Add(Mod(7, 3), 1)");
}

#[test]
fn side_by_side_multiplies() {
    assert_eq!(tree("2π"), format!("Mul(2, {})", core::f64::consts::PI));
    assert_eq!(tree("3(4+5)"), "Mul(3, Add(4, 5))");
    assert_eq!(tree("(1)(2)"), "Mul(1, 2)");
    assert_eq!(tree("1÷2π"), format!("Mul(Div(1, 2), {})", core::f64::consts::PI));
    assert_eq!(tree("2√9"), "Mul(2, Sqrt(9))");
    assert_eq!(tree("2 sin(30)"), "Mul(2, Sin(30))");
    assert_eq!(tree("2Ans"), "Mul(2, ans)");
    assert!(tree("2 3").starts_with("error"));
}

#[test]
fn functions_and_roots() {
    assert_eq!(tree("sin(30)"), "Sin(30)");
    assert_eq!(tree("sin 30 + 1"), "Add(Sin(30), 1)");
    assert_eq!(tree("sin(30)²"), "Square(Sin(30))");
    assert_eq!(tree("√4^2"), "Sqrt(Pow(4, 2))");
    assert_eq!(tree("√2×3"), "Mul(Sqrt(2), 3)");
    assert_eq!(tree("³√8"), "Cbrt(8)");
    assert_eq!(tree("nCr(5, 2)"), "NCr(5, 2)");
    assert_eq!(tree("log(8, 2)"), "Log(8, 2)");
}

#[test]
fn parentheses_close_at_the_end() {
    assert_eq!(tree("sin(30"), "Sin(30)");
    assert_eq!(tree("(1+2)×(3"), "Mul(Add(1, 2), 3)");
    assert_eq!(tree("2×(3+(4"), "Mul(2, Add(3, 4))");
    let tokens = tokenize("2×(3+(4", None).unwrap();
    assert_eq!(open_parens(&tokens), 2);
}

#[test]
fn errors_say_where() {
    let err = |t: &str| tokenize(t, None).and_then(|tokens| parse(&tokens, t.len())).err();
    assert_eq!(err(""), Some(CalcError::Syntax(Syntax::Empty, 0)));
    assert_eq!(err("2+"), Some(CalcError::Syntax(Syntax::MissingOperand, 2)));
    assert_eq!(err("2+)"), Some(CalcError::Syntax(Syntax::UnmatchedParen, 2)));
    assert_eq!(err("2)"), Some(CalcError::Syntax(Syntax::UnmatchedParen, 1)));
    assert_eq!(err("×3"), Some(CalcError::Syntax(Syntax::MissingOperand, 0)));
    assert_eq!(err("(2,3)"), Some(CalcError::Syntax(Syntax::Unexpected, 2)));
}

#[test]
fn no_text_makes_it_panic() {
    // Every sequence of up to four of these pieces, and pseudo-random longer ones: each
    // parses or fails, and nothing in a tree reaches outside its text.
    const PIECES: [&str; 16] = ["1", "2.5", "+", "−", "×", "^", "(", ")", "sin(", "√", "!", "%", ",", "π", "mod", "²"];
    let check = |text: &str| {
        if let Ok(tokens) = tokenize(text, None)
            && let Ok(node) = parse(&tokens, text.len())
        {
            assert!(node.start <= node.end && node.end <= text.len(), "{text}");
        }
    };
    let mut text = String::new();
    for n in 0..PIECES.len().pow(4) {
        text.clear();
        let mut k = n;
        for _ in 0..4 {
            text.push_str(PIECES[k % PIECES.len()]);
            k /= PIECES.len();
        }
        check(&text);
    }
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    for _ in 0..20_000 {
        text.clear();
        for _ in 0..(seed % 24) {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            text.push_str(PIECES[(seed % PIECES.len() as u64) as usize]);
        }
        check(&text);
    }
}

#[test]
fn spans_cover_their_text() {
    let text = "12 + sin(30)";
    let node = parse(&tokenize(text, None).unwrap(), text.len()).unwrap();
    assert_eq!((node.start, node.end), (0, text.len()));
    let Expr::Bin(_, _, rhs) = node.expr else { panic!() };
    assert_eq!(&text[rhs.start..rhs.end], "sin(30)");
}
