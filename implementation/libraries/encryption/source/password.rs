// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a password can be: the same for the installer and Settings, where it
//! is chosen, and for the loader, where it has to be typed at every start, on
//! the firmware's keyboard and with nothing but that.

use alloc::string::{String, ToString};
use core::fmt;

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

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/encryption/password/tests.rs"]
mod tests;
