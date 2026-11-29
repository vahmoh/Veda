// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the shell keeps of each account's choices about its two modes: the
//! mode it showed last, which it shows again as the account signs in, and
//! whether the agent answers aloud in Agentic Mode. A small text file in
//! the account's home ([`path`]), a line a choice, read like any file a
//! program may have written: what it does not say, or says wrongly, is as
//! it is for a new account ([`Prefs::default`]).

use alloc::format;
use alloc::string::String;

use proto::shell::Mode;

/// An account's choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefs {
    /// The mode the shell shows.
    pub mode: Mode,
    /// The agent answers aloud.
    pub voice: bool,
}

impl Default for Prefs {
    /// A new account's: the desktop, and an agent that speaks.
    fn default() -> Prefs {
        Prefs { mode: Mode::Desktop, voice: true }
    }
}

/// Where the choices of the account whose home is `home` are kept.
pub fn path(home: &str) -> String {
    format!("{home}/.config/shell-mode")
}

impl Prefs {
    /// The choices `text` keeps.
    pub fn parse(text: &str) -> Prefs {
        let mut prefs = Prefs::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            match (key.trim(), value.trim()) {
                ("mode", name) => prefs.mode = Mode::parse(name).unwrap_or(prefs.mode),
                ("voice", "on") => prefs.voice = true,
                ("voice", "off") => prefs.voice = false,
                _ => {}
            }
        }
        prefs
    }

    /// What is kept of them.
    pub fn format(&self) -> String {
        format!("mode={}\nvoice={}\n", self.mode.name(), if self.voice { "on" } else { "off" })
    }
}

#[cfg(test)]
mod tests {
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
}
