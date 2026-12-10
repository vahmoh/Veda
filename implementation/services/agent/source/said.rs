// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What of a conversation goes to the system log.
//!
//! Every program can read the log (the Terminal's `dmesg`), it goes out of
//! the serial port, and a live system keeps it on its stick. What the user
//! and the agent say, what the agent's functions are called with (a Wi-Fi
//! password among it) and what they answer (the text of a file, of a page)
//! therefore stay out of it: a line says that something was said, and how
//! much ([`Said`]). The conversation is kept where the agent's memory is,
//! in its private directory, and nowhere else.
//!
//! The tests follow a conversation by the log, and ask for its words with
//! `agent.log-words` on the kernel command line ([`log_words`]), which is
//! the computer's owner's to set.

use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering};

/// Whether the log takes the words.
static WORDS: AtomicBool = AtomicBool::new(false);

/// Has the log take the words from now on.
pub fn log_words() {
    WORDS.store(true, Ordering::Relaxed);
}

/// Whether the log takes the words.
pub fn logs_words() -> bool {
    WORDS.load(Ordering::Relaxed)
}

/// Text of a conversation, as a line of the log shows it: how many
/// characters it has, or itself where the log takes the words.
pub struct Said<'a> {
    text: &'a str,
    most: usize,
}

/// `text`, for the log.
pub fn said(text: &str) -> Said<'_> {
    Said { text, most: usize::MAX }
}

/// The first `most` characters of `text`, for the log.
pub fn start(text: &str, most: usize) -> Said<'_> {
    Said { text, most }
}

impl fmt::Display for Said<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !logs_words() {
            return write!(f, "({} characters)", self.text.chars().count());
        }
        self.text.chars().take(self.most).try_for_each(|c| f.write_char(c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::format;

    #[test]
    fn the_log_has_sizes_until_asked_for_words() {
        // One test, as the switch is the process's.
        assert_eq!(format!("user: {}", said("the password is hunter2")), "user: (23 characters)");
        assert_eq!(format!("{}", start("{\"password\":\"hunter2\"}", 5)), "(22 characters)");
        log_words();
        assert_eq!(format!("user: {}", said("the password is hunter2")), "user: the password is hunter2");
        assert_eq!(format!("{}", start("{\"password\":\"hunter2\"}", 5)), "{\"pas");
    }
}
