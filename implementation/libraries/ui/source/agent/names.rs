// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Things by their names, as people say them ("play the aurora video",
//! "something by Miles Davis"): what speech recognition heard, scored
//! against names the same way in every application, so that they all
//! understand names alike.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// The least [`score`] that counts as a match.
pub const MIN_SCORE: u32 = 30;

/// The lower-case words of `s`.
pub fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.to_lowercase()).collect()
}

/// The words of a request that name the thing: all but the `filler` words
/// ("the", "play", the kind of thing asked for), or all of them if every
/// word is a filler word, as in a song called "The Song".
pub fn query_words(query: &str, filler: &[&str]) -> Vec<String> {
    let all = words(query);
    let named: Vec<String> = all.iter().filter(|w| !filler.contains(&w.as_str())).cloned().collect();
    if named.is_empty() { all } else { named }
}

/// How well `query`'s words name `name`: 100 for the same words, less for
/// its first words, some words in a row or some words anywhere, 0 for too
/// little in common.
pub fn score(query: &[String], name: &str) -> u32 {
    let nw = words(name);
    if query.is_empty() || nw.is_empty() {
        return 0;
    }
    let (q, n) = (query.join(" "), nw.join(" "));
    if q == n {
        return 100;
    }
    if q.replace(' ', "") == n.replace(' ', "") {
        return 95;
    }
    if format!("{n} ").starts_with(&format!("{q} ")) {
        return 85;
    }
    if format!(" {n} ").contains(&format!(" {q} ")) {
        return 75;
    }
    // Words in common; a longer word may be the start of the other
    // ("window" and "windows"), as speech recognition hears endings loosely.
    let same = |a: &str, b: &str| a == b || (a.len().min(b.len()) >= 4 && (a.starts_with(b) || b.starts_with(a)));
    let found = query.iter().filter(|w| nw.iter().any(|x| same(w, x))).count();
    if found * 2 < query.len() {
        return 0;
    }
    (found * 60 / query.len().max(nw.len())) as u32
}

/// The best of `names` for `query`'s words: its index, if any scores
/// [`MIN_SCORE`] or more (the first of equals).
pub fn best(query: &[String], names: &[&str]) -> Option<usize> {
    names
        .iter()
        .enumerate()
        .map(|(i, n)| (i, score(query, n)))
        .filter(|&(_, s)| s >= MIN_SCORE)
        .max_by_key(|&(i, s)| (s, usize::MAX - i))
        .map(|(i, _)| i)
}

#[cfg(test)]
#[path = "../../../../../verification/unit/libraries/ui/agent/names/tests.rs"]
mod tests;
