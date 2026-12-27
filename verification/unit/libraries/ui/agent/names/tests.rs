// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ui::agent::names`.

use super::*;

const NAMES: [&str; 3] = ["Aurora Timelapse", "Countdown", "Rising Bubbles"];
const FILLER: [&str; 5] = ["the", "a", "video", "play", "one"];

fn find(query: &str) -> Option<usize> {
    best(&query_words(query, &FILLER), &NAMES)
}

#[test]
fn names_as_people_say_them() {
    assert_eq!(find("Aurora Timelapse"), Some(0));
    assert_eq!(find("the aurora video"), Some(0));
    assert_eq!(find("count down"), Some(1));
    assert_eq!(find("play the bubbles one"), Some(2));
    assert_eq!(find("rising bubble"), Some(2), "endings heard loosely");
    assert_eq!(find("casablanca"), None);
    assert_eq!(find(""), None);
}

#[test]
fn scores_from_the_same_words_down() {
    let q = |s: &str| query_words(s, &FILLER);
    assert_eq!(score(&q("so what"), "So What"), 100);
    assert_eq!(score(&q("blue in green"), "Blue-in-Green"), 100);
    assert_eq!(score(&q("count down"), "Countdown"), 95);
    assert_eq!(score(&q("kind of"), "Kind of Blue"), 85);
    assert_eq!(score(&q("of blue"), "Kind of Blue"), 75);
    assert_eq!(score(&q("blue kind"), "Kind of Blue"), 40);
    assert_eq!(score(&q("green dolphin"), "Kind of Blue"), 0);
    // Filler words name nothing, unless they are all there is.
    assert_eq!(query_words("play the video", &FILLER), ["play", "the", "video"]);
    assert_eq!(query_words("play the aurora video", &FILLER), ["aurora"]);
}
