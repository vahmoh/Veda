// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Paths, as the names they are made of.
//!
//! No path is longer than [`MAX_PATH`], so that a message holds any.

use alloc::vec::Vec;

use proto::fs::{FsError, MAX_PATH};

/// The longest name of a file or directory, in bytes.
pub const MAX_NAME: usize = 255;

/// Splits a path into its names: empty ones and `.` dropped, `..` going up
/// (never above the root). Names longer than [`MAX_NAME`] bytes or holding
/// NUL, which POSIX programs could not name, and paths longer than
/// [`MAX_PATH`] are `Invalid`.
pub fn components(path: &str) -> Result<Vec<&str>, FsError> {
    let mut out: Vec<&str> = Vec::new();
    for name in path.split('/') {
        match name {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            name if name.len() > MAX_NAME || name.contains('\0') => return Err(FsError::Invalid),
            name => out.push(name),
        }
    }
    if length(&out) > MAX_PATH {
        return Err(FsError::Invalid);
    }
    Ok(out)
}

/// The length of the path made of these names (`/a/b` for `["a", "b"]`).
pub fn length(names: &[&str]) -> usize {
    names.iter().map(|name| name.len() + 1).sum()
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/filesystem/paths/tests.rs"]
mod tests;
