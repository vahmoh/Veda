// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! An answer in sentences, for the voice.
//!
//! A language model writes its answer a few letters at a time, and the
//! voice on this computer says a sentence at a time: it makes no sound
//! before it has all of what it is to say (`proto::models`). So that the
//! agent begins to speak while its answer is still being written, the
//! answer is cut into sentences as it grows ([`Sentences`]), and each is
//! given to the voice as soon as it is whole.
//!
//! * **Where a sentence ends**: after a full stop, a question mark, an
//!   exclamation mark or an ellipsis, with what closes a quotation or a
//!   bracket after it, once something follows: a number goes on after
//!   its point (`3.5`), and an answer still being written may too. A
//!   line's end is a sentence's. A full stop after an item's number
//!   (`1.`) or after one of a few short forms (`e.g.`) ends none.
//! * **How long**: at most [`SENTENCE_BYTES`], which is the most the
//!   voice takes at once. A longer one is cut at a comma, or else between
//!   two words.
//! * **The first begins soonest**: the voice takes the longer to make a
//!   sentence the longer it is, and until the first is made nothing is
//!   heard. So an answer's first sentence is cut after its first clause
//!   where both parts are long enough to be said for themselves
//!   ([`CLAUSE_BYTES`]): the rest is made while that sounds.
//! * **What is said** ([`voiced`]): the words, without the marks a model
//!   puts around them for emphasis, in front of a list's items or of a
//!   heading. What has no letter or digit in it is not said.
//! * **What was heard** ([`heard`]) of sentences whose sound plays: the
//!   words the voice has come to, taking a sentence's sound to be spread
//!   over its letters.

use alloc::string::String;
use alloc::vec::Vec;

use crate::local::unmarked;

/// The most the voice is given at once (bytes): what the models service
/// takes (`proto::models::SPEAK_BYTES`).
pub const SENTENCE_BYTES: usize = 480;

/// The least that is said for itself of a sentence that is cut to begin
/// soon (bytes): about a second and a half of speech.
const CLAUSE_BYTES: usize = 24;

/// What has been heard of `said`, sentences given to the voice's stream
/// one after the other, each with the frames its sound takes, when
/// `played` frames of them have sounded: the sentences that are over,
/// and of the one that sounds the words the voice has come to. A
/// sentence's sound is taken to be spread evenly over its letters, which
/// is near enough for words to appear as they are said. A sentence
/// without words (a line that is shown otherwise) only takes its time.
pub fn heard(said: &[(&str, usize)], played: usize) -> String {
    let mut words: Vec<&str> = Vec::new();
    let mut before = 0usize;
    for (text, frames) in said {
        let sounded = played.saturating_sub(before).min(*frames) as u64;
        before = before.saturating_add(*frames);
        if sounded == 0 {
            break;
        }
        let letters: u64 = text.split_whitespace().map(|word| word.chars().count() as u64).sum();
        let mut passed = 0u64;
        for word in text.split_whitespace() {
            // The voice has come to a word when the sound of the letters
            // before it has played.
            if passed * (*frames as u64) >= sounded * letters {
                break;
            }
            words.push(word);
            passed += word.chars().count() as u64;
        }
    }
    words.join(" ")
}

/// Short forms whose full stop ends no sentence.
const SHORT_FORMS: [&str; 7] = ["e.g", "i.e", "mr", "mrs", "ms", "dr", "vs"];

/// An answer as it is cut into sentences: how much of it was taken.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sentences {
    taken: usize,
}

/// Whether `c` ends a sentence.
fn ends(c: char) -> bool {
    matches!(c, '.' | '?' | '!' | '…')
}

/// Whether `c` closes a quotation, a bracket or what a model marked.
fn closes(c: char) -> bool {
    matches!(c, '"' | '\'' | ')' | ']' | '”' | '’' | '»' | '*' | '`')
}

/// Whether the full stop at `at` in `text` ends no sentence: it follows
/// an item's number or a short form.
fn inside(text: &str, at: usize) -> bool {
    let word = text[..at].rsplit(|c: char| c.is_whitespace() || c == '(').next().unwrap_or("");
    if word.is_empty() {
        return false;
    }
    let line = text[..at - word.len()].rsplit('\n').next().unwrap_or("");
    // An item's number leads its line.
    let numbered = word.bytes().all(|b| b.is_ascii_digit()) && line.trim().is_empty();
    numbered || SHORT_FORMS.iter().any(|form| word.eq_ignore_ascii_case(form))
}

/// Where the first sentence of `text` ends (the byte after it), if one
/// is whole there: with `end`, `text` is all there will be.
fn boundary(text: &str, end: bool) -> Option<usize> {
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == '\n' {
            if !text[..at].trim().is_empty() {
                return Some(at + 1);
            }
            continue;
        }
        if !ends(c) || (c == '.' && inside(text, at)) {
            continue;
        }
        // The marks that go with it: more of its kind, and what closes.
        let mut after = at + c.len_utf8();
        while let Some(&(next, more)) = chars.peek() {
            if !ends(more) && !closes(more) {
                break;
            }
            after = next + more.len_utf8();
            chars.next();
        }
        match chars.peek() {
            Some((_, next)) if next.is_whitespace() => return Some(after),
            // Something goes on: `3.5`, `word_count.rs`.
            Some(_) => {}
            None if end => return Some(after),
            None => return None,
        }
    }
    (end && !text.trim().is_empty()).then_some(text.len())
}

/// Where to cut `text`, which is longer than a sentence may be: after
/// the last comma that leaves it short enough, or else the last space.
fn cut(text: &str) -> usize {
    let mut limit = SENTENCE_BYTES.min(text.len());
    while !text.is_char_boundary(limit) {
        limit -= 1;
    }
    let within = &text[..limit];
    let comma = within.rmatch_indices([',', ';', ':']).map(|(at, _)| at + 1).find(|at| *at > limit / 2);
    let space = within.rfind(char::is_whitespace).filter(|at| *at > 0);
    comma.or(space).unwrap_or(limit)
}

/// Where the first clause of a sentence ends that begins `text` and goes
/// on for `text`'s first `len` bytes at least: after the first comma,
/// semicolon or colon that leaves [`CLAUSE_BYTES`] on both sides of it.
/// `None` too while that cannot be told yet, so that it is the same
/// place however the text comes.
fn clause(text: &str, len: usize) -> Option<usize> {
    let sentence = text.get(..len)?;
    let mut marks = sentence.match_indices([',', ';', ':']).map(|(at, _)| at + 1);
    let at = marks.find(|at| *at >= CLAUSE_BYTES && sentence[*at..].starts_with(' '))?;
    (sentence[at..].trim().len() >= CLAUSE_BYTES).then_some(at)
}

/// What of `text` the voice says: its words (see the module's
/// documentation). Empty if there is nothing to say in it.
pub fn voiced(text: &str) -> String {
    let mut said = String::new();
    for line in unmarked(text).lines() {
        // What leads a heading or an item of a list.
        let line = line.trim().trim_start_matches('#').trim_start();
        let line = ["- ", "* ", "• ", "– "].iter().find_map(|mark| line.strip_prefix(mark)).unwrap_or(line);
        for word in line.split_whitespace() {
            // A mark left at a word's edge opened or closed in another
            // sentence (`**Done. It is saved.**`); one that stands alone
            // is the text's own (`2 * 3`).
            let bare = word.trim_matches(['*', '`']);
            let word = if bare.is_empty() { word } else { bare };
            if !said.is_empty() {
                said.push(' ');
            }
            said.push_str(word);
        }
    }
    if said.chars().any(char::is_alphanumeric) { said } else { String::new() }
}

impl Sentences {
    /// The next sentence of the answer `text`, which has grown since the
    /// last was taken and never changes in what was taken: `None` until
    /// one is whole. With `end`, `text` is the whole answer, and what is
    /// left of it is its last sentence.
    pub fn next(&mut self, text: &str, end: bool) -> Option<String> {
        loop {
            let rest = text.get(self.taken..)?;
            let whole = boundary(rest, end);
            let first = if self.taken == 0 { clause(rest, whole.unwrap_or(rest.len())) } else { None };
            // One that does not end in time is cut.
            let len = match first.or(whole) {
                Some(len) if len <= SENTENCE_BYTES => len,
                Some(_) => cut(rest),
                None if rest.len() > SENTENCE_BYTES => cut(rest),
                None => return None,
            };
            if len == 0 {
                return None;
            }
            self.taken += len;
            let said = voiced(&rest[..len]);
            if !said.is_empty() {
                return Some(said);
            }
        }
    }

    /// How much of the answer was taken (bytes).
    pub fn taken(&self) -> usize {
        self.taken
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/agent/sentences/tests.rs"]
mod tests;
