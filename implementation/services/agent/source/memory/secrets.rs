// SPDX-FileCopyrightText: © 2026 Saeed Mohammadi Gahrooei
// SPDX-License-Identifier: GPL-3.0-only

//! Secrets the agent never remembers: card numbers, keys and tokens,
//! passwords and codes, identity and account numbers.
//!
//! The memory refuses whatever holds one ([`secret`]), whoever asks for it
//! to be kept (the model, or the user in Settings), and keeps the user's
//! words without them. The checks are simple and, when in doubt, refuse:
//!
//! * a **card number** is a run of 13 to 19 digits (in groups of three or
//!   more, apart by a space or a dash) that passes the Luhn check;
//! * a **key or token** starts as services' keys do (`sk-`, `ghp_`,
//!   `AKIA`...), or is a long run of letters and digits mixed as no word
//!   is;
//! * a **password or code** is a value given for a word that names one
//!   ("the PIN is 4821", "wifi password: sunflower", "code is 662301"),
//!   and an **identity or account number** likewise ("passport number:
//!   ...") or shaped as a US Social Security number.

use alloc::string::String;
use alloc::vec::Vec;

/// What [`secret`] found, as the user is told it.
pub const CARD: &str = "a card number";
pub const KEY: &str = "a key or token";
pub const PASSWORD: &str = "a password or code";
pub const IDENTITY: &str = "an identity or account number";

/// How services' keys and tokens start.
const KEY_PREFIXES: &[&str] = &[
    "sk-",
    "sk_",
    "rk_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "xoxs-",
    "xapp-",
    "hf_",
    "npm_",
    "pypi-",
    "shpat_",
    "AIza",
    "AKIA",
    "ASIA",
];

/// Words after which a value is given ("is", ":").
const GIVEN: &[&str] = &["is", "was", "are", ":", "="];

/// Words that may begin a short phrase between a secret's name and its
/// value ("the password *for the home wifi* is ...").
const LINKS: &[&str] = &["for", "to", "of", "on", "at", "in"];

/// What follows "is" without being a value ("the password is *in* the
/// drawer", "is *the same*").
const NOT_VALUES: &[&str] = &[
    "the",
    "a",
    "an",
    "my",
    "their",
    "his",
    "her",
    "our",
    "your",
    "its",
    "same",
    "different",
    "changed",
    "expired",
    "expiring",
    "saved",
    "stored",
    "kept",
    "written",
    "in",
    "on",
    "at",
    "under",
    "inside",
    "not",
    "never",
    "always",
    "too",
    "very",
    "weak",
    "strong",
    "long",
    "short",
    "secure",
    "safe",
    "set",
    "reset",
    "required",
    "needed",
    "wrong",
    "lost",
    "forgotten",
    "shared",
    "managed",
    "locked",
    "unknown",
    "missing",
    "new",
    "old",
    "easy",
    "hard",
];

/// Words before "code" that make it no secret ("zip code", "flight code").
const PLAIN_CODES: &[&str] = &[
    "zip",
    "post",
    "postal",
    "area",
    "country",
    "dialling",
    "dialing",
    "sort",
    "dress",
    "promo",
    "promotional",
    "discount",
    "coupon",
    "voucher",
    "referral",
    "error",
    "status",
    "product",
    "colour",
    "color",
    "flight",
    "booking",
    "confirmation",
    "reference",
    "tracking",
    "source",
    "airport",
    "language",
    "currency",
    "tax",
    "qr",
    "bar",
    "morse",
];

/// Words before "key" that make it a secret one ("API key", "wifi key").
const SECRET_KEYS: &[&str] = &[
    "api",
    "secret",
    "private",
    "access",
    "recovery",
    "licence",
    "license",
    "product",
    "encryption",
    "ssh",
    "wifi",
    "wi-fi",
    "wpa",
    "wpa2",
    "network",
    "security",
    "activation",
    "bitlocker",
    "gpg",
    "pgp",
    "signing",
    "master",
];

/// Words before "number" that make it an identity or account number.
const SECRET_NUMBERS: &[&str] = &[
    "passport",
    "insurance",
    "security",
    "tax",
    "licence",
    "license",
    "id",
    "identity",
    "account",
    "routing",
    "card",
    "credit",
    "debit",
    "medicare",
    "medicaid",
    "nhs",
    "health",
    "social",
    "national",
    "personal",
    "citizen",
    "pps",
];

/// The kind of secret `text` holds, if it holds one.
pub fn secret(text: &str) -> Option<&'static str> {
    if card_number(text) {
        return Some(CARD);
    }
    if text.contains("-----BEGIN") {
        return Some(KEY);
    }
    let tokens = tokens(text);
    if tokens.iter().any(|t| key_like(t)) {
        return Some(KEY);
    }
    if tokens.iter().any(|t| ssn_shaped(t)) {
        return Some(IDENTITY);
    }
    given_value(&tokens)
}

/// The text's words and signs, each without the punctuation around it;
/// ":" and "=" stand alone ("password=x" is three).
fn tokens(text: &str) -> Vec<&str> {
    fn push<'a>(out: &mut Vec<&'a str>, t: &'a str) {
        let t = t.trim_matches(|c: char| {
            matches!(c, '"' | '\'' | '`' | ',' | ';' | '.' | '!' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>')
                || matches!(c, '\u{201c}' | '\u{201d}' | '\u{2018}' | '\u{2019}')
        });
        if !t.is_empty() {
            out.push(t);
        }
    }
    let mut out = Vec::new();
    for piece in text.split_whitespace() {
        let mut rest = piece;
        while let Some(i) = rest.find([':', '=']) {
            push(&mut out, &rest[..i]);
            out.push(&rest[i..i + 1]);
            rest = &rest[i + 1..];
        }
        push(&mut out, rest);
    }
    out
}

/// Whether some run of digit groups in `text` is a card number.
fn card_number(text: &str) -> bool {
    let mut run: Vec<Vec<u8>> = Vec::new();
    let mut group: Vec<u8> = Vec::new();
    let mut apart = false;
    for c in text.chars().chain(Some('\n')) {
        if c.is_ascii_digit() {
            group.push(c as u8 - b'0');
            apart = false;
        } else if (c == ' ' || c == '-') && !group.is_empty() && !apart {
            run.push(core::mem::take(&mut group));
            apart = true;
        } else {
            if !group.is_empty() {
                run.push(core::mem::take(&mut group));
            }
            if holds_card(&run) {
                return true;
            }
            run.clear();
            apart = false;
        }
    }
    false
}

/// Whether consecutive groups of `run` make 13 to 19 digits that pass the
/// Luhn check. Among several groups, one of fewer than three digits (as in
/// a date) ends them.
fn holds_card(run: &[Vec<u8>]) -> bool {
    for start in 0..run.len() {
        let mut digits: Vec<u8> = Vec::new();
        for group in &run[start..] {
            if group.len() < 3 && run.len() > 1 {
                break;
            }
            digits.extend_from_slice(group);
            if digits.len() > 19 {
                break;
            }
            if digits.len() >= 13 && luhn(&digits) {
                return true;
            }
        }
    }
    false
}

/// The Luhn check of card numbers.
fn luhn(digits: &[u8]) -> bool {
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            let d = u32::from(d) * if i % 2 == 1 { 2 } else { 1 };
            if d > 9 { d - 9 } else { d }
        })
        .sum();
    sum.is_multiple_of(10)
}

/// Whether a token is shaped as a key or token: a known start, or a long
/// run of letters and digits mixed as no word is.
fn key_like(t: &str) -> bool {
    let plain = t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'+'));
    if t.len() >= 16 && plain && KEY_PREFIXES.iter().any(|p| t.starts_with(p)) {
        return true;
    }
    if t.starts_with("eyJ") && t.len() > 30 && t.matches('.').count() == 2 {
        return true;
    }
    if t.len() < 20 || !plain {
        return false;
    }
    let digits = t.bytes().filter(u8::is_ascii_digit).count();
    let upper = t.bytes().any(|b| b.is_ascii_uppercase());
    let lower = t.bytes().any(|b| b.is_ascii_lowercase());
    digits > 0 && (upper || lower) && ((upper && lower) || digits * 4 >= t.len())
}

/// Whether a token is shaped as a US Social Security number (123-45-6789).
fn ssn_shaped(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() == 11 && b.iter().enumerate().all(|(i, c)| if i == 3 || i == 6 { *c == b'-' } else { c.is_ascii_digit() })
}

/// A secret given as a value for a word that names one ("the PIN is
/// 4821"): what kind.
fn given_value(tokens: &[&str]) -> Option<&'static str> {
    let words: Vec<String> = tokens.iter().map(|t| t.to_lowercase()).collect();
    for i in 0..words.len() {
        let before = if i > 0 { words[i - 1].as_str() } else { "" };
        let Some((kind, digits)) = names_secret(&words[i], before) else { continue };
        let Some(v) = value_at(&words, i + 1) else { continue };
        let given = if digits {
            words[v..].iter().take(3).map(|w| w.bytes().filter(u8::is_ascii_digit).count()).sum::<usize>() >= 3
        } else {
            !NOT_VALUES.contains(&words[v].as_str())
        };
        if given {
            return Some(kind);
        }
    }
    None
}

/// Whether `word` (after `before`) names a secret: of what kind, and
/// whether its value has digits (a PIN) or may be anything (a password).
fn names_secret(word: &str, before: &str) -> Option<(&'static str, bool)> {
    match word {
        "password" | "passwd" | "passcode" | "passphrase" | "pwd" => Some((PASSWORD, false)),
        "pin" | "cvv" | "cvc" | "cvv2" | "otp" => Some((PASSWORD, true)),
        "code" if !PLAIN_CODES.contains(&before) => Some((PASSWORD, true)),
        "phrase" if matches!(before, "seed" | "recovery" | "secret" | "mnemonic") => Some((PASSWORD, false)),
        "key" if SECRET_KEYS.contains(&before) => Some((KEY, false)),
        "token" => Some((KEY, false)),
        "secret" if matches!(before, "client" | "api" | "app" | "shared") => Some((KEY, false)),
        "ssn" | "iban" => Some((IDENTITY, true)),
        "number" | "no" | "num" if SECRET_NUMBERS.contains(&before) => Some((IDENTITY, true)),
        _ => None,
    }
}

/// Where the value given after a secret's name starts: right after "is",
/// ":" or the like, which may come after a short phrase ("for the home
/// wifi"). None if no value is given.
fn value_at(words: &[String], at: usize) -> Option<usize> {
    let is_given = |k: usize| GIVEN.contains(&words[k].as_str());
    let mut k = at;
    if k < words.len() && LINKS.contains(&words[k].as_str()) {
        k = (k + 1..words.len().min(k + 7)).find(|&k| is_given(k))?;
    }
    if k >= words.len() || !is_given(k) {
        return None;
    }
    // "is:" gives the value after both.
    (k + 1..words.len()).find(|&k| !is_given(k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_secrets() {
        for (text, kind) in [
            ("Card 4111 1111 1111 1111", CARD),
            ("Card 4111-1111-1111-1111 12/27", CARD),
            ("My password is hunter2", PASSWORD),
            ("wifi passcode: sunflower", PASSWORD),
            ("password=hunter2", PASSWORD),
            ("The password for the home wifi is Tr0ub4dor", PASSWORD),
            ("the PIN is 4821", PASSWORD),
            ("code is 662301", PASSWORD),
            ("The alarm code is 4 8 2 1", PASSWORD),
            ("Their seed phrase is apple banana cherry", PASSWORD),
            ("key sk-live-AbC123dEf456GhI789", KEY),
            ("token ghp_16C7e42F292c6912E7710c838347Ae178B4a", KEY),
            ("AKIAIOSFODNN7EXAMPLE", KEY),
            ("The API key is 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b", KEY),
            ("Their wifi key is sunflower", KEY),
            ("SSN 078-05-1120", IDENTITY),
            ("Passport number: 123456789", IDENTITY),
        ] {
            assert_eq!(secret(text), Some(kind), "{text}");
        }
    }

    #[test]
    fn leaves_ordinary_facts() {
        for text in [
            "",
            "Likes password managers",
            "Their password manager is 1Password",
            "Their password is in their notebook",
            "Lives at 221B Baker Street",
            "Their phone number is 07700 900123",
            "Born in 1990",
            "Order number 4111",
            "Postcode is SW1A 1AA",
            "Their zip code is 90210",
            "Their flight code is BA0287",
            "Prefers the 1234 Main Street office",
            "The house key is under the mat",
            "Their blog is alexsmith2.blogspot.com/2019/05/first-post",
            "Keeps tax papers in /home/alex/Documents/Tax2024",
            "Meeting at 10:30 on 2026-12-14",
            "On holiday 2026-12-14 to 2026-12-28",
            "Their card ends in 1111",
            "Works as a software engineer at Acme",
        ] {
            assert_eq!(secret(text), None, "{text}");
        }
    }
}
