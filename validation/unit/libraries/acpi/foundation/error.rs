// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the error type: its size, its messages, its positions and the failures it stands for.

use acpi::foundation::error::{Error, Result};

#[test]
fn errors_are_small_and_speak_plainly() {
    assert!(size_of::<Error>() <= 16);
    let located = Error::InvalidStructure { position: 42 };
    assert_eq!(
        located.to_string(),
        "the data violates the specification at byte 42"
    );
    assert_eq!(located.position(), Some(42));
    assert_eq!(Error::Deadlock.position(), None);
    assert_eq!(Error::DivisionByZero.to_string(), "the divisor is zero");
    let source: &dyn core::error::Error = &Error::Unsupported;
    assert!(source.source().is_none());
}

#[test]
fn numbers_that_do_not_fit_are_out_of_range() {
    let narrow = |value: u64| -> Result<u8> { Ok(value.try_into()?) };
    assert_eq!(narrow(0xFF), Ok(0xFF));
    assert_eq!(narrow(0x100), Err(Error::ValueOutOfRange));
}
