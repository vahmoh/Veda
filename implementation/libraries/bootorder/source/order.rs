// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The order the firmware tries its boot options in (`BootOrder`: their
//! numbers, each a little-endian `u16`), and the options' names.

/// The numbers in `order`, first to last. Half a number at its end is
/// none.
pub fn numbers(order: &[u8]) -> impl Iterator<Item = u16> + '_ {
    order.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair))
}

/// Writes into `out` the order `order` with `number` in it: `first` of
/// all, before the others as they were; or, if not `first`, where it is,
/// and last of all if it is not in it. Returns the bytes written, `None`
/// if `out` has no room.
pub fn placed(order: &[u8], number: u16, first: bool, out: &mut [u8]) -> Option<usize> {
    let mut at = 0;
    let mut put = |number: u16, out: &mut [u8]| {
        out.get_mut(at..at + 2)?.copy_from_slice(&number.to_le_bytes());
        at += 2;
        Some(())
    };
    let within = numbers(order).any(|other| other == number);
    if first {
        put(number, out)?;
    }
    let mut seen = false;
    for other in numbers(order) {
        // Once, wherever an order names it twice.
        if other == number && (first || core::mem::replace(&mut seen, true)) {
            continue;
        }
        put(other, out)?;
    }
    if !first && !within {
        put(number, out)?;
    }
    Some(at)
}

/// The name of the variable of boot option `number` (`Boot0001`), ended
/// by a NUL.
pub fn name(number: u16) -> [u16; 9] {
    let mut name = [0u16; 9];
    for (slot, letter) in name.iter_mut().zip(b"Boot") {
        *slot = u16::from(*letter);
    }
    for (i, slot) in name[4..8].iter_mut().enumerate() {
        let digit = (number >> (12 - 4 * i)) & 0xF;
        *slot = u16::from(b"0123456789ABCDEF"[usize::from(digit)]);
    }
    name
}

/// The lowest number no option has, as `used` says; `None` if every one
/// is taken.
pub fn free(used: impl Fn(u16) -> bool) -> Option<u16> {
    (0..=u16::MAX).find(|&number| !used(number))
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/bootorder/order/tests.rs"]
mod tests;
