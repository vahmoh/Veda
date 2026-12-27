// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Frames that lack something. Where the GPU has no memory for a window's
//! picture, the frame shows the window without it, and is not wrong for
//! long: what lacked something is drawn again after a while
//! ([`RETRY_NS`]), though nothing in it changes, until it comes out whole.

use gfx::Rect;

/// How long after a frame that lacked something it is drawn again. Not
/// sooner: without memory each try fails, and waits for the GPU first.
pub const RETRY_NS: u64 = 250_000_000;

/// What the last frames lacked something in.
#[derive(Default, Debug)]
pub struct Redraw {
    /// The part of the screen, and when it is drawn again.
    due: Option<(Rect, u64)>,
}

impl Redraw {
    /// The frame composed at `now` lacked something within `area`.
    pub fn lacked(&mut self, area: Rect, now: u64) {
        self.due = Some(match self.due {
            Some((waiting, at)) => (waiting.union(&area), at),
            None => (area, now.saturating_add(RETRY_NS)),
        });
    }

    /// When there is something to draw again.
    pub fn deadline(&self) -> Option<u64> {
        self.due.map(|(_, at)| at)
    }

    /// What to draw again at `now`, once: a frame that lacks it still says
    /// so again.
    pub fn take(&mut self, now: u64) -> Option<Rect> {
        self.due.take_if(|&mut (_, at)| now >= at).map(|(area, _)| area)
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/compositor/redraw/tests.rs"]
mod tests;
