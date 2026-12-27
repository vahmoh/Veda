// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A text as the voice is to read it aloud.
//!
//! The voice comes with rules that turn a text into sounds, and they read
//! most of what people write as people do: numbers, money, "Dr.", "e.g.".
//! What they read wrong is written out here first ([`aloud`]):
//!
//! * **"No."** is the abbreviation to them, at a sentence's end as well:
//!   "The answer is number."
//! * **A time** has two numbers and a pause: "7:00" is "seven, zero", and
//!   "3:05" is "three, five".
//! * **A unit** is spelled and a sign left out: "5 km" is "five K M",
//!   "21 °C" is "twenty-one C", and "2 + 2 = 4" is "two plus two four".
//! * **A name with a dot** ends a sentence: "main.rs" is "main. R S".
//!
//! A model that knows that it speaks writes most of this in words itself,
//! and those stay as they are.

/// Units, as they are said of one and of more. They count after a number
/// alone.
const UNITS: [(&str, &str, &str); 13] = [
    ("°C", "degree Celsius", "degrees Celsius"),
    ("°F", "degree Fahrenheit", "degrees Fahrenheit"),
    ("°", "degree", "degrees"),
    ("km/h", "kilometre an hour", "kilometres an hour"),
    ("km", "kilometre", "kilometres"),
    ("cm", "centimetre", "centimetres"),
    ("mm", "millimetre", "millimetres"),
    ("kg", "kilogram", "kilograms"),
    ("h", "hour", "hours"),
    ("min", "minute", "minutes"),
    ("ms", "millisecond", "milliseconds"),
    ("GHz", "gigahertz", "gigahertz"),
    ("MHz", "megahertz", "megahertz"),
];

/// Signs that stand for a word.
const SIGNS: [(&str, &str); 5] = [("=", "equals"), ("×", "times"), ("÷", "divided by"), ("−", "minus"), ("≈", "about")];

/// A space without a width: it parts a word from the full stop after it, and
/// is not heard.
const PARTED: char = '\u{200b}';

/// `word` without what stands around it, and that: `("(", "7:00", ").")`.
fn parts(word: &str) -> (&str, &str, &str) {
    let edge = |c: char| !c.is_alphanumeric() && c != '°';
    let rest = word.trim_start_matches(edge);
    let bare = rest.trim_end_matches(edge);
    (&word[..word.len() - rest.len()], bare, &rest[bare.len()..])
}

/// "a.m." or "p.m.", however it is written.
fn half(word: &str) -> Option<&'static str> {
    let letters: String = word.chars().filter(|c| *c != '.').map(|c| c.to_ascii_lowercase()).collect();
    ["a.m.", "p.m."].into_iter().find(|half| half.replace('.', "") == letters)
}

/// The time of day `word` as it is said, if it is one: "7 o'clock", "3 oh 5",
/// "10 30 p.m.". Before a half of the day, its own ("7:00pm") or the word
/// `after` it, a full hour is only its number.
fn time(word: &str, after: &str) -> Option<String> {
    let figures = word.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let own = half(&word[figures.len()..]);
    if own.is_none() && figures.len() < word.len() {
        return None;
    }
    let halved = own.is_some() || half(after).is_some();
    let (hour, minute) = figures.split_once(':').or(halved.then_some((figures, "00")))?;
    let number = |digits: &str| digits.bytes().all(|b| b.is_ascii_digit()).then(|| digits.parse::<u32>().ok())?;
    if hour.len() > 2 || minute.len() != 2 {
        return None;
    }
    let said = match (number(hour)?, number(minute)?) {
        (25.., _) | (_, 60..) => return None,
        (hour, 0) if halved => format!("{hour}"),
        (0 | 24, 0) => "midnight".into(),
        (hour @ 1..=12, 0) => format!("{hour} o'clock"),
        (hour, 0) => format!("{hour} hundred"),
        (hour, minute @ 1..=9) => format!("{hour} oh {minute}"),
        (hour, minute) => format!("{hour} {minute}"),
    };
    Some(own.into_iter().fold(said, |said, half| said + " " + half))
}

/// `word` as it is said if it is a unit after a number: its own ("21°C"), or
/// the word `before` it.
fn measure(word: &str, before: &str) -> Option<String> {
    let figure = |c: char| c.is_ascii_digit() || matches!(c, '.' | ',');
    let unit = word.trim_start_matches(figure);
    let own = &word[..word.len() - unit.len()];
    let number = if own.is_empty() { before.trim_start_matches(['(', '-', '−', '~', '≈']) } else { own };
    if !number.ends_with(|c: char| c.is_ascii_digit()) || !number.chars().all(figure) {
        return None;
    }
    let (_, one, more) = UNITS.iter().find(|(written, ..)| *written == unit)?;
    let said = if number == "1" { one } else { more };
    Some(if own.is_empty() { said.to_string() } else { format!("{own} {said}") })
}

/// `name` with its dots said, if it is one: a file, an address. A number has
/// a point ("1.5GB"), an abbreviation short parts ("e.g"), and what goes on
/// with a capital is the next sentence.
fn dotted(name: &str) -> Option<String> {
    let mut parts = name.split('.');
    let first = parts.next()?;
    let long = |part: &str| part.chars().count() > 2 && part.contains(char::is_alphabetic);
    let goes_on = |part: &str| part.starts_with(|c: char| c.is_lowercase() || c.is_ascii_digit());
    if first.is_empty() || !name.split('.').any(long) || !parts.clone().all(goes_on) {
        return None;
    }
    let mut said = String::from(first);
    for part in parts {
        let point = said.ends_with(|c: char| c.is_ascii_digit()) && part.starts_with(|c: char| c.is_ascii_digit());
        said.push_str(if point { "." } else { " dot " });
        said.push_str(part);
    }
    Some(said)
}

/// `text` as the voice is to read it (see the module's documentation), its
/// words with one space between them.
pub fn aloud(text: &str) -> String {
    let figure = |word: &str| word.starts_with(|c: char| c.is_ascii_digit());
    let mut said = String::with_capacity(text.len());
    let (mut before, mut words) = ("", text.split_whitespace().peekable());
    while let Some(word) = words.next() {
        let after = words.peek().copied().unwrap_or_default();
        let (open, bare, close) = parts(word);
        if !said.is_empty() {
            said.push(' ');
        }
        if let Some((_, sign)) = SIGNS.iter().find(|(written, _)| *written == word) {
            said.push_str(sign);
        } else {
            match open.strip_suffix(['~', '≈']) {
                Some(open) if figure(bare) => said.extend([open, "about "]),
                _ => said.push_str(open),
            }
            // (An "a.m." that has its full stops is read right.)
            let half = half(bare).filter(|_| bare.len() == 2 && before.ends_with(|c: char| c.is_ascii_digit()));
            let other = half.map(String::from).or_else(|| time(bare, parts(after).1));
            match other.or_else(|| measure(bare, before)).or_else(|| dotted(bare)) {
                Some(other) => said.push_str(&other),
                None => said.push_str(bare),
            }
            if bare.eq_ignore_ascii_case("no") && close.starts_with('.') && !figure(after) {
                said.push(PARTED);
            }
            said.push_str(close);
        }
        before = word;
    }
    said
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/models/aloud/tests.rs"]
mod tests;
