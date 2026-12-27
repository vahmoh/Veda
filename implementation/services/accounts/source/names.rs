// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The names of accounts.
//!
//! * **The login name** names an account to the system: its home
//!   (`/home/<name>`), `USER` and POSIX's user database. It is 1 to
//!   `MAX_NAME` lowercase ASCII letters, digits, hyphens and underscores,
//!   starting with a letter, as POSIX's portable user names are and as
//!   Debian's `adduser` takes them, so that every program and file system
//!   takes it as it is ([`check_name`]); it is none of the system's
//!   ([`RESERVED`]); and it stays as it was made, so that nothing that names
//!   the account by it (its home, a file that records it) ever names
//!   another.
//! * **The full name** is what people see: on the lock screen, in the start
//!   menu, in Settings. It is of any script, up to `MAX_FULL_NAME`
//!   characters, without control characters, which would break the line it
//!   is shown on, nor those that reorder text (Unicode's bidirectional
//!   embeddings, overrides and isolates), which would let one name show as
//!   another. White space around it is dropped and runs of it inside made
//!   one space ([`full_name`]). No two accounts have full names that are
//!   the same but for case ([`same_full_name`]), which would make them look
//!   alike on the lock screen.
//! * **A suggestion** ([`suggest`]) of a login name for a full name, which
//!   Settings fills in as the full name is typed: its first word in ASCII
//!   letters (accents dropped: `é` is `e`), or `user` for a name in a
//!   script without them, with a number after it where that is taken.

use alloc::format;
use alloc::string::String;

use proto::accounts::{AccountError, MAX_FULL_NAME, MAX_NAME};

/// The login names no account may have: the system's accounts and groups
/// on POSIX systems, which programs ported to Veda take for them, and
/// Veda's own (the system, and the places of `/home` that are no account's
/// home, or will be the system's).
pub const RESERVED: [&str; 21] = [
    "root",
    "daemon",
    "bin",
    "sys",
    "nobody",
    "nogroup",
    "wheel",
    "sudo",
    "adm",
    "admin",
    "administrator",
    "administrators",
    "users",
    "staff",
    "system",
    "veda",
    "accounts",
    "packages",
    "linux",
    "shared",
    "guest",
];

/// What a login name suggested for a name in a script without ASCII
/// letters starts with.
const FALLBACK: &str = "user";
/// How many login names [`suggest`] tries before it gives up on finding
/// one free: more than a computer has accounts.
const MAX_TRIES: u32 = 1024;

/// Whether `name` is formed as a login name is (see the module's comment),
/// whether or not it is the system's.
pub fn well_formed(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= MAX_NAME
        && b[0].is_ascii_lowercase()
        && b.iter().all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}

/// Whether a new account may have login name `name` (whether another has
/// it is the database's to say).
pub fn check_name(name: &str) -> Result<(), AccountError> {
    if !well_formed(name) {
        Err(AccountError::InvalidName)
    } else if RESERVED.contains(&name) {
        Err(AccountError::ReservedName)
    } else {
        Ok(())
    }
}

/// `text` as an account's full name: white space around it dropped and
/// runs of it inside made one space; `InvalidFullName` for one an account
/// may not have (see the module's comment).
pub fn full_name(text: &str) -> Result<String, AccountError> {
    let mut out = String::new();
    // Unicode's white space, which takes in the line and paragraph
    // separators and the control characters that are white space.
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    let count = out.chars().count();
    if count == 0 || count > MAX_FULL_NAME || out.chars().any(forbidden) {
        return Err(AccountError::InvalidFullName);
    }
    Ok(out)
}

/// Whether a full name may not hold `c`: a control character, or one that
/// reorders the text around it.
fn forbidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Whether full names `a` and `b` are the same but for case.
pub fn same_full_name(a: &str, b: &str) -> bool {
    a.chars().flat_map(char::to_lowercase).eq(b.chars().flat_map(char::to_lowercase))
}

/// A login name for an account of full name `full_name`: one a new account
/// may have and that `taken` says no account has (see the module's
/// comment).
pub fn suggest(full_name: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = base_name(full_name);
    let mut candidate = base.clone();
    for n in 2..MAX_TRIES {
        if check_name(&candidate).is_ok() && !taken(&candidate) {
            break;
        }
        let number = format!("{n}");
        // The number takes the end of a base too long for it.
        let keep = base.len().min(MAX_NAME - number.len());
        candidate = format!("{}{number}", &base[..keep]);
    }
    candidate
}

/// The login name a full name's first word makes, in ASCII letters, digits,
/// hyphens and underscores, starting with a letter: [`FALLBACK`] if none of
/// its words makes one.
fn base_name(full_name: &str) -> String {
    for word in full_name.split_whitespace() {
        let mut ascii = String::new();
        for c in word.chars().flat_map(char::to_lowercase) {
            push_ascii(c, &mut ascii);
        }
        let from_letter = ascii.trim_start_matches(|c: char| !c.is_ascii_lowercase());
        if !from_letter.is_empty() {
            // All ASCII: any cut is between characters.
            return String::from(&from_letter[..from_letter.len().min(MAX_NAME)]);
        }
    }
    String::from(FALLBACK)
}

/// Adds lowercase `c` to `out` as a login name has it: itself where a
/// login name may have it, a Latin letter without its accents (`é` is `e`,
/// `ß` is `ss`), and nothing for the rest (punctuation, other scripts).
fn push_ascii(c: char, out: &mut String) {
    let ascii = match c {
        'a'..='z' | '0'..='9' | '-' | '_' => {
            out.push(c);
            return;
        }
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'œ' => "oe",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' => "t",
        'þ' => "th",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        _ => "",
    };
    out.push_str(ascii);
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/accounts/names/tests.rs"]
mod tests;
