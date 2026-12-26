// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Where the shell asks the user for consent (to what the agent wants to
//! do, to a program that takes connections), another program must not have
//! them answer. It could: with a window over the question that leaves only
//! its button to be seen, or one over all of it that goes away between two
//! clicks, the second of which is then the question's.
//!
//! The shell's window says where it asks ([`Wm::guard`]), and hears whether
//! a window of another program's lies over any of that
//! ([`WindowEvent::Covered`]): as the frame that shows the change is
//! composed, and before what is pressed in it since ([`Wm::refresh_guards`]).
//! What it then makes of a press is its own affair (`ui::guard`).

use alloc::vec::Vec;

use gfx::Rect;
use proto::display::{self as dp, DisplayError, WindowEvent};

use crate::clients::Role;
use crate::limits;
use crate::wm::Wm;

impl<M> Wm<M> {
    /// `client`, the shell, asks for consent in `area` of its window `id`
    /// (see `display::guard`).
    pub fn guard(&mut self, client: u64, id: u32, area: dp::Rect) -> Result<(), DisplayError> {
        if self.role(client) != Role::Shell {
            return Err(DisplayError::Denied);
        }
        self.own(client, id)?;
        let area = limits::rect(area)?;
        if let Some(w) = self.windows.get_mut(&id) {
            w.guarded = area;
        }
        self.refresh_guards();
        Ok(())
    }

    /// Tells the windows that ask for consent whether another program's
    /// window lies over where they do, each as that changed.
    pub fn refresh_guards(&mut self) {
        let changed: Vec<(u32, bool)> = self
            .windows
            .values()
            .filter(|w| w.covered || !w.guarded.is_empty())
            .map(|w| (w.id, self.covered(w.id, w.guarded)))
            .filter(|(id, covered)| self.windows.get(id).is_some_and(|w| w.covered != *covered))
            .collect();
        for (id, covered) in changed {
            if let Some(w) = self.windows.get_mut(&id) {
                w.covered = covered;
            }
            self.send(id, WindowEvent::Covered { covered });
        }
    }

    /// Whether a window that is not the shell's lies over any of `area` of
    /// the client area of its window `id`, as the screen shows them.
    fn covered(&self, id: u32, area: Rect) -> bool {
        let Some(w) = self.windows.get(&id) else { return false };
        let area = area.translate(w.client_rect.x, w.client_rect.y);
        let above = self.order.iter().rev().take_while(|&&over| over != id).filter_map(|over| self.windows.get(over));
        above
            .filter(|over| self.role(over.client) != Role::Shell && self.shown(over))
            .any(|over| over.frame().intersects(&area))
    }
}
