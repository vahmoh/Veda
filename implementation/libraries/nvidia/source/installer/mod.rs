// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The files in NVIDIA's installer, read out of it as a stream.
//!
//! What a person fetches from NVIDIA ([`crate::release`]) is a program for
//! Linux: a shell script (makeself's) with an archive after it, which the
//! script unpacks and installs from. Veda runs none of it. This module
//! reads the file as the script would, with no shell, `tar` or `zstd`, and
//! offers its caller each file inside as it comes out of the stream:
//!
//! - **The script** says in its first lines on which line of the file the
//!   archive starts (`skip=1015`) and what the file is
//!   (`version_string=620.73.04`, `label="NVIDIA Accelerated Graphics
//!   Driver for Linux-x86_64 620.73.04"`, `targetdir=...`): [`Header`]. The
//!   archive starts after `skip - 1` line feeds, as the script's
//!   `tail -n +$skip` counts them: the last of those lines are a `zstd`
//!   program, not text.
//! - **The archive** is a zstd stream, decoded by `ruzstd`, of a tar
//!   archive as GNU tar writes one: POSIX's headers (`ustar`), GNU's long
//!   names and pax's extended headers.
//!
//! # What the visitor sees
//!
//! [`unpack`] offers every regular file, in the archive's order, as an
//! [`Entry`]: its path, its size, its permission bits, and its bytes, to
//! read or to leave. The path is the name the archive has for the file
//! with its empty and `.` components dropped: `./firmware/gsp_ga10x.bin`
//! and `firmware//gsp_ga10x.bin` are both offered as
//! `firmware/gsp_ga10x.bin`. It is relative to the directory the script
//! would unpack into (`targetdir`, which the script makes and enters before
//! it unpacks): nothing is taken off the name for it, and nothing put on.
//! A path never starts with `/`, never has a `..`, `.` or empty component,
//! and never has a control character: an archive that names a file so is
//! refused.
//!
//! # What it cannot do
//!
//! The reader hands out names and bytes, and writes nothing. Directories,
//! symbolic links, hard links, devices and FIFOs are counted ([`Summary`])
//! and passed over: never offered, and never followed, a link's target
//! being text this reader does not look at. Veda's own package format
//! refuses tar because an archive unpacked by a tar program can write
//! outside where it is unpacked (through a link, a `..` or an absolute
//! name); this reader cannot, having no file system to write to. Where the
//! bytes go is its caller's to decide, file by file.
//!
//! # A hostile or damaged file
//!
//! The caller has checked the file's size and SHA-256 ([`crate::release`])
//! before it is read. The reader still takes nothing on trust: every
//! header's checksum is verified, every number is read as tar writes
//! numbers or refused, and what the file can make the reader do or keep is
//! bounded ([`limits`]). Nothing in it makes the reader panic: what is
//! wrong with it is an [`Error`]. The zstd stream's own checksum, where it
//! has one, is not verified: the SHA-256 covers it.
//!
//! Memory is the zstd stream's window, which the stream declares and
//! [`limits::WINDOW`] bounds, and under a mebibyte of buffers beside it.
//! Neither the installer nor any file in it is ever held whole.

use core::fmt;
use std::io::{self, Read};
use std::string::{String, ToString};
use std::vec;
use std::vec::Vec;

mod script;
mod tar;
#[cfg(test)]
#[path = "../../../../../verification/unit/libraries/nvidia/installer/tests.rs"]
mod tests;
mod zstd;

use tar::{Kind, Record};
use zstd::{Bytes, Stream};

/// The bounds on what an installer can make this reader do or keep. Each
/// is checked before the work it bounds is done.
pub mod limits {
    /// Bytes at the start of the file within which the script has to have
    /// said what [`Header`](super::Header) holds. The real script says it
    /// in its first twenty lines.
    pub const HEAD: usize = 64 * 1024;
    /// Bytes into the file at which the archive may start, at the most:
    /// the script and the `zstd` program it carries. In release 620.73.04
    /// the archive starts 160 393 bytes in.
    pub const SCRIPT: u64 = 4 * 1024 * 1024;
    /// Bytes of a value the script gives one of its variables.
    pub const VALUE: usize = 256;
    /// Bytes of a name in the archive, with its directories.
    pub const PATH: usize = 1024;
    /// Bytes of one of pax's extended headers, which carries a name or a
    /// size too long for tar's own header.
    pub const EXTENDED: usize = 8 * 1024;
    /// Bytes of the zstd stream's window, which the decoder keeps in
    /// memory. It is the most the `zstd` program decodes without being
    /// told to take more, so the most the installer's own script could
    /// unpack.
    pub const WINDOW: u64 = 128 * 1024 * 1024;
    /// Bytes of the archive, decompressed: headers and files together.
    pub const ARCHIVE: u64 = 8 * 1024 * 1024 * 1024;
}

/// What an installer's script says of the file it is in, in the variables
/// it sets in its first lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    /// `skip`: the line of the file, counted from one, on which the archive
    /// starts.
    pub skip: u32,
    /// `version_string`: the release's version, as NVIDIA writes it. The
    /// caller compares it with [`crate::release::Release::version`].
    pub version: String,
    /// `label`: what the file is, in words.
    pub label: String,
    /// `targetdir`: the directory the script would make and unpack into,
    /// one name with no `/`.
    pub target_directory: String,
}

/// What was in an installer that was read to the end of its archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// What the script said.
    pub header: Header,
    /// Regular files, each offered to the visitor.
    pub files: u64,
    /// Bytes of those files together.
    pub bytes: u64,
    /// Directories. None was offered.
    pub directories: u64,
    /// Symbolic links. None was offered or followed.
    pub symbolic_links: u64,
    /// Hard links: second names for files of the archive. None was offered,
    /// so a caller that needs every name of a file refuses an installer
    /// where this is not zero.
    pub hard_links: u64,
    /// Devices and FIFOs. None was offered.
    pub others: u64,
}

/// Why an installer was not read to its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The reader the installer comes from failed (how).
    Read(io::ErrorKind),
    /// The script does not set a variable that every installer of NVIDIA's
    /// sets, within its first [`limits::HEAD`] bytes (the variable).
    Unset(&'static str),
    /// The script sets a variable to what is no value for it: `skip` to
    /// what is no line number, or any of them to text a shell would have to
    /// expand, or to more than [`limits::VALUE`] bytes (the variable).
    Value(&'static str),
    /// The file ends before the line its script says the archive starts on
    /// (the line).
    NoArchive(u32),
    /// The archive would start more than [`limits::SCRIPT`] bytes into the
    /// file.
    ScriptTooLong,
    /// What starts on that line is not a zstd stream. makeself compresses
    /// in other ways too (gzip, xz), none of which is read.
    NotZstd,
    /// The zstd stream does not decode (why, in the decoder's words).
    Compression(String),
    /// The file, or the zstd stream in it, ends before the archive does.
    Truncated,
    /// A header of the archive fails its checksum (where the header is, in
    /// bytes into the archive).
    Checksum(u64),
    /// A header of the archive is not one tar writes (where it is, why).
    Header(u64, &'static str),
    /// The archive holds what this reader does not read, such as a sparse
    /// file (where its header is, what).
    Unsupported(u64, &'static str),
    /// A name in the archive is longer than [`limits::PATH`] bytes (where
    /// the header that carries it is).
    NameTooLong(u64),
    /// The archive names a file as no file inside it is named (where its
    /// header is, the name, why).
    Name(u64, String, &'static str),
    /// The archive is larger than [`limits::ARCHIVE`] bytes.
    TooLarge,
    /// The visitor stopped the unpacking (why, in its words).
    Stopped(String),
}

impl Error {
    /// An error for a visitor to stop the unpacking with, for a reason of
    /// its own: a file it could not write, an installer it does not want.
    pub fn stopped(why: impl fmt::Display) -> Error {
        Error::Stopped(why.to_string())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Read(how) => write!(f, "reading the installer failed: {how}"),
            Error::Unset(variable) => {
                write!(f, "the installer's script does not set `{variable}` where an installer of NVIDIA's does")
            }
            Error::Value(variable) => write!(f, "the installer's script sets `{variable}` to what is no value for it"),
            Error::NoArchive(line) => {
                write!(f, "the installer ends before its line {line}, where its script says its archive starts")
            }
            Error::ScriptTooLong => {
                write!(f, "the installer's archive would start more than {} bytes into the file", limits::SCRIPT)
            }
            Error::NotZstd => f.write_str("the installer's archive is not a zstd stream"),
            Error::Compression(why) => write!(f, "the installer's archive does not decompress: {why}"),
            Error::Truncated => f.write_str("the installer is cut short: it ends before its archive does"),
            Error::Checksum(at) => write!(f, "the header at byte {at} of the installer's archive fails its checksum"),
            Error::Header(at, why) => {
                write!(f, "the header at byte {at} of the installer's archive is not one tar writes: {why}")
            }
            Error::Unsupported(at, what) => {
                write!(f, "the installer's archive holds {what} (at byte {at}), which is not read")
            }
            Error::NameTooLong(at) => {
                write!(f, "a name in the installer's archive (at byte {at}) is longer than {} bytes", limits::PATH)
            }
            Error::Name(at, name, why) => {
                write!(f, "the installer's archive names a file '{name}' (at byte {at}), which {why}")
            }
            Error::TooLarge => write!(f, "the installer's archive is larger than {} bytes", limits::ARCHIVE),
            Error::Stopped(why) => write!(f, "unpacking the installer was stopped: {why}"),
        }
    }
}

impl std::error::Error for Error {}

/// For an [`Entry`]'s `read`, which is `std::io::Read`'s and so reports in
/// its terms: the error itself is inside, and comes back out of
/// `Error::from`.
impl From<Error> for io::Error {
    fn from(error: Error) -> io::Error {
        let kind = match error {
            Error::Read(kind) => kind,
            Error::Truncated => io::ErrorKind::UnexpectedEof,
            _ => io::ErrorKind::InvalidData,
        };
        io::Error::new(kind, error)
    }
}

/// For a visitor's `?`, on what it reads from an [`Entry`] and on what it
/// writes: an error of this reader's comes back as it was, and any other
/// stops the unpacking ([`Error::Stopped`]).
impl From<io::Error> for Error {
    fn from(error: io::Error) -> Error {
        match error.downcast::<Error>() {
            Ok(own) => own,
            Err(other) => Error::stopped(other),
        }
    }
}

/// A regular file of the archive, as the visitor is offered it: what it is
/// called, and its bytes through `std::io::Read`, which gives
/// [`size`](Entry::size) bytes and then ends. A visitor that wants the file
/// reads it; one that does not returns, and what it did not read is passed
/// over at the cost of decompressing it.
pub struct Entry<'a> {
    path: &'a str,
    size: u64,
    mode: u32,
    /// Bytes of the file the visitor has not read; the unpacking's own
    /// count, which it reads back when the visitor returns.
    left: &'a mut u64,
    archive: &'a mut dyn Bytes,
}

impl Entry<'_> {
    /// The file's path in the archive: the name the archive has for it,
    /// with its empty and `.` components dropped (`firmware/gsp_ga10x.bin`
    /// for `./firmware/gsp_ga10x.bin`). It is relative, has no `..`
    /// component and no control character, and is [`limits::PATH`] bytes at
    /// the most.
    pub fn path(&self) -> &str {
        self.path
    }

    /// The file's size, in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The file's permission bits, the low twelve of its mode as the
    /// archive has it: who may read, write and execute it (`0o755`), and
    /// the set-user-ID, set-group-ID and sticky bits, which the caller
    /// keeps or drops.
    pub fn mode(&self) -> u32 {
        self.mode
    }
}

impl Read for Entry<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let most = usize::try_from(*self.left).map_or(out.len(), |left| left.min(out.len()));
        let Some(out) = out.get_mut(..most).filter(|out| !out.is_empty()) else {
            return Ok(0);
        };
        let count = self.archive.bytes(out)?;
        *self.left = self.left.saturating_sub(count as u64);
        Ok(count)
    }
}

/// An installer whose script has been read and whose archive has not: the
/// place to refuse it by what it says it is ([`Installer::header`]) before
/// anything in it is offered.
pub struct Installer<R> {
    header: Header,
    archive: Stream<R>,
}

impl<R: Read> Installer<R> {
    /// Reads the script at the head of `installer`, up to the line its
    /// archive starts on, and the first bytes of the archive, which have to
    /// be a zstd stream's. `installer` is read from its first byte, in
    /// order, and needs no buffering of its own.
    pub fn open(installer: R) -> Result<Installer<R>, Error> {
        let (header, source) = script::open(installer)?;
        Ok(Installer { header, archive: Stream::open(source)? })
    }

    /// What the script says of the file.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Reads the archive to its end, offering `visit` each regular file in
    /// it, in the archive's order ([`Entry`]). Nothing else in the archive
    /// is offered, and nothing is written: what the module's overview says.
    ///
    /// The unpacking stops at the first error, the visitor's included
    /// ([`Error::stopped`], or `?` on what it reads and writes). Where the
    /// archive itself is at fault under an entry the visitor was reading,
    /// that error is the one returned, whatever the visitor made of it.
    pub fn unpack(self, mut visit: impl FnMut(Entry<'_>) -> Result<(), Error>) -> Result<Summary, Error> {
        let Installer { header, mut archive } = self;
        let mut summary =
            Summary { header, files: 0, bytes: 0, directories: 0, symbolic_links: 0, hard_links: 0, others: 0 };
        // What headers ahead of an entry say in place of its own: a long
        // name, a size.
        let mut said = tar::Said::default();
        loop {
            let at = archive.position();
            if at > limits::ARCHIVE {
                return Err(Error::TooLarge);
            }
            let mut block = [0; tar::BLOCK];
            archive.exact(&mut block)?;
            let Some(record) = Record::read(&block, at)? else {
                // Two blocks of zeroes end an archive. What follows them
                // (GNU tar fills its last record with more) is not read.
                let mut second = [0; tar::BLOCK];
                archive.exact(&mut second)?;
                if second.iter().any(|&byte| byte != 0) {
                    return Err(Error::Header(at, "it is one block of zeroes, where two end an archive"));
                }
                if !said.is_empty() {
                    return Err(Error::Header(
                        at,
                        "it ends the archive, where the entry a header before it names is due",
                    ));
                }
                return Ok(summary);
            };
            match record.kind {
                Kind::LongName => {
                    // The name and the zero byte that ends it.
                    let name = carried(&mut archive, record.size, limits::PATH + 1)?.ok_or(Error::NameTooLong(at))?;
                    said.long_name(&name, at)?;
                }
                Kind::LongLink => {
                    // A link's target is not looked at, links not being
                    // offered: it is passed over, whatever its length.
                    if record.size > limits::ARCHIVE.saturating_sub(archive.position()) {
                        return Err(Error::TooLarge);
                    }
                    archive.skip(record.size.saturating_add(tar::padding(record.size)))?;
                }
                Kind::Extended | Kind::Global => {
                    let records = carried(&mut archive, record.size, limits::EXTENDED)?
                        .ok_or(Error::Header(at, "its extended records are longer than this reader takes"))?;
                    if record.kind == Kind::Extended {
                        said.extended(&records, at)?;
                    } else {
                        tar::global(&records, at)?;
                    }
                }
                Kind::File | Kind::Directory | Kind::SymbolicLink | Kind::HardLink | Kind::Other => {
                    let size = said.size.take().unwrap_or(record.size);
                    let name = said.path.take().unwrap_or_else(|| record.name());
                    if name.len() > limits::PATH {
                        return Err(Error::NameTooLong(at));
                    }
                    // A file whose name ends in `/` is a directory, as tar
                    // wrote them before it had a kind for them.
                    let kind =
                        if record.kind == Kind::File && name.ends_with(b"/") { Kind::Directory } else { record.kind };
                    if kind != Kind::File {
                        if size != 0 {
                            return Err(Error::Header(at, "it gives a size to what holds no bytes"));
                        }
                        match kind {
                            Kind::Directory => summary.directories += 1,
                            Kind::SymbolicLink => summary.symbolic_links += 1,
                            Kind::HardLink => summary.hard_links += 1,
                            _ => summary.others += 1,
                        }
                        continue;
                    }
                    if size > limits::ARCHIVE.saturating_sub(archive.position()) {
                        return Err(Error::TooLarge);
                    }
                    let path = tar::path(&name).map_err(|why| Error::Name(at, name.escape_ascii().to_string(), why))?;
                    let mode = record.mode(at)?;
                    let mut left = size;
                    let visited = visit(Entry { path: &path, size, mode, left: &mut left, archive: &mut archive });
                    // The archive's own failure under the entry comes
                    // first, whatever the visitor made of it.
                    if let Some(failure) = archive.failure() {
                        return Err(failure);
                    }
                    visited?;
                    archive.skip(left.saturating_add(tar::padding(size)))?;
                    summary.files += 1;
                    summary.bytes = summary.bytes.saturating_add(size);
                }
            }
        }
    }
}

/// Unpacks `installer`: [`Installer::open`] and [`Installer::unpack`] in
/// one, for a caller that refuses nothing by the script's [`Header`] before
/// the first file is offered (the summary has it afterwards). One that
/// does, as the release's version is checked, opens the installer itself.
pub fn unpack<R: Read>(installer: R, visit: impl FnMut(Entry<'_>) -> Result<(), Error>) -> Result<Summary, Error> {
    Installer::open(installer)?.unpack(visit)
}

/// Reads what a header carries for the entry after it (a long name, pax's
/// records): `size` bytes, and the padding to the next block. `None` where
/// that is more than `limit` bytes, before any of it is read or kept.
fn carried<R: Read>(archive: &mut Stream<R>, size: u64, limit: usize) -> Result<Option<Vec<u8>>, Error> {
    let Some(length) = usize::try_from(size).ok().filter(|&length| length <= limit) else {
        return Ok(None);
    };
    let mut bytes = vec![0; length];
    archive.exact(&mut bytes)?;
    archive.skip(tar::padding(size))?;
    Ok(Some(bytes))
}
