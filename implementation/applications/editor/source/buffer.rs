// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! [`Buffer`]: text stored as a vector of lines.

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use unicode_segmentation::GraphemeCursor;
use unicode_width::UnicodeWidthChar;

/// A position in a buffer: a line index and a byte offset into that line.
/// Valid positions are always on a character boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    pub const fn new(line: usize, col: usize) -> Pos {
        Pos { line, col }
    }
}

/// What ends a line in a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            LineEnding::Lf => "LF",
            LineEnding::CrLf => "CRLF",
        }
    }
}

/// Character classes for word-wise movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Punct,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' || c.width() == Some(0) {
        // Characters of no width are the accents and joiners of the letters before them.
        Class::Word
    } else {
        Class::Punct
    }
}

/// Returns the two positions in ascending order.
pub(crate) fn ordered(a: Pos, b: Pos) -> (Pos, Pos) {
    if a <= b { (a, b) } else { (b, a) }
}

/// The position after `text` if it were inserted at `at`.
pub(crate) fn end_of(at: Pos, text: &str) -> Pos {
    match text.rfind('\n') {
        None => Pos::new(at.line, at.col + text.len()),
        Some(i) => Pos::new(at.line + text.matches('\n').count(), text.len() - i - 1),
    }
}

/// Byte offset of the first match of `needle` in `hay` at or after `start`.
/// With `case_sensitive == false`, ASCII letters match regardless of case.
fn find_in(hay: &str, needle: &str, start: usize, case_sensitive: bool) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    if n.is_empty() || n.len() > h.len() {
        return None;
    }
    // Needles are valid UTF-8, so they cannot match starting at a
    // continuation byte: every match starts on a character boundary.
    (start..=h.len() - n.len()).find(|&i| {
        let w = &h[i..i + n.len()];
        if case_sensitive { w == n } else { w.eq_ignore_ascii_case(n) }
    })
}

/// Text as a list of lines (without terminators). Never empty: an empty
/// buffer has one empty line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Buffer {
    lines: Vec<String>,
    /// What ends each line in the file, the last as if one came after it:
    /// a text may end its lines in both ways.
    endings: Vec<LineEnding>,
    /// What ends most lines of the text as it was read.
    pub line_ending: LineEnding,
}

impl Default for Buffer {
    fn default() -> Self {
        Buffer::new()
    }
}

impl Buffer {
    pub fn new() -> Buffer {
        Buffer { lines: vec![String::new()], endings: vec![LineEnding::Lf], line_ending: LineEnding::Lf }
    }

    /// Splits text into lines, so that [`Buffer::text`] is the same text
    /// again, whatever it was: each line keeps its own ending. A `\r` with
    /// no `\n` after it ends no line, and is a character like others.
    pub fn from_text(text: &str) -> Buffer {
        let breaks = text.matches('\n').count();
        let crlf = text.matches("\r\n").count();
        let line_ending = if 2 * crlf > breaks { LineEnding::CrLf } else { LineEnding::Lf };
        let (mut lines, mut endings) = (Vec::with_capacity(breaks + 1), Vec::with_capacity(breaks + 1));
        let mut rest = text;
        while let Some((line, after)) = rest.split_once('\n') {
            let without = line.strip_suffix('\r');
            endings.push(if without.is_some() { LineEnding::CrLf } else { LineEnding::Lf });
            lines.push(String::from(without.unwrap_or(line)));
            rest = after;
        }
        endings.push(line_ending);
        lines.push(String::from(rest));
        Buffer { lines, endings, line_ending }
    }

    /// The whole text, each line with its ending.
    pub fn text(&self) -> String {
        let mut text = String::with_capacity(self.len() + self.lines.len());
        for (i, line) in self.lines.iter().enumerate() {
            if let Some(before) = i.checked_sub(1) {
                text.push_str(self.endings[before].as_str());
            }
            text.push_str(line);
        }
        text
    }

    /// What ends the lines that end between two positions, `a` the first.
    pub(crate) fn endings(&self, a: Pos, b: Pos) -> &[LineEnding] {
        &self.endings[a.line..b.line]
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Line `i` (panics if out of range).
    pub fn line(&self, i: usize) -> &str {
        &self.lines[i]
    }

    pub fn lines(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().map(|l| l.as_str())
    }

    /// Size in bytes, counting each line break as one byte.
    pub fn len(&self) -> usize {
        self.lines.iter().map(|l| l.len()).sum::<usize>() + self.lines.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].is_empty()
    }

    pub fn end(&self) -> Pos {
        self.line_end(self.lines.len() - 1)
    }

    pub fn line_end(&self, line: usize) -> Pos {
        Pos::new(line, self.lines[line].len())
    }

    /// The nearest valid position at or before `p`.
    pub fn clamp(&self, p: Pos) -> Pos {
        if p.line >= self.lines.len() {
            return self.end();
        }
        let s = &self.lines[p.line];
        let mut col = p.col.min(s.len());
        while !s.is_char_boundary(col) {
            col -= 1;
        }
        Pos::new(p.line, col)
    }

    /// The character after `p`: `'\n'` at the end of a line, `None` at the
    /// end of the buffer.
    pub fn char_after(&self, p: Pos) -> Option<char> {
        let s = &self.lines[p.line];
        if p.col < s.len() {
            s[p.col..].chars().next()
        } else if p.line + 1 < self.lines.len() {
            Some('\n')
        } else {
            None
        }
    }

    /// The character before `p`: `'\n'` at the start of a line, `None` at
    /// the start of the buffer.
    pub fn char_before(&self, p: Pos) -> Option<char> {
        if p.col > 0 {
            self.lines[p.line][..p.col].chars().next_back()
        } else if p.line > 0 {
            Some('\n')
        } else {
            None
        }
    }

    /// One character back, a grapheme cluster (a letter with its accents, an emoji with its
    /// modifiers); to the end of the previous line at a line start.
    pub fn prev(&self, p: Pos) -> Pos {
        if p.col > 0 {
            let s = &self.lines[p.line];
            let col = GraphemeCursor::new(p.col, s.len(), true).prev_boundary(s, 0).ok().flatten().unwrap_or(0);
            Pos::new(p.line, col)
        } else if p.line > 0 {
            self.line_end(p.line - 1)
        } else {
            p
        }
    }

    /// One character forward, a grapheme cluster; to the start of the next line at a line end.
    pub fn next(&self, p: Pos) -> Pos {
        let s = &self.lines[p.line];
        if p.col < s.len() {
            let col = GraphemeCursor::new(p.col, s.len(), true).next_boundary(s, 0).ok().flatten().unwrap_or(s.len());
            Pos::new(p.line, col)
        } else if p.line + 1 < self.lines.len() {
            Pos::new(p.line + 1, 0)
        } else {
            p
        }
    }

    /// The start of the word before `p`, skipping whitespace (Ctrl+Left).
    pub fn word_left(&self, mut p: Pos) -> Pos {
        while self.char_before(p).is_some_and(|c| class(c) == Class::Space) {
            p = self.prev(p);
        }
        if let Some(k) = self.char_before(p).map(class) {
            while self.char_before(p).is_some_and(|c| class(c) == k) {
                p = self.prev(p);
            }
        }
        p
    }

    /// The end of the word after `p`, skipping whitespace (Ctrl+Right).
    pub fn word_right(&self, mut p: Pos) -> Pos {
        while self.char_after(p).is_some_and(|c| class(c) == Class::Space) {
            p = self.next(p);
        }
        if let Some(k) = self.char_after(p).map(class) {
            while self.char_after(p).is_some_and(|c| class(c) == k) {
                p = self.next(p);
            }
        }
        p
    }

    /// The run of same-class characters around `p` within its line (what a
    /// double click selects). Prefers the character after `p`.
    pub fn word_at(&self, p: Pos) -> (Pos, Pos) {
        let p = self.clamp(p);
        let s = &self.lines[p.line];
        let after = s[p.col..].chars().next().map(class);
        let before = s[..p.col].chars().next_back().map(class);
        // Clicking just after a word selects that word rather than the space.
        let k = match (before, after) {
            (Some(Class::Word), Some(Class::Space) | None) => Class::Word,
            (_, Some(k)) => k,
            (Some(k), None) => k,
            (None, None) => return (p, p),
        };
        let mut a = p.col;
        while let Some(c) = s[..a].chars().next_back().filter(|&c| class(c) == k) {
            a -= c.len_utf8();
        }
        let mut b = p.col;
        while let Some(c) = s[b..].chars().next().filter(|&c| class(c) == k) {
            b += c.len_utf8();
        }
        (Pos::new(p.line, a), Pos::new(p.line, b))
    }

    /// Inserts `text`, whose lines end with `\n`, at `at`; returns the
    /// position after it. All of it is there then, a `\r` too:
    /// [`Buffer::delete`] from `at` to that position takes away just `text`.
    /// Its lines end in the file as the line it goes into does.
    pub fn insert(&mut self, at: Pos, text: &str) -> Pos {
        self.insert_ended(at, text, &[])
    }

    /// The same, but for the first lines that end in `text`, which end in
    /// the file as `endings` says.
    pub(crate) fn insert_ended(&mut self, at: Pos, text: &str, endings: &[LineEnding]) -> Pos {
        let at = self.clamp(at);
        let mut parts = text.split('\n');
        let first = parts.next().unwrap_or("");
        let mut rest: Vec<String> = parts.map(|s| s.to_string()).collect();
        let line = &mut self.lines[at.line];
        if rest.is_empty() {
            line.insert_str(at.col, first);
            return Pos::new(at.line, at.col + first.len());
        }
        let tail = line.split_off(at.col);
        line.push_str(first);
        let n = rest.len();
        let end_col = rest[n - 1].len();
        rest[n - 1].push_str(&tail);
        self.lines.splice(at.line + 1..at.line + 1, rest);
        // The last of the lines ends as the one that was split did.
        let same = self.endings[at.line];
        self.endings.splice(at.line..at.line, (0..n).map(|i| endings.get(i).copied().unwrap_or(same)));
        Pos::new(at.line + n, end_col)
    }

    /// The text between two positions (in either order), with `\n` breaks.
    pub fn slice(&self, a: Pos, b: Pos) -> String {
        let (a, b) = ordered(self.clamp(a), self.clamp(b));
        if a.line == b.line {
            return self.lines[a.line][a.col..b.col].to_string();
        }
        let mut s = String::from(&self.lines[a.line][a.col..]);
        for l in &self.lines[a.line + 1..b.line] {
            s.push('\n');
            s.push_str(l);
        }
        s.push('\n');
        s.push_str(&self.lines[b.line][..b.col]);
        s
    }

    /// Removes the text between two positions (in either order); returns it.
    pub fn delete(&mut self, a: Pos, b: Pos) -> String {
        let (a, b) = ordered(self.clamp(a), self.clamp(b));
        let removed = self.slice(a, b);
        if a.line == b.line {
            self.lines[a.line].replace_range(a.col..b.col, "");
        } else {
            let tail = self.lines[b.line][b.col..].to_string();
            self.lines[a.line].truncate(a.col);
            self.lines[a.line].push_str(&tail);
            self.lines.drain(a.line + 1..=b.line);
            self.endings.drain(a.line..b.line);
        }
        removed
    }

    /// The next match of `needle` (which must not contain a line break) at
    /// or after `from`, wrapping around the end of the buffer.
    pub fn find(&self, needle: &str, from: Pos, case_sensitive: bool) -> Option<(Pos, Pos)> {
        if needle.is_empty() || needle.contains('\n') {
            return None;
        }
        let from = self.clamp(from);
        let n = self.lines.len();
        for i in 0..=n {
            let line = (from.line + i) % n;
            let start = if i == 0 { from.col } else { 0 };
            if let Some(c) = find_in(&self.lines[line], needle, start, case_sensitive) {
                // On the wrapped-around pass, only matches before `from` are new.
                if i == n && c >= from.col {
                    return None;
                }
                return Some((Pos::new(line, c), Pos::new(line, c + needle.len())));
            }
        }
        None
    }

    /// The last match of `needle` starting before `from`, wrapping around the
    /// start of the buffer.
    pub fn find_back(&self, needle: &str, from: Pos, case_sensitive: bool) -> Option<(Pos, Pos)> {
        if needle.is_empty() || needle.contains('\n') {
            return None;
        }
        let from = self.clamp(from);
        let n = self.lines.len();
        let last_in = |line: usize, limit: usize| {
            let mut found = None;
            let mut start = 0;
            while let Some(c) = find_in(&self.lines[line], needle, start, case_sensitive) {
                if c >= limit {
                    break;
                }
                found = Some(c);
                start = c + 1;
            }
            found
        };
        for i in 0..=n {
            let line = (from.line + n - i % n) % n;
            let limit = if i == 0 { from.col } else { usize::MAX };
            let limit = if i == n { usize::MAX } else { limit };
            if let Some(c) = last_in(line, limit) {
                if i == n && c < from.col {
                    return None;
                }
                return Some((Pos::new(line, c), Pos::new(line, c + needle.len())));
            }
        }
        None
    }

    /// All non-overlapping matches, up to `limit`.
    pub fn find_all(&self, needle: &str, case_sensitive: bool, limit: usize) -> Vec<(Pos, Pos)> {
        let mut out = Vec::new();
        if needle.is_empty() || needle.contains('\n') {
            return out;
        }
        for (i, line) in self.lines.iter().enumerate() {
            let mut start = 0;
            while let Some(c) = find_in(line, needle, start, case_sensitive) {
                if out.len() >= limit {
                    return out;
                }
                out.push((Pos::new(i, c), Pos::new(i, c + needle.len())));
                start = c + needle.len();
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/applications/editor/buffer/tests.rs"]
mod tests;
