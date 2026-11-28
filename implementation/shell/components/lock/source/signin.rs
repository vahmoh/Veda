// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Who the lock screen is for, as the accounts service says
//! (`proto::accounts`): the account signed in, whose session it unlocks,
//! or with none signed in, the accounts it signs in.
//!
//! * **A session on**: the lock screen asks for its account's password
//!   (or, with none set, has Enter unlock), and no other account signs in
//!   meanwhile: one is signed in at a time, and only signing out ends its
//!   session.
//! * **No session**: the accounts that may sign in (not disabled), most
//!   recently signed in first, then by full name. With one, the lock screen
//!   asks for its password at once; with several, the user chooses one
//!   first.
//! * **As the system starts**, a computer whose one account has no
//!   password signs it in at once ([`For::automatic`]): the desktop
//!   appears as it did before Veda had accounts.
//! * **The accounts unknown** (the service is away, or cannot read them):
//!   no one signs in, and no session is unlocked, until it says.

use alloc::string::String;
use alloc::vec::Vec;

use proto::accounts::{Account, Session};

use crate::screen::Ask;

/// An account as the lock screen shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub uid: u32,
    pub full_name: String,
    /// It has a password, which signing in asks for.
    pub password: bool,
    /// Seconds until another password is taken for it.
    pub wait_s: u32,
}

impl Person {
    fn of(a: &Account) -> Person {
        Person { uid: a.uid, full_name: a.full_name.clone(), password: a.password, wait_s: a.wait_s }
    }
}

/// Who the lock screen is for (see the module's comment).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum For {
    /// The account of the session on: the screen unlocks for it.
    Unlock(Person),
    /// No one is signed in: the accounts that may sign in, in the order
    /// they are offered.
    SignIn(Vec<Person>),
    /// The accounts are not known: no one signs in.
    Unknown,
}

impl For {
    /// Who the lock screen is for, of `accounts` and `session`.
    pub fn of(accounts: &[Account], session: Option<Session>) -> For {
        if let Some(s) = session {
            return accounts.iter().find(|a| a.uid == s.uid).map_or(For::Unknown, |a| For::Unlock(Person::of(a)));
        }
        let mut offered: Vec<&Account> = accounts.iter().filter(|a| !a.disabled).collect();
        offered.sort_by(|a, b| {
            b.last_sign_in
                .cmp(&a.last_sign_in)
                .then_with(|| a.full_name.to_lowercase().cmp(&b.full_name.to_lowercase()))
        });
        For::SignIn(offered.into_iter().map(Person::of).collect())
    }

    /// The accounts the user chooses from, with several to choose from.
    pub fn choices(&self) -> &[Person] {
        match self {
            For::SignIn(people) if people.len() > 1 => people,
            _ => &[],
        }
    }

    /// The account the lock screen asks for at once: the session's, or the
    /// only one that may sign in.
    pub fn only(&self) -> Option<&Person> {
        match self {
            For::Unlock(p) => Some(p),
            For::SignIn(people) if people.len() == 1 => people.first(),
            _ => None,
        }
    }

    /// The account the lock screen signs in by itself as the system
    /// starts: the only one, if it has no password.
    pub fn automatic(&self) -> Option<u32> {
        match self {
            For::SignIn(people) => match people.as_slice() {
                [only] if !only.password => Some(only.uid),
                _ => None,
            },
            _ => None,
        }
    }

    /// The account `uid`, as the lock screen shows it.
    pub fn person(&self, uid: u32) -> Option<&Person> {
        match self {
            For::Unlock(p) => (p.uid == uid).then_some(p),
            For::SignIn(people) => people.iter().find(|p| p.uid == uid),
            For::Unknown => None,
        }
    }

    /// Whether it signs an account in (rather than unlocking a session).
    pub fn signs_in(&self) -> bool {
        matches!(self, For::SignIn(_))
    }

    /// Whether the session's account has a password: until a time is
    /// chosen, the screen locks by itself while one is set
    /// (`lock::idle::timeout`).
    pub fn session_password(&self) -> bool {
        matches!(self, For::Unlock(p) if p.password)
    }

    /// Whom the lock screen asks for, `chosen` one of the accounts (none
    /// chosen yet: the only one, or none, for an account to choose).
    pub fn ask(&self, chosen: Option<u32>) -> Ask {
        let person = chosen.and_then(|uid| self.person(uid)).or_else(|| self.only());
        Ask {
            password: person.is_none_or(|p| p.password),
            chooses: !self.choices().is_empty(),
            signs_in: self.signs_in(),
        }
    }

    /// Whether it offers what `other` does: the same session, or the same
    /// accounts to sign in, in the same order. A lock screen that offered
    /// something else starts again; one that offers the same takes the
    /// changes of its accounts (their waits, their passwords) where it is.
    pub fn offers_same(&self, other: &For) -> bool {
        match (self, other) {
            (For::Unlock(p), For::Unlock(q)) => p.uid == q.uid,
            (For::SignIn(p), For::SignIn(q)) => p.iter().map(|x| x.uid).eq(q.iter().map(|x| x.uid)),
            (For::Unknown, For::Unknown) => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use proto::accounts::Kind;

    fn account(uid: u32, full_name: &str, password: bool, last_sign_in: u64) -> Account {
        Account {
            uid,
            name: full_name.to_lowercase(),
            full_name: full_name.into(),
            kind: Kind::Standard,
            home: alloc::format!("/home/{}", full_name.to_lowercase()),
            password,
            disabled: false,
            damaged: false,
            created: 0,
            last_sign_in,
            wait_s: 0,
        }
    }

    #[test]
    fn a_session_is_unlocked_for_its_account_alone() {
        let accounts = [account(1000, "User", true, 5), account(1001, "Alice", false, 9)];
        let f = For::of(&accounts, Some(Session { id: 3, uid: 1000 }));
        assert_eq!(f.only().map(|p| p.uid), Some(1000));
        assert!(!f.signs_in() && f.choices().is_empty() && f.automatic().is_none());
        assert!(f.session_password());
        assert!(f.person(1001).is_none() && f.person(1000).is_some());
        // A session of an account the list does not have: no one unlocks.
        assert_eq!(For::of(&accounts, Some(Session { id: 3, uid: 1234 })), For::Unknown);
    }

    #[test]
    fn with_several_accounts_the_user_chooses() {
        let mut disabled = account(1003, "Dora", false, 99);
        disabled.disabled = true;
        let accounts =
            [account(1000, "User", true, 5), account(1001, "alice", false, 0), account(1002, "Bob", true, 0), disabled];
        let f = For::of(&accounts, None);
        assert!(f.signs_in() && f.only().is_none() && f.automatic().is_none());
        // Most recently signed in first, then by full name; disabled ones
        // are not offered.
        let order: Vec<u32> = f.choices().iter().map(|p| p.uid).collect();
        assert_eq!(order, vec![1000, 1001, 1002]);
        assert!(!f.session_password());
    }

    #[test]
    fn what_the_lock_screen_asks_follows_whom_it_is_for() {
        let one = For::of(&[account(1000, "User", true, 0)], None);
        assert_eq!(one.ask(None), Ask { password: true, chooses: false, signs_in: true });
        let session = For::of(&[account(1000, "User", false, 0)], Some(Session { id: 1, uid: 1000 }));
        assert_eq!(session.ask(None), Ask { password: false, chooses: false, signs_in: false });
        // With several, it chooses first, then asks for the one chosen.
        let several = For::of(&[account(1000, "User", true, 5), account(1001, "Alice", false, 0)], None);
        assert!(several.ask(None).chooses);
        assert!(!several.ask(Some(1001)).password && several.ask(Some(1000)).password);
        // Not known: whatever is typed is for no one.
        assert!(For::Unknown.ask(None).password && !For::Unknown.ask(None).signs_in);
    }

    #[test]
    fn a_change_of_the_accounts_offered_starts_the_lock_screen_again() {
        let mut alice = account(1001, "Alice", false, 0);
        let before = For::of(&[account(1000, "User", true, 5), alice.clone()], None);
        // A wait, or a password set, is the same offer.
        alice.wait_s = 30;
        alice.password = true;
        assert!(before.offers_same(&For::of(&[account(1000, "User", true, 5), alice.clone()], None)));
        // Another account, another order (by who signed in last, then by
        // name), a session: another offer.
        assert!(!before.offers_same(&For::of(&[account(1000, "User", true, 5)], None)));
        let reordered = For::of(&[account(1000, "User", true, 0), alice.clone()], None);
        assert!(!before.offers_same(&reordered));
        let signed_in = For::of(&[account(1000, "User", true, 5), alice], Some(Session { id: 2, uid: 1000 }));
        assert!(!before.offers_same(&signed_in) && signed_in.offers_same(&signed_in.clone()));
        assert!(For::Unknown.offers_same(&For::Unknown) && !For::Unknown.offers_same(&before));
    }

    #[test]
    fn the_one_account_without_a_password_signs_in_by_itself() {
        let f = For::of(&[account(1000, "User", false, 0)], None);
        assert_eq!(f.automatic(), Some(1000));
        assert_eq!(f.only().map(|p| p.full_name.as_str()), Some("User"));
        // With a password, the lock screen asks for it.
        let f = For::of(&[account(1000, "User", true, 0)], None);
        assert_eq!((f.automatic(), f.only().map(|p| p.uid)), (None, Some(1000)));
        assert!(f.choices().is_empty());
        // With two without, the user chooses.
        let f = For::of(&[account(1000, "User", false, 0), account(1001, "Alice", false, 0)], None);
        assert_eq!(f.automatic(), None);
        // None that may sign in: nothing to choose, no one to ask for.
        let mut gone = account(1000, "User", false, 0);
        gone.disabled = true;
        let f = For::of(&[gone], None);
        assert!(f.only().is_none() && f.choices().is_empty() && f.automatic().is_none());
    }
}
