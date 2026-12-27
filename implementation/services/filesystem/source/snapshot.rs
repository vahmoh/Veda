// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The snapshot of `/home` that versions of Veda up to 0.2 kept on the home
//! disk. This version reads it once, to move the home to its own format
//! ([`crate::moving`]).
//!
//! A snapshot is a sequence of records, little-endian, strings as their
//! length (`u32`) and bytes:
//!
//! * for each sample the system image had ([`R_KNOWN_SAMPLE`]), its path
//!   there, so that samples the user deleted stay deleted, while samples
//!   added to the system image later still appear;
//! * then every directory and file of `/home`, parents before children: a
//!   directory ([`R_DIR`]: its path, such as `home/user/Music`, and
//!   modification time), a file ([`R_FILE`]: path, time, and its contents
//!   as a `u32` length and bytes), or a file that still had a sample's
//!   contents ([`R_SAMPLE_FILE`]: path, time, and the sample's path in the
//!   system image, rather than a copy).
//!
//! It is read as a stream ([`read`]), never whole in memory.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use proto::fs::{FsError, MAX_PATH};

use crate::HOME;
use crate::paths::MAX_NAME;

/// A directory.
pub const R_DIR: u8 = 1;
/// A file and its contents.
pub const R_FILE: u8 = 2;
/// A file whose contents are a sample in the system image.
pub const R_SAMPLE_FILE: u8 = 3;
/// A sample that existed when the snapshot was taken.
pub const R_KNOWN_SAMPLE: u8 = 4;
/// Bytes of a file handed on at once, at the most.
const PIECE: usize = 256 << 10;

/// Where snapshot records come from.
pub trait Source {
    /// Fills `buf` with the next bytes; `false` if they cannot be had.
    fn read(&mut self, buf: &mut [u8]) -> bool;
}

impl Source for &[u8] {
    fn read(&mut self, buf: &mut [u8]) -> bool {
        let Some((head, rest)) = self.split_at_checked(buf.len()) else { return false };
        buf.copy_from_slice(head);
        *self = rest;
        true
    }
}

/// Why a snapshot was not read to its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    /// It ends inside a record, or its disk failed to give it.
    Truncated,
    /// A record is not one that Veda wrote.
    Malformed,
    /// Whoever reads it could not go on.
    Stopped(FsError),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Truncated => f.write_str("it is cut short"),
            ReadError::Malformed => f.write_str("it holds a record of no known kind"),
            ReadError::Stopped(error) => write!(f, "{error}"),
        }
    }
}

impl From<FsError> for ReadError {
    fn from(error: FsError) -> ReadError {
        ReadError::Stopped(error)
    }
}

/// Who a snapshot is read for. Times are in nanoseconds of local time since
/// 1970, paths the names from the root on.
pub trait Records {
    /// A sample that the home was given, by its path in the system image.
    fn known_sample(&mut self, sample: &str) -> Result<(), FsError>;
    fn directory(&mut self, path: &[&str], modified: i64) -> Result<(), FsError>;
    /// A file, whose `size` bytes come next ([`contents`](Self::contents)).
    fn file(&mut self, path: &[&str], modified: i64, size: u64) -> Result<(), FsError>;
    /// The next bytes of that file.
    fn contents(&mut self, bytes: &[u8]) -> Result<(), FsError>;
    /// A file that has a sample's contents.
    fn sample_file(&mut self, path: &[&str], modified: i64, sample: &str) -> Result<(), FsError>;
}

/// Reads `len` bytes of records from `src`.
struct Reader<'a> {
    src: &'a mut dyn Source,
    left: u64,
}

impl Reader<'_> {
    fn fill(&mut self, buf: &mut [u8]) -> Result<(), ReadError> {
        if buf.len() as u64 > self.left || !self.src.read(buf) {
            return Err(ReadError::Truncated);
        }
        self.left -= buf.len() as u64;
        Ok(())
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], ReadError> {
        let mut bytes = [0; N];
        self.fill(&mut bytes)?;
        Ok(bytes)
    }

    fn u32(&mut self) -> Result<u32, ReadError> {
        self.array().map(u32::from_le_bytes)
    }

    /// A path, of the system image or of `/home`.
    fn string(&mut self) -> Result<String, ReadError> {
        let len = self.u32()? as usize;
        if len as u64 > self.left {
            return Err(ReadError::Truncated);
        }
        if len > MAX_PATH {
            return Err(ReadError::Malformed);
        }
        let mut bytes = alloc::vec![0; len];
        self.fill(&mut bytes)?;
        String::from_utf8(bytes).map_err(|_| ReadError::Malformed)
    }
}

/// The names in a record's path, which is one in `/home`.
fn names(path: &str) -> Option<Vec<&str>> {
    let names: Vec<&str> = path.split('/').collect();
    let is_name = |name: &&str| !matches!(*name, "" | "." | "..") && name.len() <= MAX_NAME && !name.contains('\0');
    (names.first() == Some(&HOME) && names.iter().all(is_name)).then_some(names)
}

/// Reads the `len` bytes of a snapshot that `src` gives, and hands each
/// record to `to`.
pub fn read(src: &mut dyn Source, len: u64, to: &mut dyn Records) -> Result<(), ReadError> {
    let mut reader = Reader { src, left: len };
    let mut piece = Vec::new();
    while reader.left > 0 {
        let [kind] = reader.array()?;
        let path = reader.string()?;
        if kind == R_KNOWN_SAMPLE {
            to.known_sample(&path)?;
            continue;
        }
        let modified = i64::from_le_bytes(reader.array()?);
        let names = names(&path).ok_or(ReadError::Malformed)?;
        match kind {
            R_DIR => to.directory(&names, modified)?,
            R_FILE => {
                let mut left = reader.u32()? as usize;
                if left as u64 > reader.left {
                    return Err(ReadError::Truncated);
                }
                to.file(&names, modified, left as u64)?;
                while left > 0 {
                    piece.resize(left.min(PIECE), 0);
                    reader.fill(&mut piece)?;
                    to.contents(&piece)?;
                    left -= piece.len();
                }
            }
            R_SAMPLE_FILE => to.sample_file(&names, modified, &reader.string()?)?,
            _ => return Err(ReadError::Malformed),
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/filesystem/snapshot/tests.rs"]
pub mod tests;
