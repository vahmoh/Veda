// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `files` — working with files in Veda applications.
//!
//! * [`path`]: absolute, `/`-separated paths as the VFS uses them —
//!   normalising, resolving against a working directory and `~`, joining and
//!   splitting, the read-only system image, shell wildcards, natural name
//!   order and free names for new files — and the home of the account the
//!   program runs as, with its well-known places ([`path::places`]).
//! * [`kind`]: what a file is, judged by its extension, and the application
//!   that opens it by default. This is the one association table of the
//!   system: Files, the Terminal's `open`, the desktop's icons and the
//!   pickers of Photos, Music and Settings all ask it.
//! * [`format`]: sizes and modification times for people.
//! * [`fs`]: a convenient client of the VFS service — whole-file reads
//!   (copied, bounded or mapped) and writes, appends, listings of any size,
//!   links and permission bits, atomic replacement, copies, moves and
//!   removals of whole trees with their progress, packing into an archive
//!   and lists of checksums, every call with a deadline; and whether a
//!   file is still as it was ([`fs::Stamp`]).
//! * [`zip`]: writing ZIP archives, a piece at a time.
//! * [`sums`]: lists of SHA-256 checksums, as `sha256sum` writes and
//!   checks them.
//! * [`trash`]: the Trash of each home, where deleted items wait to be
//!   restored or deleted for good (freedesktop.org's layout, in
//!   `~/.local/share/Trash`).
//! * [`thumbs`] (feature `thumbnails`): image thumbnails made on a background
//!   thread.
//!
//! `path`, `kind`, `format`, `zip` and `sums`, the info records of `trash`
//! and the walks of `fs`, are pure and unit-tested on the host.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod format;
pub mod fs;
pub mod kind;
pub mod path;
pub mod sums;
#[cfg(feature = "thumbnails")]
pub mod thumbs;
pub mod trash;
pub mod zip;

pub use fs::{Error, Fs, MappedFile, Progress, Stamp};
pub use kind::{App, FileKind, default_app, file_kind};
pub use path::home;
