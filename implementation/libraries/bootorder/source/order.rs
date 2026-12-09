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
mod tests {
    extern crate std;

    use std::string::String;
    use std::vec::Vec;

    use super::*;

    fn order(numbers: &[u16]) -> Vec<u8> {
        numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
    }

    fn after(before: &[u16], number: u16, first: bool) -> Vec<u16> {
        let mut out = [0u8; 64];
        let written = placed(&order(before), number, first, &mut out).unwrap();
        numbers(&out[..written]).collect()
    }

    #[test]
    fn veda_goes_first_or_last_and_nothing_else_moves() {
        // Windows, then Ubuntu, then the network.
        assert_eq!(after(&[0, 3, 1], 4, true), [4, 0, 3, 1]);
        assert_eq!(after(&[0, 3, 1], 4, false), [0, 3, 1, 4]);
        // Already there: moved to the front, or left where it is.
        assert_eq!(after(&[0, 4, 1], 4, true), [4, 0, 1]);
        assert_eq!(after(&[0, 4, 1], 4, false), [0, 4, 1]);
        assert_eq!(after(&[4, 0, 1], 4, true), [4, 0, 1]);
        // An order that names it twice names it once afterwards.
        assert_eq!(after(&[4, 0, 4], 4, true), [4, 0]);
        assert_eq!(after(&[0, 4, 4], 4, false), [0, 4]);
        // A computer that starts nothing yet.
        assert_eq!(after(&[], 0, true), [0]);
        assert_eq!(after(&[], 0, false), [0]);
        // Half a number at the end is dropped.
        let mut out = [0u8; 8];
        assert_eq!(placed(&[1, 0, 9], 2, false, &mut out), Some(4));
        assert_eq!(out[..4], [1, 0, 2, 0]);
    }

    #[test]
    fn an_order_without_room_is_not_cut_short() {
        let before = order(&[0, 3, 1]);
        for room in 0..8 {
            assert_eq!(placed(&before, 4, true, &mut [0u8; 8][..room]), None, "{room}");
            assert_eq!(placed(&before, 4, false, &mut [0u8; 8][..room]), None, "{room}");
        }
        assert_eq!(placed(&before, 4, true, &mut [0u8; 8]), Some(8));
    }

    #[test]
    fn options_are_named_by_their_numbers() {
        let text = |number: u16| String::from_utf16(&name(number)[..8]).unwrap();
        assert_eq!(text(0), "Boot0000");
        assert_eq!(text(0x1F), "Boot001F");
        assert_eq!(text(0xABCD), "BootABCD");
        assert_eq!(name(7)[8], 0);

        assert_eq!(free(|_| false), Some(0));
        assert_eq!(free(|n| n < 3 || n == 4), Some(3));
        assert_eq!(free(|_| true), None);
    }
}
