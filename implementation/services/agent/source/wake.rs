// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Recognising that someone is talking to the agent.
//!
//! While asleep the agent hears transcripts of what is said near the
//! computer. It wakes when it is addressed by name — "Veda, play some
//! music", "Hey Veda", "what time is it, Veda?" — but not when it is only
//! mentioned ("I was telling Anna about Veda yesterday").
//!
//! A call starts or ends a sentence (or a clause: the recogniser
//! punctuates), so a transcript that also holds other things — a song's
//! words, someone else talking — still wakes it when the name starts or
//! ends one of its sentences. The recogniser does not always spell the name
//! the same way: a letter more counts too ("Vedai"), and after a "hey" one
//! letter off ("Hey Vida"), except for common words ("hey very" does not
//! call an agent named Vera). Without a "hey" another name is another's
//! ("Vera, open the door").
//!
//! Hearing costs: a [`Budget`] caps the speech recognition that listening
//! for the name may use each hour.

use alloc::string::String;
use alloc::vec::Vec;

/// Words people put before a name when calling someone.
const OPENERS: &[&str] =
    &["hey", "hi", "hello", "ok", "okay", "yo", "oh", "so", "um", "uh", "well", "and", "excuse", "me", "dear"];

/// What the recogniser writes for "hey" now and then, right before a name.
const MISHEARD: &[&str] = &["he", "hay", "eh", "ay", "te", "tay"];

/// Common words never taken for a name one letter off ("very" is not
/// "Vera", "now" is not "Nova").
const COMMON: &[&str] = &[
    "a", "about", "after", "again", "all", "also", "an", "and", "any", "are", "area", "as", "ask", "at", "away",
    "back", "bad", "be", "bear", "been", "best", "big", "both", "but", "by", "call", "came", "can", "car", "care",
    "come", "could", "day", "dear", "did", "do", "does", "done", "down", "each", "else", "era", "even", "ever",
    "every", "eye", "far", "fear", "feel", "few", "fine", "for", "from", "game", "get", "give", "go", "good", "got",
    "had", "has", "have", "he", "hear", "her", "here", "hey", "him", "his", "home", "how", "if", "in", "into", "is",
    "it", "its", "just", "keep", "kind", "know", "last", "let", "like", "line", "look", "lot", "made", "make", "man",
    "many", "may", "me", "mean", "more", "most", "move", "much", "must", "my", "name", "near", "need", "never", "new",
    "next", "nice", "no", "nor", "not", "now", "of", "off", "oh", "ok", "old", "on", "once", "one", "only", "open",
    "or", "our", "out", "over", "own", "part", "play", "put", "real", "right", "said", "same", "say", "see", "seem",
    "she", "show", "so", "some", "song", "stop", "such", "sure", "take", "tell", "than", "that", "the", "them", "then",
    "there", "these", "they", "this", "time", "to", "too", "turn", "two", "up", "us", "use", "vary", "verb", "very",
    "want", "was", "way", "we", "wear", "well", "went", "were", "what", "when", "where", "who", "why", "will", "with",
    "work", "would", "year", "yes", "yet", "you", "your",
];

/// Lower-case words without punctuation.
pub(crate) fn words(s: &str) -> Vec<String> {
    s.split(|c: char| c.is_whitespace() || is_break(c) || c == '"')
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

/// Punctuation that ends a sentence or a clause.
fn is_break(c: char) -> bool {
    matches!(c, ',' | '.' | '!' | '?' | ';' | ':')
}

/// Edit distance, for words the recogniser spells slightly differently.
pub(crate) fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = alloc::vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + (ca != cb) as usize).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Whether `word` is the name: exactly, or with a possessive "'s"; and for
/// names of four letters or more also with a letter more at its end, or one
/// letter off after an opener (`called`), unless it is a common word.
fn is_name(word: &str, name: &str, called: bool) -> bool {
    let word = word.strip_suffix("'s").unwrap_or(word);
    let near = distance(word, name) <= 1 && (called || word.starts_with(name));
    word == name || (near && name.chars().count() >= 4 && !COMMON.contains(&word))
}

/// How the agent called `name` is called, as a recogniser is to write it: it
/// does not know the name, and would write one it knows.
pub fn calls(name: &str) -> Vec<String> {
    let name = name.trim();
    let openers = ["", "Hey ", "Hi ", "Hello ", "Okay ", "OK ", "Ok "];
    openers.iter().map(|opener| alloc::format!("{opener}{name}")).filter(|_| !name.is_empty()).collect()
}

/// How many words of a clause come before the name that calls: an opener or
/// two ("Hey Veda", "Okay, so Veda"), the last of them perhaps misheard.
fn openers(clause: &[String], name: &str) -> usize {
    let before = clause.iter().take_while(|x| OPENERS.contains(&x.as_str())).count();
    let misheard = clause.get(before).is_some_and(|x| MISHEARD.contains(&x.as_str()));
    if misheard && clause.get(before + 1).is_some_and(|x| x == name) { before + 1 } else { before }
}

/// Whether what is heard so far of someone who still speaks calls the agent
/// called `name`, whatever follows: a clause begins with the name, after an
/// opener or two. The last word may not be over ("Hey Ved"), so it has to be
/// the name as it is written.
pub fn calling(heard: &str, name: &str) -> bool {
    let name = words(name);
    let Some(first) = name.first() else { return false };
    heard.split_inclusive(is_break).any(|piece| {
        let clause = words(piece);
        let before = openers(&clause, first);
        let called = clause.get(before..before + name.len()).is_some_and(|called| {
            let over = clause.len() > before + name.len() || piece.ends_with(is_break);
            called.iter().zip(&name).all(|(x, name)| x == name || over && is_name(x, name, before > 0))
        });
        before <= 2 && called
    })
}

/// Whether `word` sounds a little like the name (two letters off at most):
/// for the log, when a transcript came close but did not wake the agent.
pub fn resembles(transcript: &str, name: &str) -> bool {
    let Some(name) = words(name).into_iter().next() else { return false };
    words(transcript).iter().any(|w| distance(w, &name) <= 2 && !COMMON.contains(&w.as_str()))
}

/// What the agent says when it is woken with nothing asked of it: a
/// greeting of the `hour` of the day, or less where it has greeted
/// `lately`.
pub fn greeting(hour: u32, lately: bool) -> &'static str {
    match hour {
        _ if lately => "Yes?",
        5..=11 => "Good morning.",
        12..=17 => "Good afternoon.",
        18..=21 => "Good evening.",
        _ => "Hello.",
    }
}

/// If `transcript` addresses the agent called `name`, what was asked
/// (possibly nothing: "Hey Veda" just wakes it).
pub fn addressed(transcript: &str, name: &str) -> Option<String> {
    find_call(transcript, name).map(|(_, request)| request)
}

/// If `transcript` addresses the agent called `name`, the transcript from
/// the call on: what comes before it (a song's words, someone else) is
/// left out ("... moonlight. Veda, turn it down." is "Veda, turn it down.").
pub fn call(transcript: &str, name: &str) -> Option<String> {
    find_call(transcript, name).map(|(at, _)| String::from(transcript[at..].trim()))
}

/// Where the call starts in `transcript` (a byte offset) and what was
/// asked.
fn find_call(transcript: &str, name: &str) -> Option<(usize, String)> {
    let name_words = words(name);
    let name = name_words.first()?;
    // Words before each clause, over the whole transcript, and the clause
    // before if a comma joined it to this one (the same sentence).
    let mut before = 0;
    let mut at = 0;
    let mut joined: Option<(usize, Vec<String>)> = None;
    for piece in transcript.split_inclusive(is_break) {
        let w = words(piece);
        // Called at the start, after an opener or two: "Hey Veda, ..."
        let start = openers(&w, name);
        if start <= 2 && w.get(start).is_some_and(|x| is_name(x, name, start > 0)) {
            let rest = after_words(transcript, before + start + name_words.len());
            if !rest.chars().any(char::is_alphanumeric)
                && let Some((joined_at, joined)) = joined
            {
                // Only the name, after the request in the same sentence:
                // "What time is it, Veda?"
                return Some((joined_at, request_before(&joined)));
            }
            if !rest.chars().any(char::is_alphanumeric) {
                return Some((at, String::new()));
            }
            return Some((at, rest));
        }
        // Called at the end: "... what time is it Veda"
        if w.len() >= 2 && w.last().is_some_and(|x| is_name(x, name, false)) {
            return Some((at, request_before(&w[..w.len() - 1])));
        }
        before += w.len();
        joined = piece.trim_end().ends_with(',').then_some((at, w));
        at += piece.len();
    }
    None
}

/// What was asked before the name: the words, without openers at the end
/// ("play some music, hey" is "play some music").
fn request_before(w: &[String]) -> String {
    let mut end = w.len();
    while end > 0 && OPENERS.contains(&w[end - 1].as_str()) {
        end -= 1;
    }
    w[..end].join(" ")
}

/// How much speech recognition listening for the name may use: so much in
/// each period (ten minutes an hour, say), so that a television or music
/// playing all day cannot run up the bill. It belongs to the agent rather
/// than to one stretch of listening, which starts anew at every wake, after
/// every conversation and on every change of settings: what a period used
/// counts until the period is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Budget {
    allowed_ns: u64,
    period_ns: u64,
    /// When the current period began, and how much it has used.
    start_ns: u64,
    used_ns: u64,
    /// Running out was reported in this period.
    reported: bool,
}

impl Budget {
    /// `allowed_ns` of recognition in every `period_ns`, the first period
    /// beginning at `now`.
    pub fn new(allowed_ns: u64, period_ns: u64, now: u64) -> Budget {
        Budget { allowed_ns, period_ns: period_ns.max(1), start_ns: now, used_ns: 0, reported: false }
    }

    /// Whether recognition may start at `now`.
    pub fn allows(&mut self, now: u64) -> bool {
        if now.saturating_sub(self.start_ns) >= self.period_ns {
            self.start_ns = now;
            self.used_ns = 0;
            self.reported = false;
        }
        self.used_ns < self.allowed_ns
    }

    /// Records `ns` of recognition.
    pub fn spend(&mut self, ns: u64) {
        self.used_ns = self.used_ns.saturating_add(ns);
    }

    /// True the first time in a period that it is asked after running out
    /// (to say so once).
    pub fn report_exhausted(&mut self) -> bool {
        !core::mem::replace(&mut self.reported, true)
    }
}

/// The transcript after its first `skip` words, keeping its punctuation.
fn after_words(transcript: &str, skip: usize) -> String {
    let mut seen = 0;
    let mut rest = transcript;
    while seen < skip {
        let t = rest.trim_start_matches(|c: char| !c.is_alphanumeric());
        let end = t.find(|c: char| c.is_whitespace() || is_break(c) || c == '"').unwrap_or(t.len());
        rest = &t[end..];
        seen += 1;
    }
    String::from(rest.trim_start_matches(|c: char| c.is_whitespace() || is_break(c)).trim_end())
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/agent/wake/tests.rs"]
mod tests;
