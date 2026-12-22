// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What someone means who speaks while the agent does.
//!
//! The agent's voice pauses for whoever speaks ([`crate::gate`]), and then
//! the agent has to know whether to go on. Between people not every sound is
//! an interruption, and it is not one here ([`meant`]):
//!
//! * **No words**, or the agent's own: a noise, or its voice come back from
//!   the loudspeakers after all. It goes on.
//! * **A nod** ("mm-hmm", "right"), or a sound that people make who have not
//!   found their words yet ("um"): someone listens. It goes on; but once it
//!   has asked something, the same word is the answer.
//! * **"Wait"**: it waits, without a word, until it hears more. "Go on" has it
//!   go on where it was.
//! * **Anything else** is their turn, and the answer is over.
//!
//! Someone may well say what the agent has just said: "the aurora", when it
//! offered the dunes or the aurora. So its words are only taken for its own
//! where nothing else shows that a person spoke, such as a sound that goes on
//! when the voice no longer does; and a word that would stop it never is.

use alloc::string::String;
use alloc::vec::Vec;

use crate::wake::distance;

/// What someone meant who spoke while the agent did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Meant {
    /// Nothing: no words, or the agent's own.
    Nothing,
    /// That they are listening.
    Nod,
    /// That it should wait.
    Wait,
    /// That it should go on.
    GoOn,
    /// Something of their own.
    Turn,
}

const NODS: &[&str] = &[
    "mm",
    "mmm",
    "mhm",
    "mmhm",
    "mmhmm",
    "hm",
    "hmm",
    "uh huh",
    "uhhuh",
    "aha",
    "ah",
    "oh",
    "yeah",
    "yep",
    "yup",
    "ok",
    "okay",
    "right",
    "all right",
    "alright",
    "i see",
    "got it",
    "sure",
    "good",
    "great",
    "nice",
    "cool",
    "wow",
    // Nothing yet, or a hum with the mouth half open.
    "uh",
    "um",
    "umm",
    "er",
    "erm",
    "huh",
    "eh",
    "maam",
    "mama",
];
/// Those of them that ask what it said, with a question mark.
const PARDON: &[&str] = &["hm", "hmm", "huh", "eh", "maam"];
const WAIT: &[&str] = &[
    "wait",
    "hold on",
    "hang on",
    "pause",
    "a moment",
    "a second",
    "a sec",
    "a minute",
    "one moment",
    "one second",
    "one sec",
    "one minute",
];
const GO_ON: &[&str] = &["go on", "go ahead", "carry on", "keep going", "continue", "resume"];
/// Words that come with those and change nothing.
const POLITE: &[&str] = &["please", "just", "give me", "for", "now", "then", "you can"];
/// Words that are never taken for the agent's own.
const ORDERS: &[&str] = &["no", "stop", "wait", "cancel", "yes", "pause", "enough", "quiet"];

/// The agent's own words are looked for among the last so many it has said:
/// what reached the microphone before its voice paused is no longer.
const LATELY: usize = 10;

/// Lower-case words, without punctuation.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || c == '-' || c == '—')
        .map(|word| word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>())
        .filter(|word| !word.is_empty())
        .collect()
}

/// How many of the first of `words` are one of `phrases` (the longest).
fn leads(words: &[String], phrases: &[&str]) -> usize {
    let whole = phrases.iter().filter(|phrase| phrase.split(' ').zip(words).all(|(a, b)| a == b));
    whole.map(|phrase| phrase.split(' ').count()).filter(|&count| count <= words.len()).max().unwrap_or(0)
}

/// Whether `words` may become one of `phrases`, the last of them half said.
fn may_lead(words: &[String], phrases: &[&str]) -> bool {
    let Some((last, before)) = words.split_last() else { return true };
    phrases.iter().any(|phrase| {
        let mut rest = phrase.split(' ');
        before.iter().all(|word| rest.next() == Some(word))
            && rest.next().is_some_and(|word| word.starts_with(last.as_str()))
    })
}

/// Whether `words` say nothing but some of `phrases` and, beside them, some of
/// `others`; or may come to it, where there is `more` to be heard.
fn only(mut words: &[String], phrases: &[&str], others: &[&[&str]], more: bool) -> bool {
    let mut said = false;
    while !words.is_empty() {
        let theirs = leads(words, phrases);
        said |= theirs > 0;
        let count = others.iter().map(|others| leads(words, others)).fold(theirs, usize::max);
        if count == 0 {
            return more && (may_lead(words, phrases) || others.iter().any(|others| may_lead(words, others)));
        }
        words = &words[count..];
    }
    said
}

/// Whether a recogniser may have written `heard` for `said`.
fn alike(heard: &str, said: &str) -> bool {
    let letters = heard.chars().count().min(said.chars().count());
    let off = if letters >= 7 { 2 } else { usize::from(letters >= 4) };
    heard == said || (off > 0 && distance(heard, said) <= off)
}

/// Whether `heard` is some of what the agent has `said`, one word after the
/// other: the first may have been cut at its start and the last at its end,
/// and one in four may be heard wrong.
fn own(heard: &[String], said: &[String]) -> bool {
    if let [word] = heard
        && ORDERS.contains(&word.as_str())
    {
        return false;
    }
    let (last, several) = (heard.len().saturating_sub(1), heard.len() > 1);
    said.windows(heard.len().max(1)).any(|said| {
        let same = |(i, (heard, said)): (usize, (&String, &String))| {
            alike(heard, said)
                || (several && i == 0 && said.ends_with(heard.as_str()))
                || (several && i == last && said.starts_with(heard.as_str()))
        };
        let wrong = heard.iter().zip(said).enumerate().filter(|&pair| !same(pair)).count();
        wrong <= heard.len() / 4
    })
}

/// Whether `heard`, whose words are `theirs`, asks what the agent said.
fn pardon(heard: &str, theirs: &[String]) -> bool {
    heard.trim_end().ends_with('?') && theirs.last().is_some_and(|last| PARDON.contains(&last.as_str()))
}

/// What someone means who says `heard` while the agent speaks, whose voice has
/// come to the end of `said` (or a word before it). `person`: someone speaks,
/// whatever the words are. `more`: they have not finished, and it is what they
/// may still come to mean.
fn meaning(heard: &str, said: &str, person: bool, more: bool) -> Meant {
    let (theirs, mine) = (words(heard), words(said));
    let lately = &mine[mine.len().saturating_sub(LATELY)..];
    if theirs.is_empty() || (!person && own(&theirs, lately)) {
        Meant::Nothing
    } else if only(&theirs, WAIT, &[NODS, POLITE], more) {
        Meant::Wait
    } else if only(&theirs, GO_ON, &[NODS, POLITE], more) {
        Meant::GoOn
    } else if only(&theirs, NODS, &[], more) && !said.contains('?') && !pardon(heard, &theirs) {
        Meant::Nod
    } else {
        Meant::Turn
    }
}

/// What someone meant who said `heard` while the agent spoke, whose voice had
/// come to the end of `said` (or a word before it). `person`: someone spoke,
/// whatever the words are.
pub fn meant(heard: &str, said: &str, person: bool) -> Meant {
    meaning(heard, said, person, false)
}

/// Whether someone who has said `heard`, and may not have finished, takes the
/// word: with more than one word, whatever may follow.
pub fn takes_the_word(heard: &str, said: &str, person: bool) -> bool {
    words(heard).len() > 1 && meaning(heard, said, person, true) == Meant::Turn
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAID: &str = "The dentist is at three on Friday, and your sister comes at";

    #[test]
    fn a_nod_does_not_stop_the_agent() {
        for heard in [
            "Mm-hmm.",
            "Uh-huh.",
            "Okay.",
            "Yeah, okay.",
            "Right. I see.",
            "Mhm.",
            "Hmm.",
            "All right.",
            "Uh...",
            "Um, okay.",
            "Huh.",
            "Ma'am.",
        ] {
            assert_eq!(meant(heard, SAID, true), Meant::Nod, "{heard}");
            assert!(!takes_the_word(heard, SAID, true), "{heard}");
            // Asked something, that is the answer.
            assert_eq!(meant(heard, "Shall I move the dentist? It is at three", true), Meant::Turn, "{heard}");
        }
        for heard in ["Okay, and tomorrow?", "Right, cancel it.", "Yes.", "No.", "I see a problem.", "Um, no.", "Huh?"]
        {
            assert_eq!(meant(heard, SAID, true), Meant::Turn, "{heard}");
        }
    }

    #[test]
    fn wait_and_go_on_are_no_turns() {
        for heard in ["Wait.", "Wait, wait.", "Hold on.", "Hold on a second.", "Just a moment, please.", "Okay, wait."]
        {
            assert_eq!(meant(heard, SAID, true), Meant::Wait, "{heard}");
        }
        for heard in ["Go on.", "Okay, go on.", "Please continue.", "You can go ahead now."] {
            assert_eq!(meant(heard, SAID, true), Meant::GoOn, "{heard}");
        }
        for heard in
            ["Wait for the train.", "Go on Friday.", "Just.", "Please.", "Hold on to it.", "Continue with the list."]
        {
            assert_eq!(meant(heard, SAID, true), Meant::Turn, "{heard}");
        }
    }

    #[test]
    fn its_own_words_are_nobodys_turn() {
        // As they come back: with a piece missing, or a letter wrong.
        for heard in ["", " ", "...", "sister", "and your sister", "riday and your sis", "Friday and your mister comes"]
        {
            assert_eq!(meant(heard, SAID, false), Meant::Nothing, "{heard:?}");
            assert!(!takes_the_word(heard, SAID, false), "{heard:?}");
        }
        // Not what it said a while ago, nor what stops it.
        for heard in ["The dentist", "Friday is no good", "your brother", "sis"] {
            assert_eq!(meant(heard, &alloc::format!("{SAID} seven in the evening"), false), Meant::Turn, "{heard}");
        }
        for heard in ["Stop.", "No.", "Cancel."] {
            assert_eq!(meant(heard, "I can stop it, or cancel, no matter", false), Meant::Turn, "{heard}");
        }
    }

    #[test]
    fn someone_may_say_what_the_agent_said() {
        let said = "I could show you the dunes or the aurora";
        assert_eq!(meant("The aurora.", said, false), Meant::Nothing);
        assert_eq!(meant("The aurora.", said, true), Meant::Turn);
        assert_eq!(meant("The aurora, please.", said, false), Meant::Turn);
    }

    #[test]
    fn someone_takes_the_word_with_words_of_their_own() {
        // A word by itself may be a nod, or the first of "wait a second".
        for heard in ["Actually", "Hold", "What"] {
            assert!(!takes_the_word(heard, SAID, true), "{heard}");
        }
        for heard in ["Actually, keep", "Hold it", "What about", "Okay but", "Wait what"] {
            assert!(takes_the_word(heard, SAID, false), "{heard}");
        }
        for heard in ["Hold on", "Wait a", "Okay okay"] {
            assert!(!takes_the_word(heard, SAID, false), "{heard}");
        }
        // The last word may be half said.
        for heard in ["Go o", "Hold o", "Okay, wai", "Okay, pl", "Wait a sec", "All ri", "Okay, go o"] {
            assert!(!takes_the_word(heard, SAID, true), "{heard}");
        }
        for heard in ["Go to", "Hold of", "Okay, wall", "Okay go of"] {
            assert!(takes_the_word(heard, SAID, true), "{heard}");
        }
    }
}
