// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Private directories under the old names of services that were renamed
//! (`netd` is `network` now, `packages` is `package-manager`). A home made
//! before keeps the firewall's settings in `/home/.private/netd` and what
//! is installed in `/home/.private/packages`, which only a service of that
//! name may reach, and none has the name any more. As the file system
//! starts, before any service reaches `/home`, each moves to its service's
//! new name ([`move_private`]).
//!
//! A directory moves only where nothing is lost: the new name is free, or
//! an empty directory has it (its service made it on a start before this
//! move was made). Otherwise both stay as they are. The move is a change
//! to `/home` like any other: until the home disk keeps it, the next start
//! makes it again.

use alloc::vec::Vec;

use proto::fs::FsError;

use crate::HOME;
use crate::access::PRIVATE;
use crate::home::{Kind, Stop};
use crate::setup::Setup;

/// The services renamed: each one's old name, and its new one.
pub const RENAMED: [(&str, &str); 2] = [("netd", "network"), ("packages", "package-manager")];

/// A renamed service's old private directory, and what became of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moved {
    /// The service's old name.
    pub from: &'static str,
    /// Its new name.
    pub to: &'static str,
    /// Whether the directory has the new name now; if not, why (`Exists`:
    /// what has the new name holds something that would be lost).
    pub result: Result<(), FsError>,
}

/// Moves the old private directories that a home has to their services' new
/// names, in [`RENAMED`]'s order: each that was there, moved or not.
pub fn move_private(home: &mut Setup) -> Vec<Moved> {
    let mut found = Vec::new();
    let Ok(Some((private, Kind::Directory))) = home.find(&[HOME, PRIVATE]) else { return found };
    for (from, to) in RENAMED {
        if let Ok(Some(_)) = home.find(&[HOME, PRIVATE, from]) {
            // An empty directory with the new name gives way; anything else
            // with it stays, and so does the old directory. (No service has
            // started yet, so nothing has it open.)
            let result = home.run(|operation| match operation.rename((private, from), (private, to), true, false) {
                Err(Stop::Failed(FsError::NotEmpty | FsError::NotDir | FsError::IsDir)) => Err(FsError::Exists.into()),
                result => result,
            });
            found.push(Moved { from, to, result });
        }
    }
    found
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/filesystem/renamed/tests.rs"]
mod tests;
