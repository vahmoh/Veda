// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The form that adds an account.
//!
//! The accounts service may refuse what the form asks for: the login name
//! is taken, or the password of the administrator who adds the account is
//! wrong. The form then stays, for what was wrong to be put right and asked
//! for again. So it keeps the new account's password until the service has
//! made the account: a form without it would be as ready as before, and
//! would make an account that anyone may sign in to. The administrator's
//! own password alone goes with each request.

use alloc::string::{String, ToString};

use accounts::names;
use proto::accounts::{AccountsRequest, Kind, NewAccount};
use zeroize::Zeroize;

/// The form, as it is filled in.
#[derive(Default)]
pub struct Form {
    pub full_name: String,
    pub name: String,
    /// The login name was typed, rather than suggested.
    pub name_typed: bool,
    pub administrator: bool,
    /// The account's password, twice (empty: none, so anyone may sign in
    /// to it).
    pub password: String,
    pub confirm: String,
    /// The password of the administrator who adds it.
    pub mine: String,
    /// Why the service refused the last request.
    pub error: Option<String>,
}

impl Form {
    /// What is wrong with what was typed so far, if anything: a name not
    /// typed yet is not wrong, but the form is not [`ready`](Form::ready).
    pub fn problem(&self) -> Option<String> {
        let full_name = names::full_name(&self.full_name).err().filter(|_| !self.full_name.is_empty());
        full_name
            .or_else(|| names::check_name(&self.name).err().filter(|_| !self.name.is_empty()))
            .map(|e| e.to_string())
            .or_else(|| password_problem(&self.password, &self.confirm))
    }

    /// Whether the account can be asked for.
    pub fn ready(&self) -> bool {
        !self.full_name.is_empty() && !self.name.is_empty() && self.problem().is_none()
    }

    /// What the accounts service is asked for, if the form is ready. It
    /// stays as it is filled in, but for the administrator's password,
    /// until the service has answered.
    pub fn request(&mut self) -> Option<AccountsRequest> {
        if !self.ready() {
            return None;
        }
        self.error = None;
        let account = NewAccount {
            full_name: self.full_name.clone(),
            name: self.name.clone(),
            kind: if self.administrator { Kind::Administrator } else { Kind::Standard },
            password: self.password.clone(),
        };
        Some(AccountsRequest::Create { authorization: core::mem::take(&mut self.mine), account })
    }

    /// Wipes the passwords typed in it.
    pub fn wipe(&mut self) {
        self.password.zeroize();
        self.confirm.zeroize();
        self.mine.zeroize();
    }
}

/// What is wrong with a new password typed twice, if anything (none typed
/// at all is not wrong).
pub fn password_problem(new: &str, confirm: &str) -> Option<String> {
    if new.is_empty() && confirm.is_empty() {
        None
    } else if let Err(e) = accounts::password::acceptable(new) {
        Some(e.to_string())
    } else if new != confirm {
        Some("The two new passwords are not the same.".into())
    } else {
        None
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/applications/settings/new_account/tests.rs"]
mod tests;
