// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::sentences`.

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
