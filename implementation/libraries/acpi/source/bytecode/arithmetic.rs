// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The arithmetic on plain integers that interpreter and constant evaluation share.

use crate::bytecode::operation::Operation;
use crate::foundation::decimal::{from_coded_decimal, to_coded_decimal};
use crate::foundation::error::{Error, Result};

pub(crate) fn divide(dividend: u64, divisor: u64) -> Result<u64> {
    dividend.checked_div(divisor).ok_or(Error::DivisionByZero)
}

pub(crate) fn modulo(dividend: u64, divisor: u64) -> Result<u64> {
    dividend.checked_rem(divisor).ok_or(Error::DivisionByZero)
}

pub(crate) fn shift_left(value: u64, distance: u64) -> u64 {
    let distance = u32::try_from(distance).unwrap_or(u32::MAX);
    value.checked_shl(distance).unwrap_or_default()
}

pub(crate) fn shift_right(value: u64, distance: u64) -> u64 {
    let distance = u32::try_from(distance).unwrap_or(u32::MAX);
    value.checked_shr(distance).unwrap_or_default()
}

pub(crate) fn find_set_left_bit(value: u64) -> u64 {
    u64::BITS.wrapping_sub(value.leading_zeros()).into()
}

pub(crate) fn find_set_right_bit(value: u64) -> u64 {
    let position = value.trailing_zeros().wrapping_add(1);
    if value == 0 { 0 } else { position.into() }
}

pub(crate) fn evaluate(operation: Operation, operands: [u64; 2]) -> Option<Result<u64>> {
    let [left, right] = operands;
    let decide = |is_true: bool| if is_true { u64::MAX } else { 0 };
    let value = match operation {
        Operation::Add => left.wrapping_add(right),
        Operation::Subtract => left.wrapping_sub(right),
        Operation::Multiply => left.wrapping_mul(right),
        Operation::Divide => return Some(divide(left, right)),
        Operation::Modulo => return Some(modulo(left, right)),
        Operation::And => left & right,
        Operation::NotAnd => !(left & right),
        Operation::Or => left | right,
        Operation::NotOr => !(left | right),
        Operation::ExclusiveOr => left ^ right,
        Operation::ShiftLeft => shift_left(left, right),
        Operation::ShiftRight => shift_right(left, right),
        Operation::Not => !left,
        Operation::FindSetLeftBit => find_set_left_bit(left),
        Operation::FindSetRightBit => find_set_right_bit(left),
        Operation::FromBinaryCodedDecimal => return Some(from_coded_decimal(left)),
        Operation::ToBinaryCodedDecimal => return Some(to_coded_decimal(left)),
        Operation::ToInteger => left,
        Operation::LogicalAnd => decide(left != 0 && right != 0),
        Operation::LogicalOr => decide(left != 0 || right != 0),
        Operation::LogicalNot => decide(left == 0),
        Operation::LogicalEqual => decide(left == right),
        Operation::LogicalGreater => decide(left > right),
        Operation::LogicalLess => decide(left < right),
        _ => return None,
    };
    Some(Ok(value))
}
