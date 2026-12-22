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
mod tests {
    use alloc::format;
    use alloc::string::ToString;
    use alloc::vec::Vec;

    use super::*;

    #[test]
    fn words_are_heard_as_the_voice_comes_to_them() {
        // Ten letters in a second of sound: a tenth of a second a letter.
        let said = [("One two for.", 1000), ("Done.", 500)];
        assert_eq!(heard(&said, 0), "");
        // The first word shows as the sentence begins to sound.
        assert_eq!(heard(&said, 1), "One");
        assert_eq!(heard(&said, 300), "One");
        assert_eq!(heard(&said, 301), "One two");
        assert_eq!(heard(&said, 600), "One two");
        assert_eq!(heard(&said, 601), "One two for.");
        assert_eq!(heard(&said, 1000), "One two for.");
        // The next sentence as its own sound begins.
        assert_eq!(heard(&said, 1001), "One two for. Done.");
        assert_eq!(heard(&said, 9000), "One two for. Done.");
        // A sentence without words takes its time and shows nothing; one
        // without sound shows nothing either.
        assert_eq!(heard(&[("", 400), ("Yes.", 100)], 400), "");
        assert_eq!(heard(&[("", 400), ("Yes.", 100)], 401), "Yes.");
        assert_eq!(heard(&[("Never.", 0), ("Yes.", 100)], 50), "");
        assert_eq!(heard(&[], 50), "");
    }

    /// The sentences of `text`, given all at once.
    fn all(text: &str) -> Vec<String> {
        let mut sentences = Sentences::default();
        core::iter::from_fn(|| sentences.next(text, true)).collect()
    }

    #[test]
    fn an_answer_is_cut_where_its_sentences_end() {
        assert_eq!(
            all("Done. Neon Horizon is playing! Shall I turn it up?  Say so."),
            ["Done.", "Neon Horizon is playing!", "Shall I turn it up?", "Say so."]
        );
        assert_eq!(all("Good morning."), ["Good morning."]);
        assert_eq!(all("No full stop"), ["No full stop"]);
        assert_eq!(all("She said \"stop.\" Then she left."), ["She said \"stop.\"", "Then she left."]);
        assert_eq!(all("Wait... what? Really?!"), ["Wait...", "what?", "Really?!"]);
        assert_eq!(all("One line\nand another\n\nand a third."), ["One line", "and another", "and a third."]);
        assert_eq!(all(""), Vec::<String>::new());
        assert_eq!(all("  \n "), Vec::<String>::new());
    }

    #[test]
    fn a_full_stop_inside_a_sentence_ends_none() {
        assert_eq!(all("It is 3.5 metres. Yes."), ["It is 3.5 metres.", "Yes."]);
        assert_eq!(all("I saved word_count.rs for you."), ["I saved word_count.rs for you."]);
        assert_eq!(all("Use a tool, e.g. the editor. Fine."), ["Use a tool, e.g. the editor.", "Fine."]);
        assert_eq!(all("Dr. Lee called. Call back."), ["Dr. Lee called.", "Call back."]);
        assert_eq!(all("1. Open it.\n2. Save it."), ["1. Open it.", "2. Save it."]);
        // A number that ends a sentence does end it.
        assert_eq!(all("Fifteen percent of 80 is 12. Easy."), ["Fifteen percent of 80 is 12.", "Easy."]);
        assert_eq!(all("No. I cannot."), ["No.", "I cannot."]);
    }

    #[test]
    fn a_sentence_is_given_once_it_is_whole_and_not_before() {
        let answer = "Sure. It is 3.5 metres long, I think. Bye";
        let mut sentences = Sentences::default();
        let mut said = Vec::new();
        // As it is written, a letter at a time.
        for end in 1..=answer.len() {
            while let Some(sentence) = sentences.next(&answer[..end], false) {
                said.push((end, sentence));
            }
        }
        // Each as soon as what follows it shows that it is over.
        assert_eq!(said, [(6, "Sure.".to_string()), (38, "It is 3.5 metres long, I think.".to_string())]);
        assert_eq!(sentences.next(answer, false), None);
        assert_eq!(sentences.next(answer, true), Some("Bye".to_string()));
        assert_eq!(sentences.next(answer, true), None);
        assert_eq!(sentences.taken(), answer.len());
        // In pieces or at once, the sentences are the same.
        assert_eq!(all(answer), ["Sure.", "It is 3.5 metres long, I think.", "Bye"]);
    }

    #[test]
    fn a_sentence_too_long_for_the_voice_is_cut() {
        let clause = "this goes on and on without an end";
        let long = format!("{}, and at last it stops. Next.", [clause; 30].join(", "));
        let said = all(&long);
        assert!(said.len() > 3, "{said:?}");
        assert!(said.iter().all(|s| s.len() <= SENTENCE_BYTES && !s.is_empty()));
        assert!(said[0].ends_with(','), "{:?}", said[0]);
        assert_eq!(said.last().map(String::as_str), Some("Next."));
        // Nothing is lost or said twice.
        let words = |text: &str| text.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(words(&said.join(" ")), words(&long));
        // Without a comma or a space, it is cut where it must be; and
        // while it is still being written too.
        let run = "é".repeat(600);
        let said = all(&run);
        assert_eq!(said.iter().map(String::len).collect::<Vec<_>>(), [480, 480, 240]);
        let mut sentences = Sentences { taken: clause.len() + 1 };
        let next = sentences.next(&long[..clause.len() + SENTENCE_BYTES + 2], false).unwrap_or_default();
        assert!(next.ends_with(',') && next.len() > SENTENCE_BYTES / 2, "{next:?}");
    }

    #[test]
    fn an_answer_begins_with_its_first_clause() {
        let answer = "I found three flights to Lisbon on Friday, and the cheapest one leaves at ten. \
                      The next leaves at noon, which leaves you time for breakfast at home.";
        let cut = [
            "I found three flights to Lisbon on Friday,",
            "and the cheapest one leaves at ten.",
            // Only the first: the voice is ahead by then.
            "The next leaves at noon, which leaves you time for breakfast at home.",
        ];
        assert_eq!(all(answer), cut);
        // The same as it is written, and as soon as it can be told.
        let mut sentences = Sentences::default();
        let mut said = Vec::new();
        for end in 1..=answer.len() {
            while let Some(sentence) = sentences.next(&answer[..end], false) {
                said.push((end, sentence));
            }
        }
        assert_eq!(said, [(42 + 1 + CLAUSE_BYTES, cut[0].to_string()), (79, cut[1].to_string())]);
        // Not where a part would be short, nor inside a number or a word.
        for whole in [
            "Sure, the library opens at nine tomorrow.",
            "The library opens at nine tomorrow, I think.",
            "There are about sixty thousand (60,000) people in the stadium tonight.",
            "I have put the notes for the meeting at 14:30 into your calendar.",
        ] {
            assert_eq!(all(whole), [whole]);
        }
        // After a mark that comes too soon, the next one.
        assert_eq!(
            all("Yes, of course: it is the third door on the left; you can not miss it, I am sure."),
            ["Yes, of course: it is the third door on the left;", "you can not miss it, I am sure."]
        );
        // Two sentences are two, however long their clauses are.
        assert_eq!(
            all("The library opens at nine. It closes at six, which is when the last bus leaves."),
            ["The library opens at nine.", "It closes at six, which is when the last bus leaves."]
        );
    }

    #[test]
    fn the_voice_says_the_words_and_not_their_marks() {
        assert_eq!(voiced("**Done.** It is `saved`."), "Done. It is saved.");
        assert_eq!(voiced("## Steps"), "Steps");
        assert_eq!(voiced("- one\n- two"), "one two");
        assert_eq!(voiced("  spaced   out \n"), "spaced out");
        assert_eq!(voiced("2 * 3 is 6"), "2 * 3 is 6");
        assert_eq!(all("**Done. It is saved.** Use `ls -l"), ["Done.", "It is saved.", "Use ls -l"]);
        assert_eq!(voiced("---"), "");
        assert_eq!(voiced("..."), "");
        assert_eq!(all("Here:\n\n- **Rain**\n- *Dunes*\n\n---\nDone."), ["Here:", "Rain", "Dunes", "Done."]);
    }
}
