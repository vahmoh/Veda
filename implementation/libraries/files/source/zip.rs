// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Writing ZIP archives (PKWARE's APPNOTE, the parts every reader knows):
//! files and folders under relative names, deflated (RFC 1951), each with
//! its CRC-32, then the central directory that lists them.
//!
//! Permission bits and symbolic links are kept as Info-ZIP's `zip` keeps
//! them, which most readers on Unix take: the bits with the entry, and a
//! link as a file that holds the path it leads to, marked as a link. A
//! reader that knows neither unpacks plain files.
//!
//! A [`Writer`] makes the archive's bytes a piece at a time and does no
//! input or output itself: its caller reads each file in pieces and writes
//! what the writer gives it, in order, so that neither holds more than a
//! piece of any file. A file's size and CRC-32 are known only once it has
//! been read, so they follow its contents (a data descriptor) and stand in
//! the central directory, which is where readers look.
//!
//! What it makes stays within what the first ZIP format holds, checked as
//! it goes: at most [`MAX_ENTRIES`] entries and [`MAX_BYTES`] of contents,
//! names of at most [`MAX_NAME`] bytes. Names are relative paths with `/`
//! between their parts, none of which is empty, `.` or `..`, and nothing is
//! below a link: an archive made here unpacks inside the folder it is
//! unpacked in, nowhere else, wherever its links lead. Times are local, as
//! readers take them, to the two seconds the format keeps.
//!
//! The same entries, with the same contents and times, make the same
//! bytes.

use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use miniz_oxide::deflate::core::{
    CompressorOxide, TDEFLFlush, TDEFLStatus, compress, create_comp_flags_from_zip_params,
};

/// The most entries of an archive.
pub const MAX_ENTRIES: usize = 10_000;
/// The most bytes of contents in an archive, all its files together.
pub const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// The longest name of an entry (bytes).
pub const MAX_NAME: usize = 1024;

/// How hard it compresses (0 to 10): the usual trade of time for size.
const LEVEL: i32 = 6;
/// The piece the compressor writes into.
const PIECE: usize = 32 * 1024;

const LOCAL: u32 = 0x0403_4b50;
const DESCRIPTOR: u32 = 0x0807_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;
/// The format's version that has deflate and folders (2.0).
const VERSION: u16 = 20;
/// Made on Unix: the entry's permissions are in its external attributes.
const MADE_BY: u16 = (3 << 8) | VERSION;
/// Sizes follow the contents (bit 3); names are UTF-8 (bit 11).
const FLAG_DESCRIPTOR: u16 = 1 << 3;
const FLAG_UTF8: u16 = 1 << 11;
const STORED: u16 = 0;
const DEFLATE: u16 = 8;

/// Why an archive cannot hold something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The name is empty, too long, absolute, or has a part that is empty,
    /// `.` or `..`, a backslash or a control character, or that is a link.
    Name,
    /// The archive has an entry of that name already.
    Twice,
    /// More than [`MAX_ENTRIES`] entries.
    TooMany,
    /// More than [`MAX_BYTES`] of contents.
    TooLarge,
    /// An entry was begun while another was open, or contents were given
    /// with none open.
    Order,
    /// The compressor failed (it does not, short of a fault in it).
    Compress,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Error::Name => "a name that an archive cannot hold",
            Error::Twice => "two items of one name",
            Error::TooMany => "too many items for one archive",
            Error::TooLarge => "too much for one archive",
            Error::Order => "the archive's entries out of order",
            Error::Compress => "the contents could not be compressed",
        })
    }
}

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Folder,
    Link,
}

impl Kind {
    /// The name `name` as the archive has it: a folder's ends in a slash.
    fn stored(self, name: &str) -> String {
        if self == Kind::Folder { alloc::format!("{name}/") } else { name.to_string() }
    }

    /// The flags and the method of its contents: a file's are deflated, and
    /// their size follows them; a link's are as they are.
    fn contents(self) -> (u16, u16) {
        if self == Kind::File { (FLAG_UTF8 | FLAG_DESCRIPTOR, DEFLATE) } else { (FLAG_UTF8, STORED) }
    }

    /// Its type and permission bits `mode`, as Unix says them, and a folder
    /// as MS-DOS says it too.
    fn attributes(self, mode: u32) -> u32 {
        let (kind, dos) = match self {
            Kind::File => (0o100_000, 0),
            Kind::Folder => (0o040_000, 0x10),
            Kind::Link => (0o120_000, 0),
        };
        (kind | mode & 0o7777) << 16 | dos
    }
}

/// An entry as the central directory lists it.
struct Entry {
    name: String,
    kind: Kind,
    mode: u32,
    time: (u16, u16),
    crc: u32,
    packed: u32,
    size: u32,
    offset: u32,
}

/// The file being written.
struct Open {
    compressor: Box<CompressorOxide>,
    crc: crc32fast::Hasher,
    size: u64,
    packed: u64,
}

/// Makes an archive's bytes, a piece at a time (see the module).
pub struct Writer {
    entries: Vec<Entry>,
    /// How many bytes the archive has so far.
    offset: u64,
    /// The bytes of contents so far.
    contents: u64,
    open: Option<Open>,
}

impl Default for Writer {
    fn default() -> Writer {
        Writer::new()
    }
}

/// Whether `name` is a relative path an archive may hold (see the module).
pub fn name_fits(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
        && !name.chars().any(|c| c == '\\' || c.is_control())
}

/// The date and time `unix` (seconds since 1970) as the format keeps them:
/// (time, date). The format begins in 1980 and ends in 2107.
fn dos_time(unix: u64) -> (u16, u16) {
    let (days, secs) = ((unix / 86_400) as i64, unix % 86_400);
    // The civil date of a day number (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    if year < 1980 {
        return (0, (1 << 5) | 1);
    }
    if year > 2107 {
        return ((23 << 11) | (59 << 5) | 29, (127 << 9) | (12 << 5) | 31);
    }
    let time = ((secs / 3600) << 11) | ((secs % 3600 / 60) << 5) | (secs % 60 / 2);
    let date = ((year - 1980) << 9) | (month << 5) | day;
    (time as u16, date as u16)
}

fn put16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

impl Writer {
    pub fn new() -> Writer {
        Writer { entries: Vec::new(), offset: 0, contents: 0, open: None }
    }

    /// How many entries the archive has.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Checks that an entry called `name` can be added now.
    fn admit(&self, name: &str) -> Result<(), Error> {
        if self.open.is_some() {
            return Err(Error::Order);
        }
        if !name_fits(name) {
            return Err(Error::Name);
        }
        if self.entries.len() >= MAX_ENTRIES {
            return Err(Error::TooMany);
        }
        for e in &self.entries {
            match name.strip_prefix(&e.name) {
                Some("") => return Err(Error::Twice),
                Some(below) if e.kind == Kind::Link && below.starts_with('/') => return Err(Error::Name),
                _ => {}
            }
        }
        Ok(())
    }

    /// The header that stands before an entry's contents, and `contents`,
    /// if they are known already (not a file's).
    fn local(&mut self, name: &str, kind: Kind, mode: u32, modified: u64, contents: &[u8], out: &mut Vec<u8>) {
        let time = dos_time(modified);
        let stored = kind.stored(name);
        let (flags, method) = kind.contents();
        let (crc, size) = (crc32fast::hash(contents), contents.len() as u32);
        let before = out.len();
        put32(out, LOCAL);
        put16(out, VERSION);
        put16(out, flags);
        put16(out, method);
        put16(out, time.0);
        put16(out, time.1);
        // Of a file these are nothing here, and follow its contents.
        put32(out, crc);
        put32(out, size);
        put32(out, size);
        put16(out, stored.len() as u16);
        put16(out, 0);
        out.extend_from_slice(stored.as_bytes());
        out.extend_from_slice(contents);
        let offset = self.offset as u32;
        self.entries.push(Entry { name: name.to_string(), kind, mode, time, crc, packed: size, size, offset });
        self.offset += (out.len() - before) as u64;
    }

    /// Adds the folder `name` with the permission bits `mode`, last changed
    /// at `modified` (Unix seconds): its bytes go to `out`. Folders need no
    /// entry for their files to have a place; one keeps an empty folder.
    pub fn folder(&mut self, name: &str, mode: u32, modified: u64, out: &mut Vec<u8>) -> Result<(), Error> {
        self.admit(name)?;
        self.local(name, Kind::Folder, mode, modified, &[], out);
        Ok(())
    }

    /// Adds the symbolic link `name`, which leads to the path `target`, made
    /// at `modified` (Unix seconds): its bytes go to `out`.
    pub fn link(&mut self, name: &str, target: &str, modified: u64, out: &mut Vec<u8>) -> Result<(), Error> {
        self.admit(name)?;
        if self.contents + target.len() as u64 > MAX_BYTES {
            return Err(Error::TooLarge);
        }
        self.contents += target.len() as u64;
        self.local(name, Kind::Link, 0o777, modified, target.as_bytes(), out);
        Ok(())
    }

    /// Begins the file `name` with the permission bits `mode`, last changed
    /// at `modified` (Unix seconds): what stands before its contents goes to
    /// `out`. Its contents follow ([`Writer::write`]), then its end
    /// ([`Writer::end`]).
    pub fn begin(&mut self, name: &str, mode: u32, modified: u64, out: &mut Vec<u8>) -> Result<(), Error> {
        self.admit(name)?;
        self.local(name, Kind::File, mode, modified, &[], out);
        // Raw deflate: no zlib header.
        let flags = create_comp_flags_from_zip_params(LEVEL, 0, 0);
        self.open = Some(Open {
            compressor: Box::new(CompressorOxide::new(flags)),
            crc: crc32fast::Hasher::new(),
            size: 0,
            packed: 0,
        });
        Ok(())
    }

    /// Runs the compressor over `input` (all of it), adding what it makes
    /// to `out`; with `finish`, until the stream has ended.
    fn pump(open: &mut Open, mut input: &[u8], finish: bool, out: &mut Vec<u8>) -> Result<(), Error> {
        let mut piece = vec![0u8; PIECE];
        let flush = if finish { TDEFLFlush::Finish } else { TDEFLFlush::None };
        loop {
            let (status, used, made) = compress(&mut open.compressor, input, &mut piece, flush);
            out.extend_from_slice(&piece[..made]);
            open.packed += made as u64;
            input = input.get(used..).ok_or(Error::Compress)?;
            match status {
                TDEFLStatus::Done => return Ok(()),
                // More to take, or more to give than the piece held.
                TDEFLStatus::Okay if !input.is_empty() || made == piece.len() || finish => {}
                TDEFLStatus::Okay => return Ok(()),
                _ => return Err(Error::Compress),
            }
        }
    }

    /// The next piece of the open file's contents: what it makes of the
    /// archive goes to `out`.
    pub fn write(&mut self, contents: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
        let open = self.open.as_mut().ok_or(Error::Order)?;
        if self.contents + contents.len() as u64 > MAX_BYTES {
            return Err(Error::TooLarge);
        }
        self.contents += contents.len() as u64;
        open.size += contents.len() as u64;
        open.crc.update(contents);
        let before = open.packed;
        let result = Writer::pump(open, contents, false, out);
        self.offset += open.packed - before;
        result
    }

    /// Ends the open file: the end of its contents, its CRC-32 and its
    /// sizes go to `out`.
    pub fn end(&mut self, out: &mut Vec<u8>) -> Result<(), Error> {
        let mut open = self.open.take().ok_or(Error::Order)?;
        let before = open.packed;
        Writer::pump(&mut open, &[], true, out)?;
        self.offset += open.packed - before;
        // Contents that do not compress grow a little: the sizes must
        // still fit the format's 32 bits.
        let (Ok(packed), Ok(size)) = (u32::try_from(open.packed), u32::try_from(open.size)) else {
            return Err(Error::TooLarge);
        };
        let crc = open.crc.finalize();
        put32(out, DESCRIPTOR);
        put32(out, crc);
        put32(out, packed);
        put32(out, size);
        self.offset += 16;
        if let Some(entry) = self.entries.last_mut() {
            (entry.crc, entry.packed, entry.size) = (crc, packed, size);
        }
        Ok(())
    }

    /// Ends the archive: its central directory, which lists the entries,
    /// goes to `out`. Nothing follows it.
    pub fn finish(self, out: &mut Vec<u8>) -> Result<(), Error> {
        if self.open.is_some() {
            return Err(Error::Order);
        }
        let start = u32::try_from(self.offset).map_err(|_| Error::TooLarge)?;
        let before = out.len();
        for e in &self.entries {
            let stored = e.kind.stored(&e.name);
            let (flags, method) = e.kind.contents();
            put32(out, CENTRAL);
            put16(out, MADE_BY);
            put16(out, VERSION);
            put16(out, flags);
            put16(out, method);
            put16(out, e.time.0);
            put16(out, e.time.1);
            put32(out, e.crc);
            put32(out, e.packed);
            put32(out, e.size);
            put16(out, stored.len() as u16);
            // No extra field, no comment, the one disk, a file of bytes.
            put16(out, 0);
            put16(out, 0);
            put16(out, 0);
            put16(out, 0);
            put32(out, e.kind.attributes(e.mode));
            put32(out, e.offset);
            out.extend_from_slice(stored.as_bytes());
        }
        let size = (out.len() - before) as u32;
        put32(out, END);
        put16(out, 0);
        put16(out, 0);
        put16(out, self.entries.len() as u16);
        put16(out, self.entries.len() as u16);
        put32(out, size);
        put32(out, start);
        put16(out, 0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    fn u16_at(b: &[u8], at: usize) -> usize {
        u16::from_le_bytes([b[at], b[at + 1]]) as usize
    }

    fn u32_at(b: &[u8], at: usize) -> usize {
        u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize
    }

    /// An entry as [`unpack`] finds it.
    struct Unpacked {
        name: String,
        contents: Vec<u8>,
        /// Its time and date.
        when: (usize, usize),
        /// Its type and permission bits.
        mode: usize,
    }

    /// The entries of `archive` as its central directory lists them, each
    /// unpacked and checked against its size and CRC-32.
    fn unpack(archive: &[u8]) -> Vec<Unpacked> {
        let end = archive.len() - 22;
        assert_eq!(u32_at(archive, end), END as usize);
        let (count, size, start) = (u16_at(archive, end + 10), u32_at(archive, end + 12), u32_at(archive, end + 16));
        assert_eq!(start + size, end, "the directory ends where the end record begins");
        let mut at = start;
        let mut entries = Vec::new();
        for _ in 0..count {
            assert_eq!(u32_at(archive, at), CENTRAL as usize);
            let (method, time, date) = (u16_at(archive, at + 10), u16_at(archive, at + 12), u16_at(archive, at + 14));
            let (crc, packed, size) = (u32_at(archive, at + 16), u32_at(archive, at + 20), u32_at(archive, at + 24));
            let (name_len, local) = (u16_at(archive, at + 28), u32_at(archive, at + 42));
            let name = String::from_utf8(archive[at + 46..at + 46 + name_len].to_vec()).unwrap();
            // The local header says the same name, and the contents follow.
            assert_eq!(u32_at(archive, local), LOCAL as usize);
            assert_eq!(&archive[local + 30..local + 30 + name_len], name.as_bytes());
            let data = &archive[local + 30 + name_len..local + 30 + name_len + packed];
            let contents = match method {
                0 => data.to_vec(),
                8 => miniz_oxide::inflate::decompress_to_vec(data).unwrap(),
                other => panic!("method {other}"),
            };
            assert_eq!(contents.len(), size, "{name}");
            assert_eq!(crc32fast::hash(&contents) as usize, crc, "{name}");
            let flags = u16_at(archive, at + 8);
            assert_eq!((flags, method), (u16_at(archive, local + 6), u16_at(archive, local + 8)), "{name}");
            if method == 8 {
                assert_ne!(flags & FLAG_DESCRIPTOR as usize, 0);
                let d = local + 30 + name_len + packed;
                assert_eq!(
                    (u32_at(archive, d), u32_at(archive, d + 4), u32_at(archive, d + 8), u32_at(archive, d + 12)),
                    (DESCRIPTOR as usize, crc, packed, size)
                );
            } else {
                // Known when the header was written, and said there.
                assert_eq!(flags & FLAG_DESCRIPTOR as usize, 0);
                assert_eq!(
                    (u32_at(archive, local + 14), u32_at(archive, local + 18), u32_at(archive, local + 22)),
                    (crc, packed, size)
                );
            }
            entries.push(Unpacked { name, contents, when: (time, date), mode: u16_at(archive, at + 40) });
            at += 46 + name_len;
        }
        assert_eq!(at, end);
        entries
    }

    /// 2026-12-21 13:45:10 UTC.
    const WHEN: u64 = 1_797_860_710;

    #[test]
    fn an_archive_holds_files_and_folders() {
        let text = "Release notes\nWork at once.\n".repeat(400);
        // What does not compress (a xorshift generator's bytes): more than
        // the compressor's piece holds at once.
        let mut x = 0x9e37_79b9u32;
        let noise: Vec<u8> = (0..200_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x >> 24) as u8
            })
            .collect();
        let mut w = Writer::new();
        let mut out = Vec::new();
        w.folder("hello-0.1.0", 0o755, WHEN, &mut out).unwrap();
        w.begin("hello-0.1.0/NOTES.md", 0o644, WHEN, &mut out).unwrap();
        // In pieces, as a file is read.
        for piece in text.as_bytes().chunks(1000) {
            w.write(piece, &mut out).unwrap();
        }
        w.end(&mut out).unwrap();
        w.begin("hello-0.1.0/build/hello", 0o4755, WHEN, &mut out).unwrap();
        w.write(&noise, &mut out).unwrap();
        w.end(&mut out).unwrap();
        w.begin("hello-0.1.0/empty.txt", 0o600, 0, &mut out).unwrap();
        w.end(&mut out).unwrap();
        w.link("hello-0.1.0/hello", "build/hello", WHEN, &mut out).unwrap();
        w.begin("Größe ø.txt", 0o644, WHEN, &mut out).unwrap();
        w.write(b"1", &mut out).unwrap();
        w.end(&mut out).unwrap();
        assert_eq!(w.len(), 6);
        w.finish(&mut out).unwrap();

        let entries = unpack(&out);
        let names: Vec<(&str, usize)> = entries.iter().map(|e| (e.name.as_str(), e.mode)).collect();
        assert_eq!(
            names,
            [
                ("hello-0.1.0/", 0o040_755),
                ("hello-0.1.0/NOTES.md", 0o100_644),
                ("hello-0.1.0/build/hello", 0o104_755),
                ("hello-0.1.0/empty.txt", 0o100_600),
                ("hello-0.1.0/hello", 0o120_777),
                ("Größe ø.txt", 0o100_644),
            ]
        );
        assert_eq!(entries[1].contents, text.as_bytes());
        assert_eq!(entries[2].contents, noise);
        assert!(entries[3].contents.is_empty());
        assert_eq!(entries[4].contents, b"build/hello");
        assert_eq!(entries[5].contents, b"1");
        // Text takes much less room than it had, and noise hardly more.
        assert!(out.len() > noise.len() && out.len() < noise.len() + text.len() / 10, "{}", out.len());
        // 13:45:10 on 21 December 2026, and a time before the format's
        // first day as that day.
        assert_eq!(entries[1].when, ((13 << 11) | (45 << 5) | 5, ((2026 - 1980) << 9) | (12 << 5) | 21));
        assert_eq!(entries[3].when, (0, (1 << 5) | 1));
        // The same again makes the same bytes.
        let mut again = Vec::new();
        let mut w = Writer::new();
        w.folder("hello-0.1.0", 0o755, WHEN, &mut again).unwrap();
        w.begin("hello-0.1.0/NOTES.md", 0o644, WHEN, &mut again).unwrap();
        w.write(text.as_bytes(), &mut again).unwrap();
        w.end(&mut again).unwrap();
        assert_eq!(again[..], out[..again.len()]);
    }

    #[test]
    fn an_empty_archive_is_its_end_record() {
        let mut out = Vec::new();
        Writer::new().finish(&mut out).unwrap();
        assert_eq!(out.len(), 22);
        assert!(unpack(&out).is_empty());
    }

    #[test]
    fn names_that_would_leave_the_folder_are_refused() {
        let mut w = Writer::new();
        let mut out = Vec::new();
        for name in
            ["", "/etc/passwd", "../up", "a/../b", "a//b", "a/./b", "a/", "a\\b", "a\nb", &"n".repeat(MAX_NAME + 1)]
        {
            assert_eq!(w.begin(name, 0o644, 0, &mut out), Err(Error::Name), "{name:?}");
            assert_eq!(w.folder(name, 0o755, 0, &mut out), Err(Error::Name), "{name:?}");
            assert_eq!(w.link(name, "target", 0, &mut out), Err(Error::Name), "{name:?}");
        }
        assert!(out.is_empty() && w.is_empty());
        w.begin("a/b", 0o644, 0, &mut out).unwrap();
        // One file at a time, each name once.
        assert_eq!(w.begin("c", 0o644, 0, &mut out), Err(Error::Order));
        assert_eq!(w.folder("c", 0o755, 0, &mut out), Err(Error::Order));
        assert_eq!(w.link("c", "target", 0, &mut out), Err(Error::Order));
        w.end(&mut out).unwrap();
        assert_eq!(w.end(&mut out), Err(Error::Order));
        assert_eq!(w.write(b"x", &mut out), Err(Error::Order));
        assert_eq!(w.begin("a/b", 0o644, 0, &mut out), Err(Error::Twice));
        assert_eq!(w.folder("a/b", 0o755, 0, &mut out), Err(Error::Twice));
        assert_eq!(w.link("a/b", "target", 0, &mut out), Err(Error::Twice));
        // Nothing is unpacked through a link.
        w.link("etc", "/etc", 0, &mut out).unwrap();
        assert_eq!(w.begin("etc/passwd", 0o644, 0, &mut out), Err(Error::Name));
        assert_eq!(w.folder("etc/a", 0o755, 0, &mut out), Err(Error::Name));
        w.folder("etcetera", 0o755, 0, &mut out).unwrap();
    }

    #[test]
    fn an_archive_is_bounded() {
        let mut w = Writer::new();
        let mut out = Vec::new();
        for i in 0..MAX_ENTRIES {
            w.folder(&format!("f{i}"), 0o755, 0, &mut out).unwrap();
            out.clear();
        }
        assert_eq!(w.folder("one-more", 0o755, 0, &mut out), Err(Error::TooMany));
        // More contents than an archive holds, without making them.
        let mut w = Writer::new();
        w.contents = MAX_BYTES - 1;
        assert_eq!(w.link("link", "ab", 0, &mut out), Err(Error::TooLarge));
        w.begin("big", 0o644, 0, &mut out).unwrap();
        assert_eq!(w.write(b"ab", &mut out), Err(Error::TooLarge));
        w.write(b"a", &mut out).unwrap();
        // An open file cannot be left open.
        assert_eq!(w.finish(&mut out), Err(Error::Order));
    }

    #[test]
    fn dates_are_the_formats() {
        assert_eq!(dos_time(315_532_800), (0, (1 << 5) | 1), "1980-01-01");
        assert_eq!(
            dos_time(951_782_400 + 86_399),
            ((23 << 11) | (59 << 5) | 29, (20 << 9) | (2 << 5) | 29),
            "leap day"
        );
        assert_eq!(dos_time(u64::MAX / 2).1, (127 << 9) | (12 << 5) | 31);
    }
}
