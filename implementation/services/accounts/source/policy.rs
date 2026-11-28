// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Who may ask the accounts service what.
//!
//! **By program** ([`may`]), as the registry identifies the caller, which no
//! process can forge:
//!
//! | Request | Who may make it |
//! |---------|-----------------|
//! | Its own account (`me`) | any program that runs as an account |
//! | Every account (`list`) | the lock screen, the desktop shell, Settings |
//! | The session, and news of changes (`session`, `watch`) | the system services, Settings |
//! | Signing in, unlocking, handing over the old password (`sign_in`, `unlock`, `adopt`) | the lock screen |
//! | Signing out (`sign_out`) | the desktop shell |
//! | Making, changing and removing accounts | Settings, as an account |
//!
//! The lock screen is the only program that asks for passwords to sign in
//! with, and the shell the one that ends a session, so that no application
//! can sign anyone in or out; the agent changes no account.
//!
//! **By account** ([`may_change`]): what the account a caller runs as may
//! change. Its own full name and password are its own to change (the
//! password with the one set now); anything else (another account's full
//! name or password, anyone's type, disabling, making and removing
//! accounts) is an administrator's, as on the major desktops.
//!
//! **Its password** goes with every change but a full name's
//! ([`needs_password`]): for one's own password, the password set now; for
//! the rest, the administrator's own. Whoever has an unlocked computer for
//! a moment thus cannot change the password that keeps it, nor make an
//! account for themselves, nor an administrator of one, as `sudo`, polkit
//! and Windows' consent prompt ask again. An account without a password
//! gives an empty one.

use proto::accounts::{AccountError, Kind, SYSTEM_UID};
use proto::init::ClientIdentity;

use crate::database::Entry;

/// The lock screen's system service.
pub const LOCK: &str = "lock";
/// The desktop shell's.
pub const SHELL: &str = "shell";
/// Settings, an application.
pub const SETTINGS: &str = "settings";

/// A caller, as the registry identifies it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caller<'a> {
    /// Its program's name: a system service's, or an application's id.
    pub program: &'a str,
    /// It is a system service.
    pub service: bool,
    /// It was started through the launcher.
    pub app: bool,
    /// The account it runs as (`SYSTEM_UID` for the system's processes).
    pub uid: u32,
}

impl<'a> Caller<'a> {
    /// The caller `who` is.
    pub fn of(who: &'a ClientIdentity) -> Caller<'a> {
        Caller { program: &who.name, service: who.service, app: who.app, uid: who.uid }
    }

    /// It is system service `name`.
    fn is_service(&self, name: &str) -> bool {
        self.service && self.program == name
    }

    /// It is Settings, running as an account.
    fn is_settings(&self) -> bool {
        self.app && !self.service && self.program == SETTINGS && self.uid != SYSTEM_UID
    }
}

/// What a caller asks for (see the module's table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Me,
    List,
    Session,
    Watch,
    SignIn,
    Unlock,
    Adopt,
    SignOut,
    Manage,
}

/// Whether `caller` may ask for `ask`.
pub fn may(caller: &Caller, ask: Ask) -> bool {
    match ask {
        Ask::Me => caller.uid != SYSTEM_UID,
        Ask::List => caller.is_service(LOCK) || caller.is_service(SHELL) || caller.is_settings(),
        Ask::Session | Ask::Watch => caller.service || caller.is_settings(),
        Ask::SignIn | Ask::Unlock | Ask::Adopt => caller.is_service(LOCK),
        Ask::SignOut => caller.is_service(SHELL),
        Ask::Manage => caller.is_settings(),
    }
}

/// A change of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    FullName,
    Password,
    Kind,
    Disabled,
    Create,
    Remove,
}

/// Whether account `actor` may make `change` of account `target` (`None`:
/// one to make).
pub fn may_change(actor: &Entry, target: Option<u32>, change: Change) -> Result<(), AccountError> {
    let own = target == Some(actor.uid);
    match change {
        Change::FullName | Change::Password if own => Ok(()),
        _ if actor.kind == Kind::Administrator => Ok(()),
        _ => Err(AccountError::NotAdministrator),
    }
}

/// Whether `change` goes with the actor's password (see the module's
/// comment).
pub fn needs_password(change: Change) -> bool {
    change != Change::FullName
}

#[cfg(test)]
mod tests {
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
        let new =
            NewAccount { full_name: "Alice".into(), name: "alice".into(), kind: Kind::Standard, password: "".into() };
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
}
