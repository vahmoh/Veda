// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Include terms give way to the files they name, whose contents the caller supplies.

use core::ops::Range;

use crate::foundation::error::{Error, Result};
use crate::foundation::slice::{length_through, relocate};
use crate::foundation::writer::Writer;
use crate::language::document::diagnostic::{Diagnostic, Problem};

const DEEPEST: usize = 64;
const INCLUDE: &[u8] = b"Include";

#[derive(Clone, Copy, Debug)]
struct Scanner<'text> {
    text: &'text [u8],
    position: usize,
}

#[derive(Clone, Debug)]
struct Inclusion {
    start: usize,
    path: Range<usize>,
    end: usize,
}

const fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn length_of_text(text: &[u8]) -> usize {
    let mut is_escaped = false;
    let end = text.iter().position(|byte| {
        let is_end = *byte == b'"' && !is_escaped;
        is_escaped = *byte == b'\\' && !is_escaped;
        is_end
    });
    end.map_or(text.len(), |end| end.saturating_add(1))
}

impl<'text> Scanner<'text> {
    fn next(&mut self) -> Option<&'text [u8]> {
        loop {
            let rest = self.text.get(self.position..)?;
            let (length, is_token) = match rest {
                [] => return None,
                [b'/', b'/', ..] => (length_through(rest, b"\n").unwrap_or(rest.len()), false),
                [b'/', b'*', comment @ ..] => {
                    let length = length_through(comment, b"*/").unwrap_or(comment.len());
                    (length.saturating_add(2), false)
                }
                [b'"', text @ ..] => (length_of_text(text).saturating_add(1), true),
                [first, ..] if is_word(*first) => {
                    let end = rest.iter().position(|byte| !is_word(*byte));
                    (end.unwrap_or(rest.len()), true)
                }
                [first, ..] => (1, !first.is_ascii_whitespace()),
            };
            self.position = self.position.saturating_add(length);
            if is_token {
                return rest.get(..length);
            }
        }
    }
}

fn next_inclusion(text: &[u8]) -> Option<Inclusion> {
    let mut scanner = Scanner { text, position: 0 };
    while let Some(token) = scanner.next() {
        if !token.eq_ignore_ascii_case(INCLUDE) {
            continue;
        }
        let start = scanner.position.saturating_sub(token.len());
        let mut following = scanner;
        if following.next() == Some(b"(")
            && let Some([b'"', path @ .., b'"']) = following.next()
        {
            let end = following.position.saturating_sub(1);
            let path = end.saturating_sub(path.len())..end;
            if following.next() == Some(b")") {
                return Some(Inclusion {
                    start,
                    path,
                    end: following.position,
                });
            }
        }
    }
    None
}

pub fn include<'memory>(
    source: &str,
    memory: &'memory mut [u8],
    mut load: impl FnMut(&str, &mut Writer<'_>) -> Result<()>,
) -> Result<&'memory str, Diagnostic> {
    let invalid = |position| move |_| Diagnostic::caused_by(Error::InvalidText, position);
    let capacity = memory.len();
    let mut written = 0_usize;
    let mut pending = capacity.saturating_sub(source.len());
    let mut ends = [0_usize; DEEPEST];
    let mut depth = 0_usize;
    Writer::new(memory.get_mut(pending..).unwrap_or_default())
        .append(source.as_bytes())
        .map_err(|error| Diagnostic::caused_by(error, 0))?;
    while let Some(inclusion) = next_inclusion(memory.get(pending..).unwrap_or_default()) {
        let [start, first, last, end] = [
            inclusion.start,
            inclusion.path.start,
            inclusion.path.end,
            inclusion.end,
        ]
        .map(|position| position.saturating_add(pending));
        relocate(memory, pending..start, written);
        written = written.saturating_add(inclusion.start);
        while let Some(outer) = depth.checked_sub(1)
            && ends.get(outer).is_some_and(|end| *end <= start)
        {
            depth = outer;
        }
        let place = ends.get_mut(depth).ok_or(Diagnostic {
            position: written,
            problem: Problem::NestedTooDeeply,
        })?;
        let (free, rest) = memory.split_at_mut_checked(start).unwrap_or_default();
        let path = first.saturating_sub(start)..last.saturating_sub(start);
        let path = str::from_utf8(rest.get(path).unwrap_or_default()).map_err(invalid(written))?;
        let mut writer = Writer::new(free.get_mut(written..).unwrap_or_default());
        load(path, &mut writer).map_err(|error| Diagnostic::caused_by(error, written))?;
        str::from_utf8(writer.written()).map_err(invalid(written))?;
        let length = writer.position();
        let separator = end.saturating_sub(1);
        *place = separator;
        depth = depth.saturating_add(1);
        pending = separator.saturating_sub(length);
        relocate(memory, written..written.saturating_add(length), pending);
        if let Some(separator) = memory.get_mut(separator) {
            *separator = b'\n';
        }
    }
    relocate(memory, pending..capacity, written);
    let length = written.saturating_add(capacity.saturating_sub(pending));
    str::from_utf8(memory.get(..length).unwrap_or_default()).map_err(invalid(0))
}
