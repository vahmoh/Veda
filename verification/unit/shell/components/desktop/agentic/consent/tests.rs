// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `shell::agentic::consent`.

use super::*;

#[test]
fn what_is_asked_about_says_how_much_it_matters() {
    assert_eq!(risk_words(Risk::Routine), None);
    assert_eq!(risk_words(Risk::Sensitive).map(|w| w.0), Some("Sensitive"));
    assert_eq!(risk_words(Risk::Destructive).map(|w| w.0), Some("Destructive"));
}

#[test]
fn the_card_says_who_would_act_and_on_what() {
    assert_eq!(who_and_what("Files", "It cannot be restored."), "Files \u{00b7} It cannot be restored.");
    assert_eq!(who_and_what("Terminal", " "), "Terminal");
    assert_eq!(who_and_what("", "It cannot be restored."), "It cannot be restored.");
    assert_eq!(waiting("Publish v0.1.0"), "Publish v0.1.0 \u{2014} Waiting for you");
    assert_eq!(waiting(" "), "Waiting for you");
    // What reaches beyond this computer says so, first.
    assert_eq!(line("Terminal", "", true), "Terminal \u{00b7} This reaches beyond your computer.");
    assert_eq!(line("Terminal", "", false), "Terminal");
    assert_eq!(line("Mail", "To someone.", true), "Mail \u{00b7} This reaches beyond your computer. To someone.");
}
