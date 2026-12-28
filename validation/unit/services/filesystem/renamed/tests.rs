// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::renamed`.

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
            [Moved { from: "netd", to: "network", result: Err(FsError::Exists) }, moved("packages", "package-manager")]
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
