// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Lists of SHA-256 checksums, in the form `sha256sum` writes and checks
//! (`sha256sum -c SHA256SUMS`): a file to a line, its checksum in
//! hexadecimal, two spaces, its name.
//!
//! A name is a path below the folder the list is in, as whoever checks
//! the list will have the files. A name with a backslash or a line break
//! in it is written as `sha256sum` writes it: the line begins with a
//! backslash, and in the name a backslash is `\\`, a line feed `\n` and a
//! carriage return `\r`.

use alloc::string::String;
use core::fmt::Write;

use sha2::{Digest, Sha256};

/// What a list of checksums is called.
pub const NAME: &str = "SHA256SUMS";
/// The most files of one list.
pub const MAX_FILES: usize = 1000;

/// A checksum being worked out, a piece of the file at a time.
#[derive(Default)]
pub struct Sum(Sha256);

impl Sum {
    pub fn new() -> Sum {
        Sum::default()
    }

    /// The next piece of the file.
    pub fn update(&mut self, piece: &[u8]) {
        self.0.update(piece);
    }

    /// The checksum of all the pieces.
    pub fn finish(self) -> [u8; 32] {
        self.0.finalize().into()
    }
}

/// The line of the list for the file `name` whose checksum is `sum`, with
/// its line feed.
pub fn line(sum: &[u8; 32], name: &str) -> String {
    let escaped = name.contains(['\\', '\n', '\r']);
    let mut line = String::with_capacity(sum.len() * 2 + name.len() + 4);
    if escaped {
        line.push('\\');
    }
    for byte in sum {
        // Writing to a `String` does not fail.
        let _ = write!(line, "{byte:02x}");
    }
    line.push_str("  ");
    for c in name.chars() {
        match c {
            '\\' => line.push_str("\\\\"),
            '\n' => line.push_str("\\n"),
            '\r' => line.push_str("\\r"),
            c => line.push(c),
        }
    }
    line.push('\n');
    line
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/files/sums/tests.rs"]
mod tests;
