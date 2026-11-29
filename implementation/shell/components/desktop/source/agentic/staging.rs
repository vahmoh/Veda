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
mod tests {
    use super::*;
    use alloc::string::String;
    use proto::display::WindowKind;

    fn window(id: u32, state: WindowState, headless: bool) -> WindowInfo {
        WindowInfo {
            id,
            title: String::new(),
            app_id: String::new(),
            state,
            focused: false,
            kind: WindowKind::Normal,
            headless,
            process: id as u64,
            width: 800,
            height: 600,
        }
    }

    use WindowState::{Fullscreen, Maximized, Minimized, Normal};

    #[test]
    fn windows_are_set_aside_and_return_as_they_were() {
        let mut s = Staging::default();
        // Three on the screen, one on the taskbar, one of the agent's.
        let desktop = [
            window(1, Normal, false),
            window(2, Minimized, false),
            window(3, Maximized, false),
            window(4, Normal, true),
            window(5, Normal, false),
        ];
        assert_eq!(s.enter(&desktop), [1, 3, 5]);
        // All wait, and nothing fills the stage.
        let waiting = [
            window(1, Minimized, false),
            window(2, Minimized, false),
            window(3, Minimized, false),
            window(4, Normal, true),
            window(5, Minimized, false),
        ];
        assert!(s.arrived(&waiting).is_empty());
        // Untouched, they come back in their order: 5 in front; the one
        // on the taskbar stays there.
        assert_eq!(s.leave(&waiting), Leave { restore: alloc::vec![], activate: alloc::vec![1, 3, 5] });
    }

    #[test]
    fn a_window_on_the_stage_fills_it_once() {
        let mut s = Staging::default();
        s.enter(&[window(1, Normal, false)]);
        // Taken from the shelf, and another opened: both fill the stage.
        let staged = [window(1, Normal, false), window(7, Normal, false)];
        assert_eq!(s.arrived(&staged), [1, 7]);
        // Told again, nothing more: the user may have made them smaller.
        assert!(s.arrived(&staged).is_empty());
        assert!(s.arrived(&[window(1, Normal, false), window(7, Maximized, false)]).is_empty());
        // One that fills the screen its own way is left to it.
        assert!(s.arrived(&[window(8, Fullscreen, false), window(9, Maximized, false)]).is_empty());
        // The agent's, once it comes out of the background, fills it too.
        assert!(s.arrived(&[window(10, Normal, true)]).is_empty());
        assert_eq!(s.arrived(&[window(10, Normal, false)]), [10]);
    }

    #[test]
    fn the_desktop_gets_windows_back_at_their_own_sizes() {
        let mut s = Staging::default();
        s.enter(&[window(1, Normal, false), window(2, Maximized, false)]);
        // 1 from the shelf, 3 opened; 2 from the shelf, as it was
        // (maximised by the user before).
        assert_eq!(s.arrived(&[window(1, Normal, false), window(2, Minimized, false)]), [1]);
        assert_eq!(
            s.arrived(&[window(1, Maximized, false), window(2, Maximized, false), window(3, Normal, false)]),
            [3]
        );
        // 3 the user then restored by hand; 4 came full screen.
        let now = [
            window(2, Maximized, false),
            window(1, Maximized, false),
            window(3, Normal, false),
            window(4, Fullscreen, false),
        ];
        s.arrived(&now);
        let leave = s.leave(&now);
        // Only what the shell maximised and is still so; never the
        // user's own maximised window.
        assert_eq!(leave.restore, [1]);
        // Those set aside in their old order, then the newcomers.
        assert_eq!(leave.activate, [1, 2, 3, 4]);
        assert_eq!(s, Staging::default());
    }

    #[test]
    fn a_window_that_closed_is_forgotten() {
        let mut s = Staging::default();
        s.enter(&[window(1, Normal, false), window(2, Normal, false)]);
        assert_eq!(s.arrived(&[window(1, Normal, false)]), [1]);
        // 1 closed; its number given to a new window is a new window.
        assert!(s.arrived(&[]).is_empty());
        assert_eq!(s.arrived(&[window(1, Normal, false)]), [1]);
        // 2 closed while it waited: it does not come back.
        assert_eq!(s.leave(&[window(1, Maximized, false)]).activate, [1]);
    }
}
