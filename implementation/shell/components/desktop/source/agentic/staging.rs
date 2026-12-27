// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What becomes of the user's windows as Agentic Mode comes and goes.
//!
//! A mode is a view: the same applications run in both, and a switch loses
//! nothing. The workspace is not a desktop, though, and windows do not lie
//! about on it:
//!
//! * **As the mode comes**, the windows on the screen are set aside
//!   ([`Staging::enter`]): minimised, they wait on the stage's shelf, and
//!   the workspace starts calm.
//! * **On the stage**, one application is in front at a time. A window
//!   that comes on the screen (the user took it from the shelf, the agent
//!   showed it, an application opened) fills the stage ([`Staging::arrived`]),
//!   once: what the user makes of it afterwards is theirs to decide.
//! * **As the mode goes**, everything returns to the desktop as it was
//!   ([`Staging::leave`]): the windows that filled the stage take their own
//!   sizes again, and those set aside come back in the order they were
//!   in, the one that was in front in front.
//!
//! Only what the shell does to windows is decided here; the window system
//! does it. A shell started again in Agentic Mode knows nothing of what
//! was set aside before: those windows stay on the shelf, and on the
//! taskbar once the desktop returns.

use alloc::vec::Vec;

use proto::display::{WindowInfo, WindowState};

/// What to do with the windows as the desktop returns, in this order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Leave {
    /// Windows that filled the stage, to give their own sizes back.
    pub restore: Vec<u32>,
    /// Windows to bring back on the screen, bottom to top: the last has
    /// the focus.
    pub activate: Vec<u32>,
}

/// The shell's memory of the windows while Agentic Mode shows (see the
/// module's documentation).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Staging {
    /// The windows that were on the screen as the mode came, bottom to
    /// top.
    set_aside: Vec<u32>,
    /// The windows that came on the stage since (they filled it once).
    staged: Vec<u32>,
    /// Of those, the ones the shell maximised: they were not before.
    filled: Vec<u32>,
}

/// Whether `w` is on the screen: neither minimised nor in the background.
fn on_screen(w: &WindowInfo) -> bool {
    !w.headless && w.state != WindowState::Minimized
}

impl Staging {
    /// Agentic Mode comes, with `windows` open (bottom to top): the
    /// windows to set aside (minimise).
    pub fn enter(&mut self, windows: &[WindowInfo]) -> Vec<u32> {
        *self = Staging::default();
        self.set_aside = windows.iter().filter(|w| on_screen(w)).map(|w| w.id).collect();
        self.set_aside.clone()
    }

    /// The windows are now `windows`: those that came on the stage and are
    /// to fill it (maximise). Each is named once, and not one that fills
    /// the screen already or fills the stage its own way.
    pub fn arrived(&mut self, windows: &[WindowInfo]) -> Vec<u32> {
        // What is gone is forgotten, so that its number given again is a
        // window like any other.
        let open = |id: &u32| windows.iter().any(|w| w.id == *id);
        self.staged.retain(open);
        self.filled.retain(open);
        let mut fill = Vec::new();
        for w in windows.iter().filter(|w| on_screen(w)) {
            if self.staged.contains(&w.id) {
                continue;
            }
            self.staged.push(w.id);
            if w.state == WindowState::Normal {
                self.filled.push(w.id);
                fill.push(w.id);
            }
        }
        fill
    }

    /// The desktop returns, with `windows` open (bottom to top): what to
    /// do with them.
    pub fn leave(&mut self, windows: &[WindowInfo]) -> Leave {
        let state = |id: u32| windows.iter().find(|w| w.id == id).map(|w| w.state);
        // Only those still as the shell made them: one the user has since
        // restored, snapped or made full screen is as they want it.
        let restore: Vec<u32> =
            self.filled.iter().copied().filter(|&id| state(id) == Some(WindowState::Maximized)).collect();
        // Those set aside, as they were stacked; then what came on the
        // screen since and is on it, as it is stacked.
        let mut activate: Vec<u32> = self.set_aside.iter().copied().filter(|&id| state(id).is_some()).collect();
        for w in windows.iter().filter(|w| on_screen(w)) {
            if !activate.contains(&w.id) {
                activate.push(w.id);
            }
        }
        *self = Staging::default();
        Leave { restore, activate }
    }
}

#[cfg(test)]
#[path = "../../../../../../verification/unit/shell/components/desktop/agentic/staging/tests.rs"]
mod tests;
