// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The browser's files: lines, a record each, its fields apart by tabs. A
//! field's backslashes, tabs and line ends are written `\\`, `\t`, `\n`
//! and `\r`, so that any text fits in one.

use alloc::string::String;
use alloc::vec::Vec;

/// `field` as a file has it.
pub fn escape(field: &str) -> String {
    let mut out = String::with_capacity(field.len());
    for c in field.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

/// What a file's `field` says; an escape it does not know stands for
/// itself.
pub fn unescape(field: &str) -> String {
    let mut out = String::with_capacity(field.len());
    let mut chars = field.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// `text`, or its first `most` bytes or so (whole characters) and an
/// ellipsis if it is longer: what is shown of a text that may be of any
/// length.
pub fn clip(text: &str, most: usize) -> String {
    if text.len() <= most {
        return String::from(text);
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::from(&text[..end]);
    out.push('\u{2026}');
    out
}

/// The longest line of a file of the browser's, in bytes: a page may make
/// its address or title as long as it likes, and its record is not
/// written then.
pub const MAX_LINE: usize = 16 << 10;
/// The most a file of the browser's holds, in bytes: what does not fit is
/// not written. Well below what is read back (`store`'s 16 MiB), so that
/// what pages put in the history, the bookmarks and the tabs to open again
/// never makes a file too large to read back, which would be lost whole.
pub const MAX_WRITTEN: usize = 8 << 20;

/// Adds the record of `fields` to a file's text, `out`, on a line of its
/// own: if it is not too long ([`MAX_LINE`]) and there is room for it
/// ([`MAX_WRITTEN`]).
pub fn push_record(out: &mut String, fields: &[&str]) {
    let line = line(fields);
    if line.len() < MAX_LINE && out.len() + line.len() < MAX_WRITTEN {
        out.push_str(&line);
        out.push('\n');
    }
}

/// A record's line (without its line end), from its fields.
pub fn line(fields: &[&str]) -> String {
    let fields: Vec<String> = fields.iter().map(|f| escape(f)).collect();
    fields.join("\t")
}

/// A line's fields.
pub fn fields(line: &str) -> Vec<String> {
    line.split('\t').map(unescape).collect()
}

/// The records of a file's text: its lines' fields, without empty lines.
pub fn records(text: &str) -> impl Iterator<Item = Vec<String>> + '_ {
    text.lines().filter(|l| !l.trim().is_empty()).map(fields)
}

/// The day `unix` (seconds since 1970, UTC) is in, as people write it
/// (`12 December 2026`): for saying what the computer's clock says.
pub fn date(unix: u64) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    // The civil calendar's day from a count of days, in years that begin
    // in March, each leap day at a year's end (Howard Hinnant's
    // `civil_from_days`).
    let z = (unix / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 { month_from_march + 3 } else { month_from_march - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    alloc::format!("{day} {} {year}", MONTHS[(month - 1) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_text_is_one_field() {
        for s in ["", "plain", "a\tb", "two\nlines\r\n", "back\\slash", "\\t", "end\\"] {
            assert_eq!(unescape(&escape(s)), s);
            assert!(!escape(s).contains(['\t', '\n', '\r']));
        }
        let l = line(&["a\tb", "c", ""]);
        assert_eq!(fields(&l), ["a\tb", "c", ""]);
        // A stray backslash stands for itself.
        assert_eq!(unescape("a\\qb\\"), "aqb\\");
        let text = "x\ty\n\n  \nz\n";
        assert_eq!(records(text).count(), 2);
    }

    #[test]
    fn long_texts_are_clipped_at_whole_characters() {
        assert_eq!(clip("short", 10), "short");
        assert_eq!(clip("exactly", 7), "exactly");
        assert_eq!(clip("a longer text", 8), "a longer\u{2026}");
        // No character is cut in two.
        assert_eq!(clip("añb", 2), "a\u{2026}");
        assert_eq!(clip("日本語", 4), "日\u{2026}");
        assert_eq!(clip("日本語", 0), "\u{2026}");
        assert_eq!(clip("", 0), "");
    }
    #[test]
    fn a_day_is_written_as_people_write_it() {
        assert_eq!(date(0), "1 January 1970");
        assert_eq!(date(951_782_400), "29 February 2000");
        assert_eq!(date(1_797_033_600 + 86_399), "12 December 2026");
        assert_eq!(date(4_102_444_800), "1 January 2100");
    }
}
