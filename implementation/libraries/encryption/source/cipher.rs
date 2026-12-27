// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The cipher of a home's blocks: AES-256 in XTS mode (IEEE 1619-2007,
//! NIST SP 800-38E), over the `aes` crate, which uses the processor's own
//! AES instructions where there are any.
//!
//! XTS is what disks are encrypted with: a block stays as long as it is, so
//! the home keeps its form, and its number goes into it, so the same
//! contents look different in every block. It hides what a block holds. It
//! does not tell a block that somebody else changed, or put back as it was,
//! from one that the home wrote.
//!
//! The home's block is the standard's data unit, and its number the tweak.
//! The first half of the key encrypts the contents, the second the numbers.

use alloc::boxed::Box;

use aes::cipher::{Array, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit, consts::U16};
use aes::{Aes256, Aes256Enc};
use zeroize::zeroize_stack;

use crate::{BLOCK, KEY, Key, STACK};

/// What AES encrypts at a time.
type Unit = Array<u8, U16>;

/// The units handed to AES together: as many as the `aes` crate takes at
/// once on any processor.
const TOGETHER: usize = 64;

/// Encrypts and decrypts a home's blocks with its key. It wipes what it
/// keeps of the key.
pub struct Cipher(Box<Halves>);

/// What AES makes of the two halves of the key. It stays where it is: if it
/// moved, it would leave a copy behind.
struct Halves {
    contents: Aes256,
    numbers: Aes256Enc,
}

impl Cipher {
    pub fn new(key: &Key) -> Cipher {
        let cipher = Cipher::expand(key);
        zeroize_stack::<STACK>();
        cipher
    }

    /// Never a part of its caller, whose stack is not wiped.
    #[inline(never)]
    fn expand(key: &Key) -> Cipher {
        let (halves, _) = key.bytes().as_chunks::<{ KEY / 2 }>();
        let (contents, numbers) = (Aes256::new((&halves[0]).into()), Aes256Enc::new((&halves[1]).into()));
        Cipher(Box::new(Halves { contents, numbers }))
    }

    /// Encrypts what goes to block `block` of the home.
    pub fn encrypt(&self, block: u64, data: &mut [u8; BLOCK]) {
        self.change(block, data, |units| self.0.contents.encrypt_blocks(units));
    }

    /// Decrypts what block `block` of the home holds.
    pub fn decrypt(&self, block: u64, data: &mut [u8; BLOCK]) {
        self.change(block, data, |units| self.0.contents.decrypt_blocks(units));
    }

    /// Takes the data unit `number` through AES as XTS does: each of its
    /// units is masked before and after with a mask of its own.
    fn change(&self, number: u64, data: &mut [u8], aes: impl Fn(&mut [Unit])) {
        let mut first = Unit::from(u128::from(number).to_le_bytes());
        self.0.numbers.encrypt_block(&mut first);
        let mut next = u128::from_le_bytes(first.into());
        let (units, _) = Unit::slice_as_chunks_mut(data);
        for units in units.chunks_mut(TOGETHER) {
            let mut masks = [0; TOGETHER];
            for mask in &mut masks[..units.len()] {
                *mask = next;
                next = doubled(next);
            }
            apply(&masks, units);
            aes(units);
            apply(&masks, units);
        }
    }
}

/// The mask that follows `mask`: twice it, in the field of 2^128 elements
/// that the standard names.
fn doubled(mask: u128) -> u128 {
    (mask << 1) ^ ((mask >> 127) * 0x87)
}

fn apply(masks: &[u128], units: &mut [Unit]) {
    for (unit, mask) in units.iter_mut().zip(masks) {
        *unit = (u128::from_le_bytes((*unit).into()) ^ mask).to_le_bytes().into();
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/encryption/cipher/tests.rs"]
mod tests;
