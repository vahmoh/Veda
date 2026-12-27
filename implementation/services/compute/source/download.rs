// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A large file read as it arrives, which goes on from where it stopped.
//!
//! NVIDIA's installer is some four hundred megabytes, more than the
//! service holds in memory and more than many connections carry in one
//! go. [`Download`] reads it through `std::io::Read`, for the installer's
//! reader to unpack as it comes, and behind that:
//!
//! - **goes on** when the connection fails or the server stops sending:
//!   it asks the server again for what follows the bytes it has
//!   ([`Origin::open`]), a few times in a row and each after a longer
//!   pause, the count starting again whenever bytes arrive. Nothing is
//!   fetched twice, and nothing is skipped: a server that cannot send the
//!   rest of a file ends the download.
//! - **takes only what was published**: never more bytes than the file's
//!   published size, and a server that offers a file of another size is
//!   refused before a byte of it is used.
//! - **computes the SHA-256** of what it hands out, as it hands it out:
//!   [`Download::verified`] says at the end whether the whole file, to
//!   its last byte, is the one that was published. Until then what was
//!   read is unverified, and its reader treats it so.

use std::io;

use sha2::{Digest, Sha256};

/// How many times in a row a download is taken up again without a byte
/// arriving in between.
pub const TRIES: u32 = 6;

/// Why bytes did not come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// In words, for people.
    pub what: String,
    /// Asking again will not help: the server has no such file, or does
    /// not send the rest of one.
    pub lasting: bool,
}

impl Problem {
    /// One that may pass: the connection failed, the server was slow.
    pub fn passing(what: impl Into<String>) -> Problem {
        Problem { what: what.into(), lasting: false }
    }

    /// One that will not.
    pub fn lasting(what: impl Into<String>) -> Problem {
        Problem { what: what.into(), lasting: true }
    }
}

/// Where a file is fetched from.
pub trait Origin {
    type Body: Body;

    /// Asks for the file from its byte `from` on.
    fn open(&mut self, from: u64) -> Result<Self::Body, Problem>;

    /// Waits before asking again, for the `attempt`-th time in a row
    /// (from 1).
    fn pause(&mut self, attempt: u32);
}

/// A file being sent, from some byte on.
pub trait Body {
    /// How many bytes are to come, where the server said.
    fn length(&self) -> Option<u64>;

    /// Some of them; `Ok(0)` when the server has sent all it will.
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Problem>;
}

/// A file of `size` bytes being fetched from an [`Origin`].
pub struct Download<O: Origin, T: FnMut(u64)> {
    origin: O,
    body: Option<O::Body>,
    size: u64,
    taken: u64,
    hash: Sha256,
    /// Times in a row it was taken up again with no byte since.
    tries: u32,
    /// Why it ended, if it did before its end.
    problem: Option<String>,
    /// Told how many bytes have arrived, as they do.
    told: T,
}

impl<O: Origin, T: FnMut(u64)> Download<O, T> {
    /// A download of a file published with `size` bytes; `told` hears how
    /// many have arrived.
    pub fn new(origin: O, size: u64, told: T) -> Download<O, T> {
        Download { origin, body: None, size, taken: 0, hash: Sha256::new(), tries: 0, problem: None, told }
    }

    /// A download that goes on from an earlier one: the file's first
    /// `taken` bytes are kept already, and `hash` is the SHA-256 of them
    /// so far, which whoever kept them computed by reading them back. The
    /// server is asked for what follows, and [`Download::verified`]
    /// speaks of the whole file all the same.
    pub fn resumed(origin: O, size: u64, taken: u64, hash: Sha256, told: T) -> Download<O, T> {
        Download { origin, body: None, size, taken: taken.min(size), hash, tries: 0, problem: None, told }
    }

    /// The bytes that have arrived.
    pub fn taken(&self) -> u64 {
        self.taken
    }

    /// Why the download ended before the file did, in words; `None` if it
    /// did not.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Takes note of `problem` and waits before another try, or ends the
    /// download for good if it is lasting or one too many.
    fn failed(&mut self, problem: Problem) -> io::Result<()> {
        self.body = None;
        if problem.lasting || self.tries >= TRIES {
            self.problem = Some(problem.what.clone());
            return Err(io::Error::other(problem.what));
        }
        self.tries += 1;
        self.origin.pause(self.tries);
        Ok(())
    }

    /// Reads to the file's end what its reader left unread (an archive
    /// ends before its file does), then says whether all of it is the
    /// file published with `sha256`: `Err` in words otherwise.
    pub fn verified(mut self, sha256: &[u8; 32]) -> Result<(), String> {
        let mut rest = [0u8; 16 * 1024];
        loop {
            match io::Read::read(&mut self, &mut rest) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        if self.taken != self.size {
            return Err(format!("{} bytes arrived of {}", self.taken, self.size));
        }
        if self.hash.finalize().as_slice() != sha256 {
            return Err("its SHA-256 is not the one published".into());
        }
        Ok(())
    }
}

impl<O: Origin, T: FnMut(u64)> io::Read for Download<O, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(problem) = &self.problem {
            return Err(io::Error::other(problem.clone()));
        }
        let left = self.size - self.taken;
        let room = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let Some(buf) = buf.get_mut(..room).filter(|buf| !buf.is_empty()) else { return Ok(0) };
        loop {
            let mut body = match self.body.take() {
                Some(body) => body,
                None => match self.origin.open(self.taken) {
                    // A file of another size is another file.
                    Ok(body) if body.length().is_some_and(|length| length != left) => {
                        self.failed(Problem::lasting(
                            "the file the server offers is not the size of the one published",
                        ))?;
                        continue;
                    }
                    Ok(body) => body,
                    Err(problem) => {
                        self.failed(problem)?;
                        continue;
                    }
                },
            };
            match body.read(buf) {
                Ok(0) => self.failed(Problem::passing("the server ended the file early"))?,
                Ok(n) => {
                    let n = n.min(buf.len());
                    self.body = Some(body);
                    self.tries = 0;
                    self.taken += n as u64;
                    self.hash.update(buf.get(..n).unwrap_or_default());
                    (self.told)(self.taken);
                    return Ok(n);
                }
                Err(problem) => self.failed(problem)?,
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/compute/download/tests.rs"]
mod tests;
