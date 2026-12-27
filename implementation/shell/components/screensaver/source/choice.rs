// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the user chose: which screensaver shows (or a different one each
//! time), how long the screen waits without input before it starts, and
//! whether the time shows over it; which choices are taken, and the record
//! of the choice that outlives a restart.
//!
//! * **The times** are `proto::screensaver`'s `AFTER_CHOICES_S`: never, or
//!   1, 2, 5, 10, 15 or 30 minutes. Until the user chooses, it starts after
//!   `DEFAULT_AFTER_S` (ten minutes).
//! * **The record** is a line for each, `name=value`. One that cannot be
//!   read (damaged, a screensaver no longer shipped, a time not offered)
//!   counts as not chosen: that part is as it is by default, the rest as
//!   chosen.
//! * **Shuffle** shows a different screensaver each time it starts, never
//!   the one shown last.

use alloc::format;
use alloc::string::String;

use proto::screensaver::{AFTER_CHOICES_S, DEFAULT_AFTER_S, MAX_NAME, SHUFFLE, SaverChoice, SaverError};

use crate::noise::Rng;
use crate::{KINDS, Kind, kind};

/// The screensaver shown until the user chooses: the light ribbons of the
/// desktop's own wallpaper.
pub const DEFAULT_SAVER: &str = "ribbons";

/// The longest record read (bytes).
pub const MAX_RECORD: usize = 256;

/// What is shown until the user chooses.
pub fn default() -> SaverChoice {
    SaverChoice { saver: DEFAULT_SAVER.into(), after_s: DEFAULT_AFTER_S, clock: false }
}

/// Whether `name` is a screensaver, or [`SHUFFLE`].
pub fn known(name: &str) -> bool {
    name == SHUFFLE || (name.len() <= MAX_NAME && kind(name).is_some())
}

/// Whether `choice` may be taken: a screensaver there is, and a time
/// offered.
pub fn acceptable(choice: &SaverChoice) -> Result<(), SaverError> {
    if known(&choice.saver) && AFTER_CHOICES_S.contains(&choice.after_s) { Ok(()) } else { Err(SaverError::Invalid) }
}

/// The record of `choice`.
pub fn record(choice: &SaverChoice) -> String {
    format!("saver={}\nafter={}\nclock={}\n", choice.saver, choice.after_s, u8::from(choice.clock))
}

/// The choice a record read back says was made: each part that cannot be
/// read is as it is by default.
pub fn parse(text: &str) -> SaverChoice {
    let mut choice = default();
    for line in text.lines().take(16) {
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match key.trim() {
            "saver" if known(value) => choice.saver = value.into(),
            "after" => {
                if let Some(s) = value.parse::<u32>().ok().filter(|s| AFTER_CHOICES_S.contains(s)) {
                    choice.after_s = s;
                }
            }
            "clock" => match value {
                "1" => choice.clock = true,
                "0" => choice.clock = false,
                _ => {}
            },
            _ => {}
        }
    }
    choice
}

/// The screensaver to show for `chosen` (a name, or [`SHUFFLE`]), the one
/// shown before being `last`: the one chosen, or for shuffle any other,
/// drawn by `rng`. An unknown name shows the default.
pub fn pick(chosen: &str, last: Option<&str>, rng: &mut Rng) -> &'static Kind {
    if chosen != SHUFFLE {
        return kind(chosen).or_else(|| kind(DEFAULT_SAVER)).unwrap_or(&KINDS[0]);
    }
    let others = KINDS.iter().filter(|k| Some(k.id) != last).count() as u32;
    let n = rng.below(others) as usize;
    KINDS.iter().filter(|k| Some(k.id) != last).nth(n).unwrap_or(&KINDS[0])
}

#[cfg(test)]
#[path = "../../../../../verification/unit/shell/components/screensaver/choice/tests.rs"]
mod tests;
