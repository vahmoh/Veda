// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Questions that nobody else may have the user answer.
//!
//! Where a window asks the user to allow something, a click counts only if
//! it can have been meant for the question. It cannot if the question has
//! just appeared under the pointer, or moved there: the second click of a
//! double click lands on it then. Nor if another program's window lay over
//! it: one that goes away between two clicks leaves the second to the
//! question, and one that hides what is asked, but for the button, has the
//! user answer another question than they read.
//!
//! So the frame that asks guards where it does ([`Ui::guard`]): clicks
//! there are taken once the question has been in its place, the same one,
//! with nothing of another program's over it, for [`SETTLE_NS`]. The window
//! system says what lies over it (`display::guard`), which it tells the
//! shell's windows alone.

use gfx::Rect;

use crate::{Id, Ui};

/// How long what is asked is in its place, to be seen, before a click can be
/// taken for an answer to it.
pub const SETTLE_NS: u64 = 1_000_000_000;

/// What a window guards.
#[derive(Debug, Default)]
pub(crate) struct Guard {
    /// What the frame before asked and where, and what this one does.
    before: Option<(Id, Rect)>,
    now: Option<(Id, Rect)>,
    /// Where the window system was last told that the window asks (empty:
    /// nowhere).
    told: Rect,
    /// Another program's window lies over some of it.
    covered: bool,
    /// Since when it is in its place, to be seen.
    since: u64,
}

impl Guard {
    /// A frame begins, which asks nothing yet.
    pub(crate) fn begin(&mut self) {
        self.before = self.now.take();
    }

    /// The frame, drawn at `now`, asks `what` in `area`: when a click there
    /// can be taken for an answer (`None`: not while it is covered).
    fn ask(&mut self, what: Id, area: Rect, now: u64) -> Option<u64> {
        if self.before != Some((what, area)) {
            self.since = now;
        }
        self.now = Some((what, area));
        (!self.covered).then_some(self.since.saturating_add(SETTLE_NS))
    }

    /// The frame is drawn: where the window asks now, if the window system
    /// is to be told.
    pub(crate) fn end(&mut self) -> Option<Rect> {
        let area = self.now.map_or(Rect::default(), |(_, area)| area);
        (core::mem::replace(&mut self.told, area) != area).then_some(area)
    }

    /// The window system says whether another program's window lies over
    /// what is guarded.
    pub(crate) fn covered(&mut self, covered: bool, now: u64) {
        self.covered = covered;
        self.since = now;
    }

    /// The window moved, and what it asks with it.
    pub(crate) fn moved(&mut self, now: u64) {
        self.since = now;
    }
}

impl Ui<'_> {
    /// The frame asks the user in `area` whether they allow `what` (one
    /// thing a frame): whether a click there can be taken for their answer.
    /// It cannot for a moment after the question appeared or moved, nor
    /// while another program's window lies over it, nor for a moment after
    /// (see [`crate::guard`]).
    pub fn guard(&mut self, what: Id, area: Rect) -> bool {
        match self.state.guard.ask(what, area, self.input.now) {
            Some(from) if from > self.input.now => {
                self.repaint_at(from);
                false
            }
            settled => settled.is_some(),
        }
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/ui/guard/tests.rs"]
mod tests;
