// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Which decoded picture to show.
//!
//! The decoder publishes pictures ahead of time into the slots of the frame
//! pool. For the frame about to be presented, the player knows the media
//! time it will be seen at; it shows the newest picture due by then (within
//! half a refresh, so a picture lands on the blank nearest its time), gives
//! back the ones it skipped over, and wakes again when the next is due.
//!
//! Every seek is a new *generation* (see `proto::media`). Pictures of
//! earlier generations are given back; those of a later one (a seek the
//! decoder carried out before the player heard of it) wait for the player
//! to catch up.

use alloc::vec::Vec;

use proto::media::SlotMeta;

use crate::playback::is_newer;

/// A published picture: its slot and what the decoder said of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture {
    pub slot: u32,
    pub meta: SlotMeta,
}

/// What to do with the pool for the next frame.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Choice {
    /// The picture to show (`None`: keep what is shown).
    pub show: Option<Picture>,
    /// Pictures to give back unseen: skipped over, or of another generation.
    pub drop: Vec<u32>,
    /// The time of the next picture after the one shown, if published.
    pub next_due_us: Option<i64>,
}

/// Chooses among the `ready` pictures (published, not taken) for a frame
/// seen at media time `target_us`, given what is `shown` now. Pictures of
/// earlier generations are dropped, those of later ones left alone. While
/// nothing of this generation is shown (after opening or seeking) its first
/// picture is shown whatever its time, so that the screen shows where
/// playback is.
pub fn choose(
    ready: &[Picture],
    shown: Option<&Picture>,
    generation: u32,
    target_us: i64,
    tolerance_us: i64,
) -> Choice {
    let mut choice = Choice::default();
    let mut current: Vec<&Picture> = Vec::new();
    for p in ready {
        if p.meta.generation == generation {
            current.push(p);
        } else if !is_newer(p.meta.generation, generation) {
            choice.drop.push(p.slot);
        }
    }
    // In the order the decoder published them (their times may repeat or,
    // in a damaged file, go back).
    current.sort_by_key(|p| p.meta.seq);
    let shown_here = shown.filter(|s| s.meta.generation == generation);
    let due = target_us.saturating_add(tolerance_us.max(0));
    let mut pick: Option<&Picture> = None;
    for p in &current {
        if p.meta.pts_us <= due
            && let Some(old) = pick.replace(p)
        {
            choice.drop.push(old.slot);
        }
    }
    if pick.is_none() && shown_here.is_none() {
        pick = current.first().copied();
    }
    if let Some(p) = pick {
        choice.show = Some(*p);
    }
    let after = choice.show.map(|p| p.meta.seq).or(shown_here.map(|s| s.meta.seq));
    choice.next_due_us =
        current.iter().filter(|p| after.is_none_or(|seq| p.meta.seq > seq)).map(|p| p.meta.pts_us).min();
    choice
}

#[cfg(test)]
#[path = "../../../../verification/unit/applications/videos/select/tests.rs"]
mod tests;
