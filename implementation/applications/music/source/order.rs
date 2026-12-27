// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The order tracks play in: the library's, or shuffled with the track
//! playing first (so that "next" moves on from it); the tracks before and
//! after one; and what plays when a track ends, as repeat says.

use alloc::vec::Vec;

/// What repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    /// Nothing: playing stops after the last track.
    Off,
    /// The library: after the last track, the first.
    All,
    /// The track playing.
    One,
}

impl Repeat {
    /// Its name, as the log and the voice agent say it.
    pub fn name(self) -> &'static str {
        match self {
            Repeat::Off => "off",
            Repeat::All => "all",
            Repeat::One => "one",
        }
    }

    /// The next of the three (the repeat button cycles through them).
    pub fn cycled(self) -> Repeat {
        match self {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        }
    }
}

/// What to do when a track ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterEnd {
    /// Play track `i` (of the library).
    Play(usize),
    /// Stop.
    Stop,
}

/// The order `n` tracks play in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Order {
    order: Vec<usize>,
}

impl Order {
    /// The order of `n` tracks: the library's, or (`shuffle`) as
    /// `shuffled` mixes it, with track `current` moved first.
    pub fn new(n: usize, shuffle: bool, current: Option<usize>, shuffled: impl FnOnce(&mut [usize])) -> Order {
        let mut order: Vec<usize> = (0..n).collect();
        if shuffle && n > 1 {
            shuffled(&mut order);
            if let Some(c) = current
                && let Some(p) = order.iter().position(|&i| i == c)
            {
                order.swap(0, p);
            }
        }
        Order { order }
    }

    /// The tracks in the order.
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// Whether there is none.
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// The track `step` places from `current` in this order (from before
    /// the first when nothing plays), going round past either end if
    /// `wrap`.
    pub fn neighbour(&self, current: Option<usize>, step: i64, wrap: bool) -> Option<usize> {
        let n = self.order.len() as i64;
        if n == 0 {
            return None;
        }
        let at = current.and_then(|c| self.order.iter().position(|&i| i == c)).map_or(-1, |p| p as i64);
        let mut p = at.saturating_add(step);
        if !(0..n).contains(&p) {
            if !wrap {
                return None;
            }
            p = p.rem_euclid(n);
        }
        self.order.get(p as usize).copied()
    }

    /// What plays after `current` ended.
    pub fn after_end(&self, current: Option<usize>, repeat: Repeat) -> AfterEnd {
        let next = match repeat {
            Repeat::One => current,
            Repeat::All => self.neighbour(current, 1, true),
            Repeat::Off => self.neighbour(current, 1, false),
        };
        next.map_or(AfterEnd::Stop, AfterEnd::Play)
    }

    /// The tracks that play after `current` on their own, at most `count`
    /// (each once).
    pub fn up_next(&self, current: Option<usize>, repeat: Repeat, count: usize) -> Vec<usize> {
        if repeat == Repeat::One {
            return current.into_iter().collect();
        }
        let mut out = Vec::new();
        for step in 1..=count as i64 {
            match self.neighbour(current, step, repeat == Repeat::All) {
                Some(i) if Some(i) != current && !out.contains(&i) => out.push(i),
                _ => break,
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/applications/music/order/tests.rs"]
mod tests;
