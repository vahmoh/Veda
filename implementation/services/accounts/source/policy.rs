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
#[path = "../../../../verification/unit/services/accounts/policy/tests.rs"]
mod tests;
