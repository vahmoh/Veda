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
mod tests {
    use super::*;
    use alloc::vec;

    use crate::home::Home;
    use crate::setup::NoDisk;

    /// Calls `test` with a home as a system before the renaming left it: the
    /// firewall's settings, what is installed (and its files in
    /// `/home/packages`, the other `packages`), and the agent's directory,
    /// whose service kept its name.
    fn with_home_before(test: impl Fn(&mut Setup)) {
        let mut home = Home::format(1000, [1; 16], 0).unwrap().0;
        let mut home = Setup::new(&mut home, &NoDisk, 0);
        for (path, bytes) in [
            (&["home", ".private", "netd", "firewall"][..], &b"settings"[..]),
            (&["home", ".private", "packages", "installed.json"], b"{}"),
            (&["home", ".private", "packages", "indexes", "system"], b"index"),
            (&["home", ".private", "agent", "memory.json"], b"[]"),
            (&["home", "packages", "bin", "hello"], b"program"),
        ] {
            home.write(path, bytes).unwrap();
        }
        test(&mut home);
    }

    fn moved(from: &'static str, to: &'static str) -> Moved {
        Moved { from, to, result: Ok(()) }
    }

    #[test]
    fn old_directories_take_their_services_new_names() {
        with_home_before(|home| {
            assert_eq!(move_private(home), [moved("netd", "network"), moved("packages", "package-manager")]);
            for (path, bytes) in [
                (&["home", ".private", "network", "firewall"][..], &b"settings"[..]),
                (&["home", ".private", "package-manager", "installed.json"], b"{}"),
                (&["home", ".private", "package-manager", "indexes", "system"], b"index"),
                // What is not a renamed service's stays where it is.
                (&["home", ".private", "agent", "memory.json"], b"[]"),
                (&["home", "packages", "bin", "hello"], b"program"),
            ] {
                assert_eq!(home.read(path).unwrap(), bytes);
            }
            assert_eq!(home.find(&["home", ".private", "netd"]), Ok(None));
            assert_eq!(home.find(&["home", ".private", "packages"]), Ok(None));
            // Moved once, they stay moved.
            assert_eq!(move_private(home), []);
        });
    }

    #[test]
    fn nothing_with_a_new_name_already_is_lost() {
        with_home_before(|home| {
            // The network service saved settings of its own on a start before
            // the move; the package manager only made its directory.
            home.write(&["home", ".private", "network", "firewall"], b"newer").unwrap();
            home.make_directory(&["home", ".private", "package-manager"]).unwrap();
            assert_eq!(
                move_private(home),
                [
                    Moved { from: "netd", to: "network", result: Err(FsError::Exists) },
                    moved("packages", "package-manager")
                ]
            );
            assert_eq!(home.read(&["home", ".private", "network", "firewall"]).unwrap(), b"newer");
            assert_eq!(home.read(&["home", ".private", "netd", "firewall"]).unwrap(), b"settings");
            assert_eq!(home.read(&["home", ".private", "package-manager", "installed.json"]).unwrap(), b"{}");
        });
        // A file with a new name is something too.
        with_home_before(|home| {
            home.write(&["home", ".private", "network"], &[1]).unwrap();
            assert_eq!(move_private(home)[0].result, Err(FsError::Exists));
            assert_eq!(home.read(&["home", ".private", "network"]), Ok(vec![1]));
        });
    }
}
