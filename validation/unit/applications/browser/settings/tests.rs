// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `browser::settings`.

use super::*;

#[test]
fn settings_round_trip() {
    let mut s = Settings::default();
    assert_eq!(Settings::parse(&s.serialize()), s);
    s.search = "google".into();
    s.home = Home::Page("https://example.com/".into());
    s.restore = true;
    s.block_third_party_cookies = false;
    s.zoom = 125;
    s.acceleration = false;
    assert_eq!(Settings::parse(&s.serialize()), s);
}

#[test]
fn what_cannot_be_read_stays_as_it_is() {
    let s = Settings::parse("search=nowhere\nzoom=1000\nnonsense\nhome=\nrestore=maybe\n");
    assert_eq!(s, Settings::default());
}

#[test]
fn zoom_steps() {
    assert_eq!(zoom_step(100, true), 110);
    assert_eq!(zoom_step(100, false), 90);
    assert_eq!(zoom_step(300, true), 300);
    assert_eq!(zoom_step(30, false), 30);
    assert_eq!(zoom_step(105, true), 110);
    assert_eq!(zoom_step(105, false), 100);
}
