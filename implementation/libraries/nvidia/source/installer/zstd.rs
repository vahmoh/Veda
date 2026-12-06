// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The zstd stream the installer's archive is in, decoded a block at a
//! time as the archive is read.
//!
//! A stream is one frame or more, with skippable frames among them, which
//! hold nothing of the archive; the `zstd` program reads them all as one,
//! and so does this. `ruzstd` decodes each frame, and keeps as many of the
//! last bytes it decoded as the frame's window says later ones may repeat:
//! that window is the memory an installer costs, and [`limits::WINDOW`]
//! bounds it before any of it is allocated.

use core::fmt;
use core::ops::RangeInclusive;
use std::io::{self, Read};
use std::string::{String, ToString};

use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder};

use super::script::Source;
use super::{Error, limits};

/// The four bytes a frame starts with, read as a little-endian number.
const FRAME: u32 = 0xFD2F_B528;
/// Those a skippable frame starts with; four bytes of its length follow,
/// little-endian, and then that many bytes of anything.
const SKIPPABLE: RangeInclusive<u32> = 0x184D_2A50..=0x184D_2A5F;

/// The archive as an [`Entry`](super::Entry) reads a file's bytes from it,
/// whatever the type of the reader the installer comes from.
pub(super) trait Bytes {
    /// Reads some of the archive's next bytes into `out`: at least one,
    /// where `out` has room for one.
    fn bytes(&mut self, out: &mut [u8]) -> io::Result<usize>;
}

/// The archive, decompressed as it is read.
pub(super) struct Stream<R> {
    source: Source<R>,
    decoder: FrameDecoder,
    /// Bytes of the archive read so far.
    position: u64,
    /// The first error reading met, kept for the unpacking to return where
    /// a visitor was told of it through `std::io::Read`.
    failure: Option<Error>,
}

impl<R: Read> Stream<R> {
    /// Starts on the stream at `source`'s next byte, which has to be a
    /// frame's first.
    pub fn open(source: Source<R>) -> Result<Stream<R>, Error> {
        let mut decoder = FrameDecoder::new();
        decoder.set_max_window_size(limits::WINDOW);
        let mut stream = Stream { source, decoder, position: 0, failure: None };
        match stream.frame(true) {
            Ok(true) => Ok(stream),
            Ok(false) => Err(Error::Truncated),
            Err(error) => Err(error),
        }
    }

    /// Bytes of the archive read so far.
    pub fn position(&self) -> u64 {
        self.position
    }

    /// The error that reading the archive met, where it met one.
    pub fn failure(&self) -> Option<Error> {
        self.failure.clone()
    }

    /// Reads some of the archive's next bytes into `out`: at least one,
    /// where `out` has room for one. The stream ending is an error, the
    /// archive being asked for no byte after its own end.
    pub fn read(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        let read = self.decoded(out);
        match &read {
            Ok(count) => self.position = self.position.saturating_add(*count as u64),
            Err(error) => {
                self.failure.get_or_insert_with(|| error.clone());
            }
        }
        read
    }

    /// Reads the archive's next bytes into the whole of `out`.
    pub fn exact(&mut self, mut out: &mut [u8]) -> Result<(), Error> {
        while !out.is_empty() {
            let count = self.read(out)?;
            out = core::mem::take(&mut out).get_mut(count..).unwrap_or_default();
        }
        Ok(())
    }

    /// Passes over the archive's next `count` bytes: decoded, as later
    /// bytes may repeat them, and dropped.
    pub fn skip(&mut self, mut count: u64) -> Result<(), Error> {
        let mut dropped = [0; 8 * 1024];
        while count > 0 {
            let most = usize::try_from(count).map_or(dropped.len(), |count| count.min(dropped.len()));
            let read = self.read(dropped.get_mut(..most).unwrap_or_default())?;
            count = count.saturating_sub(read as u64);
        }
        Ok(())
    }

    /// [`Stream::read`], without its bookkeeping.
    fn decoded(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            // What is decoded comes out once nothing later can repeat it:
            // a window behind the decoder, and all of it at a frame's end.
            if self.decoder.can_collect() > 0 {
                return match self.decoder.read(out) {
                    Ok(0) => Err(Error::Compression(String::from("the decoder gave none of what it had decoded"))),
                    Ok(count) => Ok(count),
                    Err(error) => Err(self.undecoded(error)),
                };
            }
            if self.decoder.is_finished() {
                if !self.frame(false)? {
                    return Err(Error::Truncated);
                }
            } else if let Err(error) =
                self.decoder.decode_blocks(&mut self.source, BlockDecodingStrategy::UptoBlocks(1))
            {
                return Err(self.undecoded(error));
            }
        }
    }

    /// Starts on the next frame of the stream, past any skippable ones:
    /// `false` where the file ends instead. What is there and is no frame
    /// is not zstd at all where it is the `first` thing of the stream, and
    /// damage after that.
    fn frame(&mut self, first: bool) -> Result<bool, Error> {
        loop {
            if self.source.buffered()?.is_empty() {
                return Ok(false);
            }
            let mut magic = [0; 4];
            self.raw(&mut magic)?;
            let number = u32::from_le_bytes(magic);
            if number == FRAME {
                // The decoder reads the frame's header from its first byte.
                let header = magic.as_slice().chain(&mut self.source);
                return match self.decoder.reset(header) {
                    Ok(()) => Ok(true),
                    Err(error) => Err(self.undecoded(error)),
                };
            }
            if !SKIPPABLE.contains(&number) {
                return Err(if first {
                    Error::NotZstd
                } else {
                    Error::Compression(String::from("what follows a frame of the stream is not another"))
                });
            }
            let mut length = [0; 4];
            self.raw(&mut length)?;
            let mut left = u64::from(u32::from_le_bytes(length));
            while left > 0 {
                let buffered = self.source.buffered()?.len();
                if buffered == 0 {
                    return Err(Error::Truncated);
                }
                let count = usize::try_from(left).map_or(buffered, |left| left.min(buffered));
                self.source.consume(count);
                left = left.saturating_sub(count as u64);
            }
        }
    }

    /// Reads the file's next bytes, as they are, into the whole of `out`.
    fn raw(&mut self, out: &mut [u8]) -> Result<(), Error> {
        match self.source.read_exact(out) {
            Ok(()) => Ok(()),
            Err(error) => Err(self.undecoded(error)),
        }
    }

    /// Why decoding stopped: the file could not be read, or ended, or
    /// neither, and then what it holds is at fault (`why`, as the decoder
    /// says it).
    fn undecoded(&self, why: impl fmt::Display) -> Error {
        if let Some(how) = self.source.failure() {
            Error::Read(how)
        } else if self.source.starved() {
            Error::Truncated
        } else {
            Error::Compression(why.to_string())
        }
    }
}

impl<R: Read> Bytes for Stream<R> {
    fn bytes(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.read(out).map_err(io::Error::from)
    }
}
