// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of single tokens: canonical constants, names, variables and bytes that mean nothing.

use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;
use acpi::foundation::error::Error;
use acpi::foundation::reader::Reader;
use acpi::foundation::text::Text;
use acpi::foundation::writer::Writer;

use crate::{Randomness, assert_round_trip, encode, path};

#[test]
fn every_token_has_one_canonical_form() {
    let cases: [(&[u8], Token<'_>); 19] = [
        (&[0x00], Token::Integer(0)),
        (&[0x01], Token::Integer(1)),
        (&[0xFF], Token::Integer(u64::MAX)),
        (&[0x0A, 0x02], Token::Integer(2)),
        (&[0x0A, 0xFF], Token::Integer(0xFF)),
        (&[0x0B, 0x00, 0x01], Token::Integer(0x100)),
        (&[0x0B, 0xFF, 0xFF], Token::Integer(0xFFFF)),
        (&[0x0C, 0x00, 0x00, 0x01, 0x00], Token::Integer(0x1_0000)),
        (&[0x0C, 0xFF, 0xFF, 0xFF, 0xFF], Token::Integer(0xFFFF_FFFF)),
        (&[0x0E, 0, 0, 0, 0, 1, 0, 0, 0], Token::Integer(1 << 32)),
        (b"\x0DHello\0", Token::String("Hello".into())),
        (b"\x0D\0", Token::String("".into())),
        (&[0x60], Token::Local(0)),
        (&[0x67], Token::Local(7)),
        (&[0x68], Token::Argument(0)),
        (&[0x6E], Token::Argument(6)),
        (&[0x5B, 0x30], Token::Revision),
        (&[0x5B, 0x31], Token::Debug),
        (b"\\._SB_PCI0", Token::Name(path("\\_SB.PCI0"))),
    ];
    for (bytes, token) in cases {
        assert_eq!(assert_round_trip::<Token<'_>>(bytes), token);
    }
    for operation in Operation::ALL {
        let bytes = encode(&Token::Operation(*operation));
        assert_eq!(
            assert_round_trip::<Token<'_>>(&bytes),
            Token::Operation(*operation)
        );
    }
}

#[test]
fn integers_survive_the_round_trip() {
    let mut randomness = Randomness::new(3);
    for _ in 0..2000 {
        let shift = u32::try_from(randomness.below(64)).unwrap();
        let value = randomness.next() >> shift;
        let bytes = encode(&Token::Integer(value));
        assert_eq!(
            assert_round_trip::<Token<'_>>(&bytes),
            Token::Integer(value)
        );
    }
}

#[test]
fn impossible_tokens_are_refused() {
    let write = |token: Token<'_>| Writer::measuring().write(&token);
    assert_eq!(write(Token::Local(8)), Err(Error::ValueOutOfRange));
    assert_eq!(write(Token::Argument(7)), Err(Error::ValueOutOfRange));
    assert_eq!(
        write(Token::String(Text::new(b"a\0b"))),
        Err(Error::ValueOutOfRange)
    );
}

#[test]
fn every_first_byte_is_classified() {
    let mut refused = Vec::new();
    for lead in 0..=u8::MAX {
        let bytes = [lead, 1, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut reader = Reader::new(&bytes);
        match reader.read::<Token<'_>>() {
            Ok(_) => assert!(reader.position() > 0),
            Err(error) => {
                assert_eq!(reader.position(), 0);
                assert!(matches!(error, Error::InvalidStructure { .. }), "{lead:#X}");
                refused.push(lead);
            }
        }
    }
    let is_defined = |byte: u8| match byte {
        0..=1 | 0x0A..=0x0E | b'A'..=b'[' | 0x5F..=0x6E | 0xFF => true,
        _ => Operation::from_encoding(byte.into()).is_some(),
    };
    let expected: Vec<_> = (0..=u8::MAX).filter(|byte| !is_defined(*byte)).collect();
    assert_eq!(refused, expected);
}

#[test]
fn unterminated_strings_end_with_the_data() {
    let outcome = Reader::new(b"\x0Dabc").read::<Token<'_>>();
    assert_eq!(outcome, Err(Error::UnexpectedEnd { position: 1 }));
}
