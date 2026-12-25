// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The encryption of a home's blocks, between it and its disk.
//!
//! Every block is encrypted but those that have to be read before there is
//! a key, or that older versions of Veda look at: the superblocks, the guard
//! and the block that stays zeros. A home itself knows nothing of it: whoever
//! writes what it gives to write encrypts it first ([`Cover::hide`]).

use alloc::vec::Vec;

use encryption::{Cipher, Key};
use proto::fs::FsError;

use super::{BLOCK, Home, Page, SECTORS};
use crate::slots::Disk;

/// What encrypts the blocks of one home.
pub struct Cover {
    cipher: Cipher,
    blocks: u64,
}

impl Cover {
    /// For the home of `blocks` blocks that has this key.
    pub fn new(key: &Key, blocks: u64) -> Cover {
        Cover { cipher: Cipher::new(key), blocks }
    }

    /// Encrypts what goes to a block, unless that is one that is not
    /// encrypted.
    pub fn hide(&self, block: u64, page: &mut Page) {
        if !Home::is_plain(block, self.blocks) {
            self.cipher.encrypt(block, page);
        }
    }

    /// Decrypts what a block holds, unless that is one that is not
    /// encrypted.
    pub fn show(&self, block: u64, page: &mut Page) {
        if !Home::is_plain(block, self.blocks) {
            self.cipher.decrypt(block, page);
        }
    }
}

/// A disk as the home on it sees it.
pub struct Covered<'a> {
    pub disk: &'a dyn Disk,
    pub cover: Option<&'a Cover>,
}

impl Covered<'_> {
    /// Does `change` to each of the blocks from sector `lba` on that are in
    /// `bytes`: only whole blocks are read and written.
    fn each(&self, lba: u64, bytes: &mut [u8], change: impl Fn(&Cover, u64, &mut Page)) {
        let Some(cover) = self.cover else { return };
        let first = lba / SECTORS as u64;
        for (block, page) in (first..).zip(bytes.as_chunks_mut::<BLOCK>().0) {
            change(cover, block, page);
        }
    }
}

impl Disk for Covered<'_> {
    fn read(&self, lba: u64, count: usize) -> Result<Vec<u8>, FsError> {
        let mut bytes = self.disk.read(lba, count)?;
        self.each(lba, &mut bytes, Cover::show);
        Ok(bytes)
    }

    fn write(&self, lba: u64, mut data: Vec<u8>) -> Result<(), FsError> {
        self.each(lba, &mut data, Cover::hide);
        self.disk.write(lba, data)
    }

    fn flush(&self) -> Result<(), FsError> {
        self.disk.flush()
    }
}
