// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `text` — the text editing model behind the Text Editor.
//!
//! * [`Buffer`]: text as lines, addressed by [`Pos`] (line, byte column);
//!   insertion, deletion, word boundaries and search.
//! * [`Document`]: a buffer with a [`Selection`], editing commands
//!   (typing, deletion, indentation, comments, line moves, replace) and
//!   grouped undo/redo, plus modification tracking and a record of the
//!   lines edits changed ([`LineChange`]).
//! * [`Search`]: what is looked for in a document, and where it is.
//! * [`Layout`]: soft-wrap layout of a buffer into visual rows on a
//!   monospace grid, with hit testing and vertical cursor movement; a
//!   document's is kept up to date line by line.
//! * [`highlight`]: incremental syntax highlighting for a few languages.
//!
//! The crate is pure logic without I/O, so all of it is unit-tested on the
//! host (`cargo test -p text`).

#![no_std]

extern crate alloc;

#[cfg(test)]
extern crate std;

mod buffer;
mod document;
pub mod highlight;
mod layout;
mod search;

pub use buffer::{Buffer, LineEnding, Pos};
pub use document::{Document, LineChange, Motion, Selection};
pub use layout::{Layout, Row, char_width, display_col};
pub use search::Search;
