// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The script at the head of the installer: what it says of the file, and
//! where its archive starts.
//!
//! The script is makeself's, as NVIDIA changed it. It sets its variables
//! one to a line at its very start (`skip=1015` is its second line), and
//! unpacks with `tail -n +$skip $0 | zstd -d | tar xvf -`: the archive is
//! what follows the first `skip - 1` line feeds of the file. Nothing of the
//! script is run or expanded here: a value is taken only where a shell
//! would read it as the text that is written.

use std::boxed::Box;
use std::io::{self, Read};
use std::string::String;
use std::vec;

use super::{Error, Header, limits};

/// The installer's file, read in order through one buffer of
/// [`limits::HEAD`] bytes: first the script, a line at a time, then the
/// archive, by the decoder.
pub(super) struct Source<R> {
    file: R,
    buffer: Box<[u8]>,
    /// Where in `buffer` the bytes read and not yet taken start and end.
    start: usize,
    end: usize,
    /// How reading the file failed, where it did.
    failure: Option<io::ErrorKind>,
    /// Whether more was asked of the file than it holds.
    starved: bool,
}

impl<R: Read> Source<R> {
    fn new(file: R) -> Source<R> {
        Source {
            file,
            buffer: vec![0; limits::HEAD].into_boxed_slice(),
            start: 0,
            end: 0,
            failure: None,
            starved: false,
        }
    }

    /// Reads once from the file into the free end of the buffer: the bytes
    /// read, none at the end of the file or where the buffer is full.
    fn fill(&mut self) -> Result<usize, Error> {
        let free = self.buffer.get_mut(self.end..).unwrap_or_default();
        if free.is_empty() {
            return Ok(0);
        }
        loop {
            match self.file.read(free) {
                Ok(count) => {
                    // A reader that claims more than it was given room for
                    // is held to the room.
                    let count = count.min(free.len());
                    self.end += count;
                    return Ok(count);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => {
                    self.failure = Some(error.kind());
                    return Err(Error::Read(error.kind()));
                }
            }
        }
    }

    /// The first bytes of the file, as many as the buffer holds: read until
    /// it is full or the file ends, so that the script's first lines are
    /// seen together however the file arrives.
    fn head(&mut self) -> Result<&[u8], Error> {
        while self.fill()? > 0 {}
        Ok(self.buffer.get(self.start..self.end).unwrap_or_default())
    }

    /// The bytes read and not yet taken, after reading more where there are
    /// none: empty only at the end of the file.
    pub fn buffered(&mut self) -> Result<&[u8], Error> {
        if self.start >= self.end {
            self.start = 0;
            self.end = 0;
            self.fill()?;
        }
        Ok(self.buffer.get(self.start..self.end).unwrap_or_default())
    }

    /// Takes `count` of the buffered bytes out of the buffer.
    pub fn consume(&mut self, count: usize) {
        self.start = self.start.saturating_add(count).min(self.end);
    }

    /// How reading the file failed, where it did.
    pub fn failure(&self) -> Option<io::ErrorKind> {
        self.failure
    }

    /// Whether more was asked of the file than it holds: what tells a file
    /// cut short from one that is damaged.
    pub fn starved(&self) -> bool {
        self.starved
    }
}

/// The file as the decoder reads it.
impl<R: Read> Read for Source<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let buffered = self.buffered()?;
        let count = buffered.len().min(out.len());
        if let (Some(from), Some(to)) = (buffered.get(..count), out.get_mut(..count)) {
            to.copy_from_slice(from);
        }
        self.starved |= count == 0;
        self.consume(count);
        Ok(count)
    }
}

/// Reads the script at the head of `file`, and the file up to the line its
/// archive starts on: what the script says, and the file from the archive's
/// first byte.
pub(super) fn open<R: Read>(file: R) -> Result<(Header, Source<R>), Error> {
    let mut source = Source::new(file);
    let header = Header::read(source.head()?)?;
    // The archive starts after `skip - 1` line feeds. The lines they end
    // are not all text (a `zstd` program is among them), so nothing but
    // the line feeds is looked at.
    let mut lines = header.skip.saturating_sub(1);
    let mut passed: u64 = 0;
    while lines > 0 {
        let buffered = source.buffered()?;
        if buffered.is_empty() {
            return Err(Error::NoArchive(header.skip));
        }
        let mut count = 0;
        for &byte in buffered {
            count += 1;
            if byte == b'\n' {
                lines -= 1;
                if lines == 0 {
                    break;
                }
            }
        }
        source.consume(count);
        passed += count as u64;
        if passed > limits::SCRIPT {
            return Err(Error::ScriptTooLong);
        }
    }
    if source.buffered()?.is_empty() {
        return Err(Error::NoArchive(header.skip));
    }
    Ok((header, source))
}

impl Header {
    /// Reads what the script says in `head`, the first bytes of the file:
    /// each variable where a line first sets it, a line being `NAME=VALUE`
    /// and no more. Lines from `skip` on are the archive's, and a last line
    /// cut by the end of `head` is not read.
    pub(super) fn read(head: &[u8]) -> Result<Header, Error> {
        let mut skip = None;
        let (mut version, mut label, mut target_directory) = (None, None, None);
        for (index, line) in head.split_inclusive(|&byte| byte == b'\n').enumerate() {
            if skip.is_some_and(|skip: u32| index as u64 + 1 >= u64::from(skip)) {
                break;
            }
            let Some(line) = line.strip_suffix(b"\n") else { break };
            let Some(equals) = line.iter().position(|&byte| byte == b'=') else { continue };
            let Some((name, value)) = line.split_at_checked(equals) else { continue };
            let value = value.get(1..).unwrap_or_default();
            match name {
                b"skip" if skip.is_none() => skip = Some(line_number(value).ok_or(Error::Value("skip"))?),
                b"version_string" if version.is_none() => {
                    version = Some(word(value).ok_or(Error::Value("version_string"))?);
                }
                b"label" if label.is_none() => label = Some(text(value).ok_or(Error::Value("label"))?),
                b"targetdir" if target_directory.is_none() => {
                    target_directory = Some(word(value).ok_or(Error::Value("targetdir"))?);
                }
                _ => {}
            }
        }
        Ok(Header {
            skip: skip.ok_or(Error::Unset("skip"))?,
            version: String::from(version.ok_or(Error::Unset("version_string"))?),
            label: String::from(label.ok_or(Error::Unset("label"))?),
            target_directory: String::from(target_directory.ok_or(Error::Unset("targetdir"))?),
        })
    }
}

/// Whether a shell reads `byte` as itself outside quotes, among the bytes
/// NVIDIA's values are made of: letters, digits, and `.`, `_`, `+`, `-`.
fn bare(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-')
}

/// A variable's value as a shell would read it, where it would read the
/// text that is written and nothing else: bare letters, digits and `.`,
/// `_`, `+`, `-`, or printable ASCII within one pair of quotes, with no
/// quote, `$`, backquote or backslash in it. `None` for anything else, for
/// the empty value and for one longer than [`limits::VALUE`].
fn text(value: &[u8]) -> Option<&str> {
    let quoted = b"\"'".iter().find_map(|quote| value.strip_prefix(&[*quote])?.strip_suffix(&[*quote]));
    let plain = |&byte: &u8| match quoted {
        Some(_) => (byte == b' ' || byte.is_ascii_graphic()) && !matches!(byte, b'"' | b'\'' | b'$' | b'`' | b'\\'),
        None => bare(byte),
    };
    let value = quoted.unwrap_or(value);
    if value.is_empty() || value.len() > limits::VALUE || !value.iter().all(plain) {
        return None;
    }
    core::str::from_utf8(value).ok()
}

/// A value that is one word of the bare bytes and not `.` or `..`: a
/// version, the name of a directory.
fn word(value: &[u8]) -> Option<&str> {
    text(value).filter(|word| word.bytes().all(bare) && !matches!(*word, "." | ".."))
}

/// A value that is a line number in decimal digits, and at least 2: the
/// script's own first line is no part of the archive.
fn line_number(value: &[u8]) -> Option<u32> {
    let digits = text(value).filter(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()))?;
    digits.parse().ok().filter(|&line| line >= 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first lines of release 620.73.04's script, as NVIDIA wrote them.
    const REAL: &str = "#! /bin/sh\n\
        skip=1015\n\
        skip_decompress=842\n\
        size_decompress=173\n\
        label=\"NVIDIA Accelerated Graphics Driver for Linux-x86_64 620.73.04\"\n\
        version_string=620.73.04\n\
        targetdir=NVIDIA-Linux-x86_64-620.73.04-no-compat32\n\
        TMPROOT=${TMPDIR:=/tmp}\n";

    #[test]
    fn the_real_scripts_first_lines_are_read() {
        assert_eq!(
            Header::read(REAL.as_bytes()),
            Ok(Header {
                skip: 1015,
                version: String::from("620.73.04"),
                label: String::from("NVIDIA Accelerated Graphics Driver for Linux-x86_64 620.73.04"),
                target_directory: String::from("NVIDIA-Linux-x86_64-620.73.04-no-compat32"),
            })
        );
    }

    #[test]
    fn a_variable_is_read_where_it_is_first_set_and_before_the_archive() {
        // A later line does not change a variable, and one indented or
        // exported is not a line that sets it.
        let later = std::format!("{REAL}skip=7\nversion_string=1.0\n  label=other\nexport targetdir=x\n");
        assert_eq!(Header::read(later.as_bytes()), Header::read(REAL.as_bytes()));
        // Lines from `skip` on are the archive's: `label` on line 3 is
        // read, `targetdir` on line 4 is not.
        let script = b"version_string=1.0\nskip=4\nlabel=x\ntargetdir=y\n";
        assert_eq!(Header::read(script), Err(Error::Unset("targetdir")));
        assert!(Header::read(b"version_string=1.0\nskip=5\nlabel=x\ntargetdir=y\n").is_ok());
        // A last line that the head cuts is not read.
        let cut = REAL.strip_suffix("-no-compat32\nTMPROOT=${TMPDIR:=/tmp}\n").unwrap_or_default();
        assert_eq!(Header::read(cut.as_bytes()), Err(Error::Unset("targetdir")));
    }

    #[test]
    fn a_missing_variable_is_named() {
        for variable in ["skip", "version_string", "label", "targetdir"] {
            let without = REAL.replace(&std::format!("\n{variable}="), "\nnot=");
            assert_eq!(Header::read(without.as_bytes()), Err(Error::Unset(variable)));
        }
        assert_eq!(Header::read(b""), Err(Error::Unset("skip")));
    }

    #[test]
    fn a_value_is_text_a_shell_would_not_change() {
        assert_eq!(text(b"620.73.04"), Some("620.73.04"));
        assert_eq!(text(b"\"NVIDIA Accelerated Graphics Driver\""), Some("NVIDIA Accelerated Graphics Driver"));
        assert_eq!(text(b"'a (b) c'"), Some("a (b) c"));
        // Empty, unquoted with a space or what a shell reads otherwise,
        // quoted with what a shell expands, half quoted, not ASCII, too
        // long.
        for value in [
            &b""[..],
            b"\"\"",
            b"a b",
            b"a;b",
            b"${TMPDIR:=/tmp}",
            b"\"$HOME\"",
            b"\"`id`\"",
            b"\"a\\\"b\"",
            b"\"a\"b\"",
            b"\"a",
            b"a\"",
            b"\"",
            b"'a\"",
            b"\"caf\xC3\xA9\"",
            b"\"a\tb\"",
        ] {
            assert_eq!(text(value), None, "{}", value.escape_ascii());
        }
        assert!(text(&[b'a'; limits::VALUE]).is_some());
        assert!(text(&[b'a'; limits::VALUE + 1]).is_none());
    }

    #[test]
    fn a_wrong_value_is_named() {
        let with = |from: &str, to: &str| Header::read(REAL.replace(from, to).as_bytes());
        for skip in ["skip=\n", "skip=1\n", "skip=0\n", "skip=-3\n", "skip=+3\n", "skip=0x10\n", "skip=99999999999\n"] {
            assert_eq!(with("skip=1015\n", skip), Err(Error::Value("skip")), "{skip}");
        }
        assert_eq!(with("skip=1015", "skip=\"1015\"").map(|header| header.skip), Ok(1015));
        assert_eq!(with("=620.73.04", "=\"620 73\""), Err(Error::Value("version_string")));
        assert_eq!(with("=620.73.04", "=$version"), Err(Error::Value("version_string")));
        assert_eq!(with("targetdir=NVIDIA", "targetdir=../NVIDIA"), Err(Error::Value("targetdir")));
        assert_eq!(with("=NVIDIA-Linux-x86_64-620.73.04-no-compat32", "=.."), Err(Error::Value("targetdir")));
        assert_eq!(with("label=\"NVIDIA", "label=\"$(id) NVIDIA"), Err(Error::Value("label")));
        // A script with DOS line ends is not one makeself wrote.
        assert_eq!(Header::read(REAL.replace('\n', "\r\n").as_bytes()), Err(Error::Value("skip")));
    }
}
