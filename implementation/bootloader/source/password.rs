// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The password of a person's encrypted files as it is typed to the loader,
//! on the firmware's keyboard ([`Typed`]). What a password can be is
//! `encryption::password`'s to say: the installer and Settings, where it is
//! chosen, go by the same.

use encryption::password::{MOST, is_typable};
use zeroize::Zeroize;

/// The keys that the loader goes by: UEFI gives a key a scan code or a
/// character (UEFI 2.10, section 12.1.2). Backspace is a character from a
/// keyboard, and from a serial console what that sends for it.
const SCAN_DELETE: u16 = 0x08;
const SCAN_ESCAPE: u16 = 0x17;
const BACKSPACE: u16 = 0x08;
const LINE_FEED: u16 = 0x0A;
const ENTER: u16 = 0x0D;
const DELETE: u16 = 0x7F;

/// What a key did to the password that is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pressed {
    Nothing,
    /// It has a character more, or one fewer.
    Changed,
    /// It is all there: at least a character.
    Entered,
    Escape,
}

/// A password as it is typed to the loader. It is wiped from memory once it
/// is not needed any more.
pub struct Typed {
    bytes: [u8; MOST],
    length: usize,
}

impl Typed {
    /// Nothing yet.
    pub fn new() -> Typed {
        Typed { bytes: [0; MOST], length: 0 }
    }

    /// Takes the next key, as UEFI gives it.
    pub fn press(&mut self, scan_code: u16, character: u16) -> Pressed {
        match (scan_code, character) {
            (SCAN_ESCAPE, _) => Pressed::Escape,
            (SCAN_DELETE, _) | (_, BACKSPACE | DELETE) => self.take_back(),
            (_, ENTER | LINE_FEED) if self.length > 0 => Pressed::Entered,
            _ => self.add(character),
        }
    }

    fn add(&mut self, character: u16) -> Pressed {
        let is_typable = char::from_u32(character.into()).is_some_and(is_typable);
        let Some(free) = self.bytes.get_mut(self.length).filter(|_| is_typable) else { return Pressed::Nothing };
        *free = character as u8;
        self.length += 1;
        Pressed::Changed
    }

    fn take_back(&mut self) -> Pressed {
        let Some(last) = self.length.checked_sub(1) else { return Pressed::Nothing };
        self.bytes[last] = 0;
        self.length = last;
        Pressed::Changed
    }

    /// Back to nothing.
    pub fn clear(&mut self) {
        self.bytes.zeroize();
        self.length = 0;
    }

    /// How many characters there are.
    pub fn length(&self) -> usize {
        self.length
    }

    pub fn text(&self) -> &str {
        str::from_utf8(&self.bytes[..self.length]).unwrap_or("")
    }
}

impl Default for Typed {
    fn default() -> Self {
        Typed::new()
    }
}

impl Drop for Typed {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
#[path = "../../../verification/unit/bootloader/password/tests.rs"]
mod tests;
