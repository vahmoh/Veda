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
mod tests {
    use sha2::{Digest, Sha256};

    use super::*;

    fn hex(text: &str) -> std::vec::Vec<u8> {
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    fn cipher(key: &[u8]) -> Cipher {
        Cipher::new(&Key::new(key.try_into().unwrap()))
    }

    /// Contents without a pattern that a block of AES's sees twice.
    fn contents() -> [u8; BLOCK] {
        core::array::from_fn(|i| (i * 31 + i / 256) as u8)
    }

    /// The standard's vectors for AES-256 (IEEE 1619-2007, annex B, vectors
    /// 10 to 14), whose data units have 512 bytes: the SHA-256 of what each
    /// is encrypted to.
    #[test]
    fn it_is_the_standards_xts() {
        let key = hex("2718281828459045235360287471352662497757247093699959574966967627\
                       3141592653589793238462643383279502884197169399375105820974944592");
        let cipher = cipher(&key);
        let plain: [u8; 512] = core::array::from_fn(|i| i as u8);
        for (number, expected) in [
            (0xFF, "e97e974fa393af794f7a4684395814cf820de60a01eaec677d87b452e316b364"),
            (0xFFFF, "def4fad29e95dfe1a24b1ad4620f86d7be094cced5b19e0b121aa82d9e6baf98"),
            (0xFF_FFFF, "8bf44861a081dd660d91ce615b5cdfb4d5df9d72c3025c12e67cc0ae097fa5d5"),
            (0xFFFF_FFFF, "c706140a11affda7402234f5e6331eacbfeb687d8e80d83962691823bb3636f0"),
            (0xFF_FFFF_FFFF, "afba71abc4e95b186d89a63a5437c1bafcfd1a18ca273970c534aba4f8d05282"),
        ] {
            let mut data = plain;
            cipher.change(number, &mut data, |units| cipher.0.contents.encrypt_blocks(units));
            assert_eq!(Sha256::digest(data)[..], hex(expected), "{number:#x}");
            cipher.change(number, &mut data, |units| cipher.0.contents.decrypt_blocks(units));
            assert_eq!(data, plain);
        }
    }

    /// Whole blocks, as OpenSSL 3.5 encrypts them.
    #[test]
    fn blocks_are_what_another_implementation_makes_of_them() {
        let key: [u8; KEY] = core::array::from_fn(|i| i as u8);
        let cipher = cipher(&key);
        for (block, expected) in [
            (2, "10bf82f0b8c97e50e1a8d9b64d7a8dbfb5def7664ca9e78253157dbd77f13091"),
            (3, "425d6b16731dc79cb4ed8bc089d6d8a8d9af71b998be9b88ae974008f7a3c4b6"),
            (0x1_0000_0005, "ab2ee37cf5f7c64fac394f19a209742f498e34093d9f93b7ded3b13e83bfeeea"),
            (u64::MAX, "3feeb692bb3dbaec0b6ebb9120af9b3fac9b506e8f1b03e39c297ae10950462a"),
        ] {
            let mut data = contents();
            cipher.encrypt(block, &mut data);
            assert_eq!(Sha256::digest(data)[..], hex(expected), "{block:#x}");
            cipher.decrypt(block, &mut data);
            assert_eq!(data, contents());
        }
    }

    #[test]
    fn another_block_or_key_reads_as_nonsense() {
        let key: [u8; KEY] = core::array::from_fn(|i| i as u8);
        let mut hidden = contents();
        cipher(&key).encrypt(7, &mut hidden);
        let mut elsewhere = hidden;
        cipher(&key).decrypt(8, &mut elsewhere);
        assert_ne!(elsewhere, contents());
        // Either half of the key alone is not enough.
        for changed in [0, KEY - 1] {
            let mut other = key;
            other[changed] ^= 1;
            let mut data = hidden;
            cipher(&other).decrypt(7, &mut data);
            assert!(data.as_chunks::<16>().0.iter().zip(contents().as_chunks::<16>().0).all(|(a, b)| a != b));
        }
    }
}
