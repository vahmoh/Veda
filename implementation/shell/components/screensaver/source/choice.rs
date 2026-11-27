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
mod tests {
    use super::*;

    #[test]
    fn a_choice_outlives_a_restart() {
        for k in KINDS.iter().map(|k| k.id).chain([SHUFFLE]) {
            for after_s in AFTER_CHOICES_S {
                for clock in [false, true] {
                    let c = SaverChoice { saver: k.into(), after_s, clock };
                    assert_eq!(acceptable(&c), Ok(()));
                    assert_eq!(parse(&record(&c)), c);
                }
            }
        }
        assert_eq!(record(&default()), "saver=ribbons\nafter=600\nclock=0\n");
    }

    #[test]
    fn only_what_is_offered_is_taken() {
        let c = |saver: &str, after_s| SaverChoice { saver: saver.into(), after_s, clock: false };
        assert_eq!(acceptable(&c("nonesuch", 600)), Err(SaverError::Invalid));
        assert_eq!(acceptable(&c("", 600)), Err(SaverError::Invalid));
        assert_eq!(acceptable(&c("ribbons", 601)), Err(SaverError::Invalid));
        assert_eq!(acceptable(&c("ribbons", u32::MAX)), Err(SaverError::Invalid));
        assert!(acceptable(&c(DEFAULT_SAVER, DEFAULT_AFTER_S)).is_ok());
    }

    #[test]
    fn records_read_back_are_checked_part_by_part() {
        // Damaged: as by default.
        for damaged in ["", "\n", "garbage", "saver", "=", "saver=\nafter=\nclock=", "after=-1", "clock=yes"] {
            assert_eq!(parse(damaged), default(), "{damaged:?}");
        }
        // What can be read is kept, the rest is as by default.
        let c = parse("saver=nonesuch\nafter=60\nclock=1\n");
        assert_eq!((c.saver.as_str(), c.after_s, c.clock), (DEFAULT_SAVER, 60, true));
        let c = parse(" saver = halo \nafter=61\n");
        assert_eq!((c.saver.as_str(), c.after_s), ("halo", DEFAULT_AFTER_S));
    }

    #[test]
    fn shuffle_never_shows_the_same_one_twice_running() {
        let mut rng = Rng::new(3);
        let mut last: Option<&str> = None;
        let mut seen = alloc::vec::Vec::new();
        for _ in 0..200 {
            let k = pick(SHUFFLE, last, &mut rng);
            assert_ne!(Some(k.id), last);
            last = Some(k.id);
            if !seen.contains(&k.id) {
                seen.push(k.id);
            }
        }
        // Each comes round.
        assert_eq!(seen.len(), KINDS.len());
        // A name shows itself; an unknown one the default.
        assert_eq!(pick("halo", Some("halo"), &mut rng).id, "halo");
        assert_eq!(pick("nonesuch", None, &mut rng).id, DEFAULT_SAVER);
    }
}
