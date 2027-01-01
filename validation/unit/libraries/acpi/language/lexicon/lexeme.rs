// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the smallest pieces of source text: comments, numbers, words and operators.

use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;

use crate::{path, problems, store, translations};

#[test]
fn blanks_and_comments_separate_words() {
    translations! {
        "Local0=1" => store(1_u8, Token::Local(0)),
        "\t\r\n Local0 /* a /* b */ = // c = 2\n 1 // end" => store(1_u8, Token::Local(0)),
        "/**/ /***/ Local0 = 1 /*/ Local1 */" => store(1_u8, Token::Local(0)),
    }
    problems! {
        "Local0 = 1 /*/" => UnterminatedComment,
        "Local0 = 1 /* * /" => UnterminatedComment,
        "Local0 § 1" => UnexpectedCharacter,
    }
}

#[test]
fn numbers_have_three_bases() {
    translations! {
        "Local0 = 0" => store(0_u8, Token::Local(0)),
        "Local0 = 10" => store(10_u8, Token::Local(0)),
        "Local0 = 010" => store(8_u8, Token::Local(0)),
        "Local0 = 0x10" => store(16_u8, Token::Local(0)),
        "Local0 = 0XfF" => store(255_u8, Token::Local(0)),
        "Local0 = 18446744073709551615" => store(u64::MAX, Token::Local(0)),
        "Local0 = 0xFFFFFFFFFFFFFFFF" => store(u64::MAX, Token::Local(0)),
        "Local0 = Ones" => store(u64::MAX, Token::Local(0)),
        "Local0 = 0x12345678" => store(0x1234_5678_u32, Token::Local(0)),
    }
    problems! {
        "Local0 = 0x" => InvalidNumber,
        "Local0 = 09" => InvalidNumber,
        "Local0 = 12AB" => InvalidNumber,
        "Local0 = 18446744073709551616" => InvalidNumber,
        "Local0 = 0x10000000000000000" => InvalidNumber,
    }
}

#[test]
fn words_ignore_their_case() {
    translations! {
        "LOCAL0 = oNE" => store(1_u8, Token::Local(0)),
        "sToRe (arg6, dEBUG)" => store(Token::Argument(6), Token::Debug),
        "name (abcd, 1)" => Operation::Name.of((path("ABCD"), 1_u8)),
        "Local0 = Revision" => store(Token::Revision, Token::Local(0)),
        "Local0 = Arg7" => store(path("ARG7"), Token::Local(0)),
    }
    problems! {
        "Local0 = Local8" => InvalidName,
    }
}

#[test]
fn operators_are_read_greedily() {
    let [a, b] = [Token::Local(0), Token::Local(1)];
    let name = path("ABCD");
    translations! {
        "Local0<<=Local1" => Operation::ShiftLeft.of((a, b, a)),
        "Local0>>=Local1" => Operation::ShiftRight.of((a, b, a)),
        "Return (Local0<<Local1)" => {
            Operation::Return.of((Operation::ShiftLeft.of((a, b, ())),))
        },
        "Return (Local0<Local1)" => Operation::Return.of((Operation::LogicalLess.of((a, b)),)),
        "Return (Local0&&Local1)" => Operation::Return.of((Operation::LogicalAnd.of((a, b)),)),
        "Return (Local0&Local1)" => Operation::Return.of((Operation::And.of((a, b, ())),)),
        "Return (Local0 ^ ^ABCD)" => {
            Operation::Return.of((Operation::ExclusiveOr.of((a, path("^ABCD"), ())),))
        },
        "Local1 = (Local0)^ABCD" => Operation::ExclusiveOr.of((a, name, b)),
        "Local1 = Local0[1]^ABCD" => {
            Operation::ExclusiveOr.of((Operation::Index.of((a, 1_u8, ())), name, b))
        },
        "Local1 = \"1\"^ABCD" => Operation::ExclusiveOr.of(("1", name, b)),
    }
    problems! {
        "Return (Local0 ^ABCD)" => Expected(")"),
    }
}
