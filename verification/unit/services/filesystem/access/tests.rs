// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::access`.

use super::*;
use crate::USER;

const AGENT: Client = Client { service: true, name: "agent", home: None };
const SHELL: Client = Client { service: true, name: "shell", home: None };
const APP: Client = Client { service: false, name: "agent", home: Some(USER) };
const ALICE: Client = Client { service: false, name: "files", home: Some("alice") };

#[test]
fn private_directories_are_their_services_alone() {
    let key = [HOME, PRIVATE, "agent", "key"];
    assert!(AGENT.may_reach(&key) && AGENT.may_reach(&[HOME, PRIVATE]));
    assert!(!SHELL.may_reach(&key) && SHELL.may_reach(&[HOME, PRIVATE]));
    // An application named like the service, or the service once it
    // has renounced its access, is an application there.
    let renounced = AGENT.renounced();
    for c in [APP, renounced] {
        assert!(!c.may_reach(&key) && !c.may_reach(&[HOME, PRIVATE, "agent"]) && !c.may_reach(&[HOME, PRIVATE]));
        assert!(c.may_reach(&[HOME, USER, PRIVATE]) && c.may_reach(&[HOME]) && c.may_reach(&[]));
    }
    // Listings show each its own.
    assert!(AGENT.sees(&[HOME], PRIVATE) && !APP.sees(&[HOME], PRIVATE) && APP.sees(&[HOME], USER));
    assert!(AGENT.sees(&[HOME, PRIVATE], "agent") && !AGENT.sees(&[HOME, PRIVATE], "shell"));
    assert!(!APP.sees(&[HOME, PRIVATE], "agent"));
    assert!(APP.sees(&[HOME, USER], PRIVATE));
}

/// Links lead a service as far as whoever may have made them could go,
/// and an application as far as it could go by itself.
#[test]
fn links_lead_no_one_too_far() {
    let led = |client: Client<'static>, links: &[&[&str]], to: &[&str]| {
        let leader = links.iter().fold(None, |leader, link| Some(Leader::after(leader, link))).unwrap();
        client.led_by(&leader).may_reach(to)
    };
    let (mine, tmp, packages) = ([HOME, "alice", "link"], [TMP, "link"], [HOME, PACKAGES, "link"]);
    let secret = [HOME, PRIVATE, "agent", "key"];
    let bobs = [HOME, "bob", "diary"];
    // From a home: what that account's programs reach.
    assert!(led(AGENT, &[&mine], &[HOME, "alice", "notes"]));
    assert!(led(AGENT, &[&mine], &[TMP, "x"]) && led(AGENT, &[&mine], &packages));
    assert!(!led(AGENT, &[&mine], &bobs) && !led(AGENT, &[&mine], &secret));
    // From where anyone may have made it: no home.
    for link in [&tmp[..], &packages, &["link"]] {
        assert!(!led(AGENT, &[link], &bobs) && !led(AGENT, &[link], &secret));
        assert!(led(AGENT, &[link], &[TMP, "x"]));
        // Nor does one that follows lead on from there.
        assert!(!led(AGENT, &[link, &mine], &[HOME, "alice", "notes"]));
    }
    assert!(!led(AGENT, &[&mine, &tmp], &[HOME, "alice", "notes"]));
    // Its own lead it anywhere, and take nothing back.
    assert!(led(AGENT, &[&secret], &bobs) && led(AGENT, &[&secret], &secret));
    assert!(!led(AGENT, &[&mine, &secret], &bobs));
    // What only one service changes, no link changes for it.
    const PACKAGER: Client = Client { service: true, name: INSTALLER, home: None };
    let leader = Leader::after(None, &tmp);
    assert!(PACKAGER.may_change(&packages) && !PACKAGER.led_by(&leader).may_change(&packages));
    // An application.
    for link in [&mine[..], &tmp, &packages] {
        assert!(led(ALICE, &[link], &[HOME, "alice", "notes"]) && !led(ALICE, &[link], &bobs));
    }
}

/// What a service does not keep is its own as what it keeps is.
#[test]
fn private_directories_in_tmp_are_their_services_alone() {
    const COMPUTE: Client = Client { service: true, name: "compute", home: None };
    let file = [TMP, PRIVATE, "compute", "driver", "620.73.04", "lib", "libcuda.so.620.73.04"];
    assert!(COMPUTE.may_reach(&file) && COMPUTE.may_reach(&[TMP, PRIVATE]) && COMPUTE.may_change(&file));
    assert!(
        !AGENT.may_reach(&file) && !AGENT.may_reach(&[TMP, PRIVATE, "compute"]) && AGENT.may_reach(&[TMP, PRIVATE])
    );
    // An application, one named like the service, and the service once
    // it has renounced its access reach none of it, and are not shown it.
    let named = Client { service: false, name: "compute", home: Some(USER) };
    for c in [APP, ALICE, named, COMPUTE.renounced()] {
        assert!(!c.may_reach(&file) && !c.may_reach(&[TMP, PRIVATE, "compute"]) && !c.may_reach(&[TMP, PRIVATE]));
        assert!(!c.sees(&[TMP], PRIVATE) && !c.sees(&[TMP, PRIVATE], "compute"));
        // The rest of /tmp is everyone's, a `.private` deeper in it too.
        assert!(c.may_reach(&[TMP]) && c.may_reach(&[TMP, "x", PRIVATE]) && c.sees(&[TMP], "x"));
    }
    assert!(COMPUTE.sees(&[TMP], PRIVATE) && COMPUTE.sees(&[TMP, PRIVATE], "compute"));
    assert!(AGENT.sees(&[TMP], PRIVATE) && !AGENT.sees(&[TMP, PRIVATE], "compute"));
    // It stays where the guard looks for it, and is lent to no one.
    for c in [COMPUTE, APP, Client { service: true, name: ACCOUNTS, home: None }] {
        assert!(c.keeps(&[TMP, PRIVATE]) && !c.keeps(&[TMP, PRIVATE, "compute"]) && !c.keeps(&[TMP, "x"]));
    }
    assert!(unlendable(&[TMP, PRIVATE]) && !unlendable(&[TMP, PRIVATE, "compute"]) && !unlendable(&[TMP]));
    assert!(unlendable(&[HOME, PRIVATE]) && unlendable(&[HOME, USER]) && !unlendable(&[HOME, USER, "x"]));
}

/// What a build of the system has for one service is that service's alone;
/// the rest of the system image is everyone's to read.
#[test]
fn private_directories_of_the_system_image_are_their_services_alone() {
    let key = [SYSTEM, PRIVATE, "agent", "anthropic-key"];
    assert!(AGENT.may_reach(&key) && AGENT.may_reach(&[SYSTEM, PRIVATE]) && AGENT.may_reach(&key[..3]));
    assert!(!SHELL.may_reach(&key) && !SHELL.may_reach(&key[..3]) && SHELL.may_reach(&[SYSTEM, PRIVATE]));
    // An application, one named like the service, and the service once it
    // has renounced its access (the agent's connection for people's files).
    for c in [APP, ALICE, AGENT.renounced()] {
        assert!(!c.may_reach(&key) && !c.may_reach(&key[..3]) && !c.may_reach(&[SYSTEM, PRIVATE]));
        assert!(!c.sees(&[SYSTEM], PRIVATE) && !c.sees(&[SYSTEM, PRIVATE], "agent"));
        assert!(c.may_reach(&[SYSTEM]) && c.may_reach(&[SYSTEM, "bin", "agent"]) && c.sees(&[SYSTEM], "bin"));
        assert!(c.may_reach(&[SYSTEM, "x", PRIVATE]) && c.sees(&[SYSTEM, "x"], PRIVATE));
    }
    assert!(AGENT.sees(&[SYSTEM], PRIVATE) && AGENT.sees(&[SYSTEM, PRIVATE], "agent"));
    assert!(SHELL.sees(&[SYSTEM], PRIVATE) && !SHELL.sees(&[SYSTEM, PRIVATE], "agent"));
    // Nor does a link lead the service there that anyone else may have made.
    for link in [&[TMP, "link"][..], &[HOME, "alice", "link"], &[HOME, PACKAGES, "link"]] {
        assert!(!AGENT.led_by(&Leader::after(None, link)).may_reach(&key), "{link:?}");
    }
    assert!(unlendable(&[SYSTEM, PRIVATE]) && !unlendable(&[SYSTEM]) && !unlendable(&[SYSTEM, "bin"]));
}

#[test]
fn each_accounts_home_is_its_own() {
    let mine = [HOME, "alice", "Documents", "notes.txt"];
    let theirs = [HOME, USER, "Documents", "notes.txt"];
    assert!(ALICE.may_reach(&mine) && ALICE.may_reach(&[HOME, "alice"]));
    assert!(!ALICE.may_reach(&theirs) && !ALICE.may_reach(&[HOME, USER]));
    assert!(APP.may_reach(&theirs) && !APP.may_reach(&mine));
    // Nor anything else of /home but the packages: a Linux root left
    // there, a home kept after its account went, one to come.
    for elsewhere in ["linux", "bob", "alice2", "alicex", ".", ""] {
        assert!(!ALICE.may_reach(&[HOME, elsewhere, "x"]), "{elsewhere}");
        assert!(!ALICE.sees(&[HOME], elsewhere), "{elsewhere}");
    }
    assert!(ALICE.may_reach(&[HOME, PACKAGES, "bin", "hello"]) && ALICE.sees(&[HOME], PACKAGES));
    // Listings of /home show an account its own home alone.
    assert!(ALICE.sees(&[HOME], "alice") && !ALICE.sees(&[HOME], USER) && !ALICE.sees(&[HOME], PRIVATE));
    // What is not in /home is everyone's still.
    assert!(ALICE.may_reach(&[TMP, "x"]) && ALICE.may_reach(&[HOME]) && ALICE.may_reach(&[]));
    // The system services reach every home, and see each, a service that
    // renounced its private directory too.
    for c in [AGENT, SHELL, AGENT.renounced()] {
        assert!(c.may_reach(&mine) && c.may_reach(&theirs) && c.sees(&[HOME], "alice") && c.sees(&[HOME], USER));
    }
}

#[test]
fn homes_come_from_the_identity() {
    assert_eq!(Client::new(false, "files", "/home/alice"), ALICE);
    assert_eq!(Client::new(false, "agent", "/home/user").home, Some(USER));
    // A system service reaches every home, whatever its identity says.
    assert_eq!(Client::new(true, "shell", ""), SHELL);
    assert_eq!(Client::new(true, "shell", "/home/alice").home, None);
    // Any other program without a home of /home (one whose program the
    // registry no longer knows) reaches none.
    for odd in ["", "/home/", "/home/a/b", "/elsewhere/alice", "home/alice", "/home"] {
        let c = Client::new(false, "x", odd);
        assert_eq!(c.home, Some(""), "{odd:?}");
        assert!(!c.may_reach(&[HOME, "a"]) && !c.may_reach(&[HOME, USER]) && !c.sees(&[HOME], "alice"), "{odd}");
        assert!(c.may_reach(&[HOME, PACKAGES]) && c.may_reach(&[TMP]), "{odd}");
    }
}

#[test]
fn only_the_packages_service_changes_the_installed_packages() {
    const PACKAGES_SERVICE: Client = Client { service: true, name: INSTALLER, home: None };
    let program = [HOME, PACKAGES, "bin", "hello"];
    assert!(PACKAGES_SERVICE.may_change(&program) && PACKAGES_SERVICE.may_change(&[HOME, PACKAGES]));
    // Everyone else reads and runs them, and changes the rest.
    let renounced = PACKAGES_SERVICE.renounced();
    let app = Client { service: false, name: INSTALLER, home: Some(USER) };
    for c in [AGENT, SHELL, APP, renounced, app] {
        assert!(!c.may_change(&program) && !c.may_change(&[HOME, PACKAGES]), "{c:?}");
        assert!(c.may_reach(&program) && c.sees(&[HOME], PACKAGES));
        assert!(c.may_change(&[HOME, USER, PACKAGES]) && c.may_change(&[HOME, "packages-old"]));
        assert!(c.may_change(&[TMP, PACKAGES, "x"]) && c.may_change(&[HOME]));
    }
}

#[test]
fn the_namespace_stays_put() {
    const ACCOUNTS_SERVICE: Client = Client { service: true, name: ACCOUNTS, home: None };
    for c in [AGENT, SHELL, APP, ALICE, ACCOUNTS_SERVICE] {
        for fixed_place in [&[][..], &[HOME], &[HOME, PRIVATE], &[HOME, PACKAGES], &[TMP]] {
            assert!(c.keeps(fixed_place), "{fixed_place:?} for {c:?}");
        }
        for free in [
            &[HOME, USER, "Documents"][..],
            &[HOME, PRIVATE, "agent"],
            &[HOME, PACKAGES, "bin"],
            &[TMP, "x"],
            &["elsewhere"],
        ] {
            assert!(!c.keeps(free), "{free:?} for {c:?}");
        }
    }
    // Homes, and all else directly in /home, are the accounts service's
    // to take away.
    for home in [USER, "alice", "linux"] {
        assert!(!ACCOUNTS_SERVICE.keeps(&[HOME, home]));
        for c in [AGENT, SHELL, APP, ALICE] {
            assert!(c.keeps(&[HOME, home]), "{home} for {c:?}");
        }
    }
    // An application named like it is not it.
    assert!(Client { service: false, name: ACCOUNTS, home: Some("alice") }.keeps(&[HOME, "alice"]));
}

#[test]
fn an_administrator_changes_the_password_of_the_files_in_settings() {
    let settings = ClientIdentity {
        koid: 7,
        name: SETTINGS.into(),
        app: true,
        uid: proto::accounts::FIRST_UID,
        home: "/home/alice".into(),
        admin: true,
        ..ClientIdentity::default()
    };
    assert!(may_change_password(&settings));
    // Neither a standard account, nor another program of an
    // administrator's, one that the command line asks for among them.
    assert!(!may_change_password(&ClientIdentity { admin: false, ..settings.clone() }));
    for name in ["terminal", "install", "Settings", ""] {
        let other = ClientIdentity { name: name.into(), requested: true, ..settings.clone() };
        assert!(!may_change_password(&other), "{name:?}");
    }
    // Nor a service that calls itself Settings, or one that no account
    // runs, or that the registry does not know.
    assert!(!may_change_password(&ClientIdentity { service: true, ..settings.clone() }));
    assert!(!may_change_password(&ClientIdentity { uid: SYSTEM_UID, ..settings.clone() }));
    assert!(!may_change_password(&ClientIdentity { app: false, ..settings }));
    assert!(!may_change_password(&ClientIdentity::default()));
}

#[test]
fn no_home_is_lent_whole() {
    for whole in [&[][..], &[HOME], &[HOME, USER], &[HOME, "alice"], &[HOME, PACKAGES]] {
        assert!(unlendable(whole), "{whole:?}");
    }
    for part in [&[HOME, USER, "Documents"][..], &[TMP], &[TMP, "x"], &["system"]] {
        assert!(!unlendable(part), "{part:?}");
    }
}

#[test]
fn connections_are_bounded_per_program_and_in_all() {
    let mut c = Connections::new();
    for _ in 0..MAX_PER_PROGRAM {
        c.admit(1).unwrap();
    }
    assert_eq!(c.admit(1), Err(FsError::TooMany));
    // Others still get theirs, until there are no more.
    let mut koid = 2;
    while c.total() < MAX_CONNECTIONS {
        if c.admit(koid).is_err() {
            koid += 1;
        }
    }
    assert_eq!(c.admit(koid + 1), Err(FsError::TooMany));
    // A connection closing makes room.
    c.release(1);
    assert_eq!(c.admit(1), Ok(()));
    assert_eq!(c.admit(koid + 1), Err(FsError::TooMany));
    c.release(koid);
    assert_eq!(c.admit(koid + 1), Ok(()));
    // Releasing what was never admitted changes nothing.
    let total = c.total();
    c.release(9_999);
    assert_eq!(c.total(), total);
}

#[test]
fn duplicates_leave_a_program_room_to_open_files() {
    let mut c = Connections::new();
    // Its children hold as many duplicates of its files as they may...
    for _ in 0..MAX_DUPLICATES_PER_PROGRAM {
        c.admit_duplicate(1).unwrap();
    }
    assert_eq!(c.admit_duplicate(1), Err(FsError::TooMany));
    // ...and it opens files still, up to its share.
    for _ in MAX_DUPLICATES_PER_PROGRAM..MAX_PER_PROGRAM {
        c.admit(1).unwrap();
    }
    assert_eq!(c.admit(1), Err(FsError::TooMany));
    // A file closing makes room for a file, not a duplicate; a duplicate
    // closing, for a duplicate.
    c.release(1);
    assert_eq!(c.admit_duplicate(1), Err(FsError::TooMany));
    assert_eq!(c.admit(1), Ok(()));
    c.release_duplicate(1);
    assert_eq!(c.admit_duplicate(1), Ok(()));
    // Another program's are its own; one that opened all it may has no
    // room for duplicates.
    for _ in 0..MAX_PER_PROGRAM {
        c.admit(2).unwrap();
    }
    assert_eq!(c.admit_duplicate(2), Err(FsError::TooMany));
    // Releasing what was never admitted, of either kind, changes
    // nothing.
    c.admit_duplicate(3).unwrap();
    let total = c.total();
    c.release(3);
    c.release_duplicate(2);
    c.release_duplicate(9_999);
    assert_eq!(c.total(), total);
}
