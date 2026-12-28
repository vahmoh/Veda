// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `accounts::policy`.

use super::*;
use crate::database::Database;
use proto::accounts::{FIRST_UID, NewAccount};

fn caller(program: &str, service: bool, uid: u32) -> Caller<'_> {
    Caller { program, service, app: !service, uid }
}

#[test]
fn each_program_asks_for_what_it_needs() {
    let lock = caller(LOCK, true, SYSTEM_UID);
    let shell = caller(SHELL, true, SYSTEM_UID);
    let agent = caller("agent", true, SYSTEM_UID);
    let settings = caller(SETTINGS, false, FIRST_UID);
    let music = caller("music", false, FIRST_UID);
    let table = [
        (Ask::Me, [false, false, false, true, true]),
        (Ask::List, [true, true, false, true, false]),
        (Ask::Session, [true, true, true, true, false]),
        (Ask::Watch, [true, true, true, true, false]),
        (Ask::SignIn, [true, false, false, false, false]),
        (Ask::Unlock, [true, false, false, false, false]),
        (Ask::Adopt, [true, false, false, false, false]),
        (Ask::SignOut, [false, true, false, false, false]),
        (Ask::Manage, [false, false, false, true, false]),
    ];
    for (ask, allowed) in table {
        for (c, allowed) in [lock, shell, agent, settings, music].iter().zip(allowed) {
            assert_eq!(may(c, ask), allowed, "{ask:?} by {c:?}");
        }
    }
}

#[test]
fn programs_named_like_others_are_not_them() {
    // An application named like a service, or Settings run for no one,
    // is neither.
    let fake_lock = caller(LOCK, false, FIRST_UID);
    assert!(!may(&fake_lock, Ask::SignIn) && !may(&fake_lock, Ask::List));
    let fake_shell = caller(SHELL, false, FIRST_UID);
    assert!(!may(&fake_shell, Ask::SignOut));
    let service_settings = caller(SETTINGS, true, SYSTEM_UID);
    assert!(!may(&service_settings, Ask::Manage) && !may(&service_settings, Ask::List));
    let unknown = Caller { program: SETTINGS, service: false, app: false, uid: FIRST_UID };
    assert!(!may(&unknown, Ask::Manage));
    let settings_for_none = caller(SETTINGS, false, SYSTEM_UID);
    assert!(!may(&settings_for_none, Ask::Manage) && !may(&settings_for_none, Ask::Me));
}

#[test]
fn accounts_change_themselves_and_administrators_all() {
    let mut db = Database::first();
    let new = NewAccount { full_name: "Alice".into(), name: "alice".into(), kind: Kind::Standard, password: "".into() };
    let checked = db.check_new(&new).unwrap();
    let alice = db.create(checked, None, 0).unwrap();
    let (admin, standard) = (db.get(FIRST_UID).unwrap(), db.get(alice).unwrap());
    // Each changes its own name and password.
    for change in [Change::FullName, Change::Password] {
        assert_eq!(may_change(standard, Some(alice), change), Ok(()));
        assert_eq!(may_change(admin, Some(FIRST_UID), change), Ok(()));
    }
    // A standard account changes nothing else, of itself or another.
    for change in [Change::Kind, Change::Disabled, Change::Remove, Change::FullName, Change::Password] {
        assert_eq!(may_change(standard, Some(FIRST_UID), change), Err(AccountError::NotAdministrator));
    }
    for change in [Change::Kind, Change::Disabled, Change::Remove] {
        assert_eq!(may_change(standard, Some(alice), change), Err(AccountError::NotAdministrator));
    }
    assert_eq!(may_change(standard, None, Change::Create), Err(AccountError::NotAdministrator));
    // An administrator changes every account.
    for change in [Change::FullName, Change::Password, Change::Kind, Change::Disabled, Change::Remove] {
        assert_eq!(may_change(admin, Some(alice), change), Ok(()));
    }
    assert_eq!(may_change(admin, None, Change::Create), Ok(()));
}

#[test]
fn every_change_but_a_full_names_takes_a_password() {
    assert!(!needs_password(Change::FullName));
    for change in [Change::Password, Change::Kind, Change::Disabled, Change::Create, Change::Remove] {
        assert!(needs_password(change), "{change:?}");
    }
}
