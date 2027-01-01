// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Numbers spelled out in digits, of any radix up to sixteen.

const LARGEST_RADIX: u32 = 16;

pub(crate) const fn digit(value: u8) -> u8 {
    let base = if value < 10 { b'0' } else { b'7' };
    base.wrapping_add(value)
}

fn digits(text: &[u8], radix: u32) -> impl Iterator<Item = u32> {
    text.iter().map_while(move |byte| {
        let digit = char::from(*byte).to_digit(LARGEST_RADIX);
        digit.filter(|digit| *digit < radix)
    })
}

fn append(number: u64, digit: u32, radix: u32) -> Option<u64> {
    number.checked_mul(radix.into())?.checked_add(digit.into())
}

pub(crate) fn leading(text: &[u8], radix: u32) -> (usize, Option<u64>) {
    let mut length = 0_usize;
    let mut number = Some(0);
    for digit in digits(text, radix) {
        length = length.saturating_add(1);
        number = number.and_then(|number| append(number, digit, radix));
    }
    (length, number)
}

pub(crate) fn fitting(text: &[u8], radix: u32, limit: u64) -> (u64, bool) {
    let mut number = 0;
    let mut length = 0_usize;
    for digit in digits(text, radix) {
        match append(number, digit, radix).filter(|number| *number <= limit) {
            Some(longer) => number = longer,
            None => return (number, false),
        }
        length = length.saturating_add(1);
    }
    (number, length != 0 && length == text.len())
}

pub(crate) fn whole(text: &[u8], radix: u32) -> Option<u64> {
    let (length, number) = leading(text, radix);
    number.filter(|_| length != 0 && length == text.len())
}

pub(crate) fn split_radix(text: &[u8]) -> (&[u8], u32) {
    text.strip_prefix(b"0x")
        .or_else(|| text.strip_prefix(b"0X"))
        .map_or((text, 10), |digits| (digits, 16))
}
