// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The tar archive's headers, as GNU tar writes them.
//!
//! An archive is blocks of 512 bytes: a header for each entry, the entry's
//! bytes after it, filled out to whole blocks, and two blocks of zeroes at
//! the end. A header is POSIX's (`ustar`): a name, a mode and a size in
//! octal digits, a checksum of the header itself, and what the entry is.
//! What does not fit comes in an entry of its own ahead of the one it
//! describes: GNU's long name (kind `L`) or pax's extended records (kind
//! `x`), which give a name of any length and a size beyond octal's eleven
//! digits.
//!
//! Only what tells where an entry's bytes end and what a regular file is
//! called is read. Owners, times and links' targets are not.

use core::ops::Range;
use std::string::String;
use std::vec::Vec;

use super::{Error, limits};

/// The bytes of a block.
pub(super) const BLOCK: usize = 512;

/// Where a header's fields are.
const NAME: Range<usize> = 0..100;
const MODE: Range<usize> = 100..108;
const SIZE: Range<usize> = 124..136;
const CHECKSUM: Range<usize> = 148..156;
const KIND: usize = 156;
const MAGIC: Range<usize> = 257..263;
const PREFIX: Range<usize> = 345..500;

/// POSIX's mark of a header, and GNU tar's.
const POSIX: &[u8] = b"ustar\0";
const GNU: &[u8] = b"ustar ";

/// What a header is the header of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// A regular file, with its bytes after the header.
    File,
    /// A directory.
    Directory,
    /// A symbolic link.
    SymbolicLink,
    /// A second name for a file earlier in the archive.
    HardLink,
    /// A device or a FIFO.
    Other,
    /// GNU's long name for the next entry, in the bytes after the header.
    LongName,
    /// GNU's long target for the next entry, a link.
    LongLink,
    /// pax's extended records for the next entry.
    Extended,
    /// pax's extended records for every later entry.
    Global,
}

/// A header, its checksum verified.
pub(super) struct Record<'a> {
    block: &'a [u8; BLOCK],
    /// What it is the header of.
    pub kind: Kind,
    /// The bytes that follow it, before the padding to a whole block.
    pub size: u64,
}

impl<'a> Record<'a> {
    /// Reads the header in `block`, which is `at` bytes into the archive;
    /// `None` for a block of zeroes, which is no header: two of them end
    /// the archive.
    pub fn read(block: &'a [u8; BLOCK], at: u64) -> Result<Option<Record<'a>>, Error> {
        if block.iter().all(|&byte| byte == 0) {
            return Ok(None);
        }
        // The checksum is the sum of the header's bytes, its own field
        // counted as spaces.
        let sum: u64 = block
            .iter()
            .enumerate()
            .map(|(index, &byte)| if CHECKSUM.contains(&index) { u64::from(b' ') } else { u64::from(byte) })
            .sum();
        if number(field(block, CHECKSUM)) != Some(sum) {
            return Err(Error::Checksum(at));
        }
        let magic = field(block, MAGIC);
        if magic != POSIX && magic != GNU {
            return Err(Error::Header(at, "it lacks tar's mark, `ustar`"));
        }
        let size = number(field(block, SIZE)).ok_or(Error::Header(at, "its size is not a number"))?;
        let kind = match block.get(KIND).copied().unwrap_or_default() {
            // `7` is a file laid out in one piece, on systems that have
            // such: a regular file to every other.
            b'0' | 0 | b'7' => Kind::File,
            b'1' => Kind::HardLink,
            b'2' => Kind::SymbolicLink,
            b'3' | b'4' | b'6' => Kind::Other,
            b'5' => Kind::Directory,
            b'L' => Kind::LongName,
            b'K' => Kind::LongLink,
            b'x' => Kind::Extended,
            b'g' => Kind::Global,
            // The bytes after the header are not the file's, in order.
            b'S' => return Err(Error::Unsupported(at, "a sparse file")),
            b'M' | b'V' => return Err(Error::Unsupported(at, "a part of an archive in several volumes")),
            _ => return Err(Error::Unsupported(at, "an entry of a kind this reader does not know")),
        };
        Ok(Some(Record { block, kind, size }))
    }

    /// The entry's name as the header has it: POSIX's prefix, where there
    /// is one, a `/`, and the name. GNU tar keeps other things where POSIX
    /// has the prefix, so it is read under POSIX's mark alone.
    pub fn name(&self) -> Vec<u8> {
        let name = text(field(self.block, NAME));
        let prefix = if field(self.block, MAGIC) == POSIX { text(field(self.block, PREFIX)) } else { &[] };
        if prefix.is_empty() { name.to_vec() } else { [prefix, b"/", name].concat() }
    }

    /// The entry's permission bits: the low twelve of its mode.
    pub fn mode(&self, at: u64) -> Result<u32, Error> {
        let mode = number(field(self.block, MODE)).ok_or(Error::Header(at, "its mode is not a number"))?;
        Ok((mode & 0o7777) as u32)
    }
}

/// What headers ahead of an entry say of it, in place of its own header's
/// fields. The last to say a thing is the one heard.
#[derive(Default)]
pub(super) struct Said {
    /// The entry's name.
    pub path: Option<Vec<u8>>,
    /// The entry's size.
    pub size: Option<u64>,
}

impl Said {
    /// Whether nothing waits for an entry.
    pub fn is_empty(&self) -> bool {
        self.path.is_none() && self.size.is_none()
    }

    /// Takes GNU's long name from the bytes after its header (which is
    /// `at`): the name, and the zero byte that ends it.
    pub fn long_name(&mut self, bytes: &[u8], at: u64) -> Result<(), Error> {
        let name = text(bytes);
        if name.is_empty() {
            return Err(Error::Header(at, "its long name is empty"));
        }
        self.path = Some(name.to_vec());
        Ok(())
    }

    /// Takes pax's extended records from the bytes after their header
    /// (which is `at`): the entry's name (`path`) and size (`size`).
    pub fn extended(&mut self, records: &[u8], at: u64) -> Result<(), Error> {
        let mut rest = records;
        while !rest.is_empty() {
            let (key, value, after) = record(rest).ok_or(Error::Header(at, "its extended records do not read"))?;
            match key {
                b"path" if value.is_empty() => return Err(Error::Header(at, "its extended name is empty")),
                b"path" if value.len() > limits::PATH => return Err(Error::NameTooLong(at)),
                b"path" => self.path = Some(value.to_vec()),
                b"size" => {
                    let size = decimal(value).ok_or(Error::Header(at, "its extended size is not a number"))?;
                    self.size = Some(size);
                }
                // GNU tar's sparse files in pax's format: the bytes after
                // the entry's header are not the file's, in order.
                _ if key.starts_with(b"GNU.sparse.") => return Err(Error::Unsupported(at, "a sparse file")),
                // Times, owners, a link's target, comments.
                _ => {}
            }
            rest = after;
        }
        Ok(())
    }
}

/// Reads pax's records for every later entry, from the bytes after their
/// header (which is `at`). tar programs put times and comments there, which
/// are passed over; a name or a size for every entry of an archive is
/// refused.
pub(super) fn global(records: &[u8], at: u64) -> Result<(), Error> {
    let mut said = Said::default();
    said.extended(records, at)?;
    if said.is_empty() { Ok(()) } else { Err(Error::Unsupported(at, "a name or a size for all its entries at once")) }
}

/// The first of pax's records in `records`, as its key and its value, and
/// what follows it. A record is `LENGTH KEY=VALUE` and a line feed, the
/// length in decimal digits and counting all of the record, itself
/// included.
fn record(records: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let space = records.iter().position(|&byte| byte == b' ')?;
    let length = usize::try_from(decimal(records.get(..space)?)?).ok()?;
    let (record, after) = records.split_at_checked(length)?;
    let body = record.get(space + 1..)?.strip_suffix(b"\n")?;
    let equals = body.iter().position(|&byte| byte == b'=')?;
    Some((body.get(..equals)?, body.get(equals + 1..)?, after))
}

/// The path of a file in the archive from the name the archive has for it:
/// the name's components, without the empty ones and `.`, joined by `/`.
/// Why not, for a name that is no path inside the archive.
pub(super) fn path(name: &[u8]) -> Result<String, &'static str> {
    let name = core::str::from_utf8(name).map_err(|_| "is not UTF-8")?;
    if name.chars().any(char::is_control) {
        return Err("has a control character");
    }
    if name.starts_with('/') {
        return Err("starts at the root, not in the archive");
    }
    let mut path = String::with_capacity(name.len());
    for component in name.split('/') {
        match component {
            "" | "." => {}
            ".." => return Err("has a `..` component, which leads out of the archive"),
            _ => {
                if !path.is_empty() {
                    path.push('/');
                }
                path.push_str(component);
            }
        }
    }
    if path.is_empty() {
        return Err("is no name for a file");
    }
    Ok(path)
}

/// The bytes that fill an entry of `size` bytes out to whole blocks.
pub(super) fn padding(size: u64) -> u64 {
    let block = BLOCK as u64;
    (block - size % block) % block
}

/// A field of a header.
fn field(block: &[u8; BLOCK], range: Range<usize>) -> &[u8] {
    block.get(range).unwrap_or_default()
}

/// A field's text: its bytes up to the first zero byte.
fn text(field: &[u8]) -> &[u8] {
    field.split(|&byte| byte == 0).next().unwrap_or_default()
}

/// A number as tar writes one in a header: octal digits, after any spaces
/// and before a space, a zero byte or the field's end; or, where the
/// field's first byte has its high bit set, the binary number in the bytes
/// after it, most significant first (GNU tar's, for what the digits cannot
/// hold). `None` for anything else: no digit, a negative number, one beyond
/// 64 bits.
fn number(field: &[u8]) -> Option<u64> {
    if let Some((&first, binary)) = field.split_first()
        && first & 0x80 != 0
    {
        // The first byte's other bits are the number's highest, and all of
        // them set is a negative number.
        if first != 0x80 {
            return None;
        }
        return binary.iter().try_fold(0u64, |number, &byte| number.checked_mul(256)?.checked_add(u64::from(byte)));
    }
    let spaces = field.iter().take_while(|&&byte| byte == b' ').count();
    let field = field.get(spaces..)?;
    let digits = field.iter().take_while(|&&byte| byte != b' ' && byte != 0).count();
    let (digits, rest) = field.split_at_checked(digits)?;
    if digits.is_empty() || rest.iter().any(|&byte| byte != b' ' && byte != 0) {
        return None;
    }
    digits.iter().try_fold(0u64, |number, &digit| match digit {
        b'0'..=b'7' => number.checked_mul(8)?.checked_add(u64::from(digit - b'0')),
        _ => None,
    })
}

/// A number in decimal digits and nothing else, as pax writes one.
fn decimal(digits: &[u8]) -> Option<u64> {
    if digits.is_empty() {
        return None;
    }
    digits.iter().try_fold(0u64, |number, &digit| match digit {
        b'0'..=b'9' => number.checked_mul(10)?.checked_add(u64::from(digit - b'0')),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_octal_digits_or_gnus_binary() {
        assert_eq!(number(b"00000001750\0"), Some(1000));
        assert_eq!(number(b"0000644\0"), Some(0o644));
        assert_eq!(number(b"   644 \0"), Some(0o644));
        assert_eq!(number(b"77777777777\0"), Some(0o77_777_777_777));
        assert_eq!(number(b"777777777777"), Some(0o777_777_777_777));
        // No digit, a digit octal has not, digits after the end, a sign.
        for field in [&b""[..], b"\0\0\0\0\0\0\0\0", b"        ", b"0000008\0", b"12 34\0\0\0", b"-0000001", b"0x1f\0"]
        {
            assert_eq!(number(field), None, "{}", field.escape_ascii());
        }
        // 8 GiB, which eleven octal digits cannot hold, as GNU tar writes
        // it; the most 64 bits hold; more than that; a negative number.
        assert_eq!(number(b"\x80\0\0\0\0\0\0\x02\0\0\0\0"), Some(8 << 30));
        assert_eq!(number(b"\x80\0\0\0\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF"), Some(u64::MAX));
        assert_eq!(number(b"\x80\0\0\x01\0\0\0\0\0\0\0\0"), None);
        assert_eq!(number(b"\x81\0\0\0\0\0\0\0\0\0\0\0"), None);
        assert_eq!(number(b"\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF"), None);
    }

    #[test]
    fn a_path_is_a_names_components_inside_the_archive() {
        assert_eq!(path(b"./firmware/gsp_ga10x.bin"), Ok(String::from("firmware/gsp_ga10x.bin")));
        assert_eq!(path(b"firmware//./gsp_ga10x.bin"), Ok(String::from("firmware/gsp_ga10x.bin")));
        assert_eq!(path(b"././.manifest"), Ok(String::from(".manifest")));
        assert_eq!(path(b"libnvidia-ml.so.620.73.04"), Ok(String::from("libnvidia-ml.so.620.73.04")));
        assert_eq!(path("./html/caf\u{e9}.html".as_bytes()), Ok(String::from("html/caf\u{e9}.html")));
        for name in [
            &b""[..],
            b".",
            b"./",
            b"..",
            b"../etc/passwd",
            b"./a/../../etc/passwd",
            b"a/..",
            b"/etc/passwd",
            b"//etc/passwd",
            b"a\nb",
            b"a\x7Fb",
            b"a\xFFb",
        ] {
            assert!(path(name).is_err(), "{}", name.escape_ascii());
        }
        // A name that only looks like `..` is a name.
        assert_eq!(path(b"./..a/b.."), Ok(String::from("..a/b..")));
    }

    #[test]
    fn padding_fills_whole_blocks() {
        for (size, expected) in [(0, 0), (1, 511), (511, 1), (512, 0), (513, 511), (1024, 0)] {
            assert_eq!(padding(size), expected);
        }
    }

    #[test]
    fn pax_records_give_a_name_and_a_size() {
        let mut said = Said::default();
        assert_eq!(said.extended(b"30 mtime=1700000000.123456789\n17 path=./a/long\n19 size=8589934592\n", 0), Ok(()));
        assert_eq!(said.path.as_deref(), Some(&b"./a/long"[..]));
        assert_eq!(said.size, Some(8 << 30));
        // A value may hold `=` and line feeds: the length says where it
        // ends.
        let mut said = Said::default();
        assert_eq!(said.extended(b"14 path=a=b\nc\n", 0), Ok(()));
        assert_eq!(said.path.as_deref(), Some(&b"a=b\nc"[..]));
        // A length that is none, that is short of the record or beyond the
        // records, no key, an empty name, a size that is no number.
        for records in [
            &b"path=a\n"[..],
            b" path=a\n",
            b"0 path=a\n",
            b"5 path=a\n",
            b"99 path=a\n",
            b"10 path=a\n\n",
            b"9 path=a ",
            b"7 path\n",
            b"8 path=\n",
            b"11 size=1k\n",
            b"8 size=\n",
            b"99999999999999999999999 path=a\n",
        ] {
            assert!(
                matches!(Said::default().extended(records, 7), Err(Error::Header(7, _))),
                "{}",
                records.escape_ascii()
            );
        }
        assert_eq!(
            Said::default().extended(b"22 GNU.sparse.major=1\n", 7).err(),
            Some(Error::Unsupported(7, "a sparse file"))
        );
    }

    #[test]
    fn records_for_every_entry_may_not_name_one() {
        assert_eq!(global(b"17 comment=a tar\n30 mtime=1700000000.123456789\n", 0), Ok(()));
        assert!(matches!(global(b"9 path=a\n", 3), Err(Error::Unsupported(3, _))));
        assert!(matches!(global(b"9 size=1\n", 3), Err(Error::Unsupported(3, _))));
    }
}
