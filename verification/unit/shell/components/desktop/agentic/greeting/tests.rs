// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `shell::agentic::greeting`.

use super::*;

#[test]
fn a_timer_counts_down_like_a_clock() {
    assert_eq!(countdown(1198), "19:58");
    assert_eq!(countdown(59), "0:59");
    assert_eq!(countdown(0), "0:00");
    assert_eq!(countdown(3850), "1:04:10");
}

#[test]
fn greets_by_the_time_of_day_and_the_first_name() {
    assert_eq!(greeting(7, Some("Ada Lovelace")), "Good morning, Ada.");
    assert_eq!(greeting(13, Some("  Ada  ")), "Good afternoon, Ada.");
    assert_eq!(greeting(20, None), "Good evening.");
    assert_eq!(greeting(2, Some("")), "Hello.");
    assert_eq!(greeting(23, Some("Ada")), "Hello, Ada.");
    assert_eq!(first_name("Grace Brewster Hopper"), "Grace");
}

#[test]
fn says_how_to_begin() {
    assert_eq!(invitation("Veda", true), "Say \u{201c}Veda\u{201d}, or just start typing.");
    assert_eq!(invitation("Veda", false), "Just start typing.");
    // In writing, the model may be a service's: the line does not say
    // that it is on this computer.
    assert!(WRITTEN.starts_with("Just start typing") && !WRITTEN.contains("this computer"));
    // Without a voice, the way to one is named where there is one.
    assert!(voiceless(true).contains("Settings"));
    assert!(!voiceless(false).contains("Settings"));
    assert!(SUGGESTIONS.iter().all(|s| !s.is_empty() && s.len() < 40));
}
