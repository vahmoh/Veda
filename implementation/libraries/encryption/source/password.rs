// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a password can be: the same for the installer and Settings, where it
//! is chosen, and for the loader, where it has to be typed at every start, on
//! the firmware's keyboard and with nothing but that. And the password as it
//! is typed there ([`Typed`]).

use alloc::string::{String, ToString};
use core::fmt;

use zeroize::Zeroize;

/// The fewest characters of a password.
pub const LEAST: usize = 8;
/// The most, each a byte: what the loader keeps room for.
pub const MOST: usize = 128;

/// Why a password cannot be taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unfit {
    TooShort,
    TooLong,
    /// It has a character that cannot be typed as the computer starts.
    NotTypable,
}

/// What to do about it, for whoever types the password.
impl fmt::Display for Unfit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unfit::TooShort => write!(f, "Type at least {LEAST} characters."),
            Unfit::TooLong => write!(f, "Type at most {MOST} characters."),
            Unfit::NotTypable => f.write_str("Use only the letters, digits and signs of a US keyboard."),
        }
    }
}

/// Whether `password` can be one.
pub fn check(password: &str) -> Result<(), Unfit> {
    if !password.chars().all(is_typable) {
        Err(Unfit::NotTypable)
    } else if password.len() < LEAST {
        Err(Unfit::TooShort)
    } else if password.len() > MOST {
        Err(Unfit::TooLong)
    } else {
        Ok(())
    }
}

/// Whether the loader can be given this character: whether it is on a US
/// keyboard, which firmware takes every keyboard for, as Veda does.
pub fn is_typable(character: char) -> bool {
    matches!(character, ' '..='~')
}

/// What a password that is being chosen still lacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    pub text: String,
    /// Whether it is a mistake, and not only unfinished.
    pub is_mistake: bool,
}

/// What `password`, typed a second time as `again`, still lacks to be taken.
pub fn hint(password: &str, again: &str) -> Option<Hint> {
    let hint = |text: &str, is_mistake| Some(Hint { text: text.into(), is_mistake });
    if password.is_empty() {
        return hint("Type a password.", false);
    }
    if let Err(unfit) = check(password) {
        return hint(&unfit.to_string(), unfit != Unfit::TooShort);
    }
    match password.strip_prefix(again) {
        Some("") => None,
        Some(_) => hint("Type the same password again.", false),
        None => hint("The two passwords are not the same.", true),
    }
}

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
#[path = "../../../../verification/unit/libraries/encryption/password/tests.rs"]
mod tests;
