// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `shell::agentic::prefs`.

use super::*;

#[test]
fn choices_are_kept_and_read_back() {
    for mode in [Mode::Desktop, Mode::Agentic] {
        for voice in [true, false] {
            let prefs = Prefs { mode, voice };
            assert_eq!(Prefs::parse(&prefs.format()), prefs);
        }
    }
    assert_eq!(Prefs { mode: Mode::Agentic, voice: false }.format(), "mode=agentic\nvoice=off\n");
    assert_eq!(path("/home/user"), "/home/user/.config/shell-mode");
}

#[test]
fn a_file_that_says_nothing_sensible_is_a_new_accounts() {
    assert_eq!(Prefs::parse(""), Prefs::default());
    assert_eq!(Prefs::parse("mode=sideways\nvoice=loud\n\u{0}\u{1}garbage"), Prefs::default());
    // What it does say holds, whatever else is there.
    let prefs = Prefs::parse("  mode = agentic \nsomething=else\nvoice=off");
    assert_eq!(prefs, Prefs { mode: Mode::Agentic, voice: false });
    assert_eq!(Prefs::default(), Prefs { mode: Mode::Desktop, voice: true });
}
