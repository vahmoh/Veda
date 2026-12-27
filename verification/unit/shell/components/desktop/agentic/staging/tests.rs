// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `shell::agentic::staging`.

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
    assert_eq!(s.arrived(&[window(1, Maximized, false), window(2, Maximized, false), window(3, Normal, false)]), [3]);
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
