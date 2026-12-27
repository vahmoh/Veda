// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The accounts, as the service keeps them, and the rules every change
//! keeps.
//!
//! * **User ids** are given in order from `FIRST_UID`, and never twice: the
//!   database keeps the next one ([`Database::next_uid`]), which only grows,
//!   so that what an account leaves behind (a file that records its user
//!   id, a service's record kept by it) is never taken for a later one's,
//!   as Windows never gives a removed account's relative id again.
//! * **Names**: each account's login name and full name are its own
//!   ([`names`]). The login name stays as it was made; the home is
//!   `/home/<name>` ([`home_of`]).
//! * **An administrator who can sign in**: no change leaves the computer
//!   without one (`LastAdministrator`), since only administrators make,
//!   remove and change accounts. One who can sign in is enabled, and its
//!   password's record can be read.
//! * **The first account**, made as the service first starts
//!   ([`Database::first`]), is the one Veda had before it had accounts:
//!   `user`, user id 1000, home `/home/user`, an administrator. The
//!   password the lock screen kept then becomes its own as the lock screen
//!   hands it over ([`Database::adopt`]), as it starts; until it has, or has
//!   said it kept none, the account does not sign in
//!   ([`Database::awaits_password`]), so that no password signs it in
//!   before its own is there.
//! * **Changes are checked twice**: once as they are asked for, before a
//!   password is hashed for them ([`Database::check_new`]), and again as
//!   they are made, since the database may have changed meanwhile.
//! * **What is kept** ([`Database::record`]) is JSON, every account with
//!   its password's record, written whole. Read back ([`Database::parse`]),
//!   it is checked: a record of another format, or that breaks a rule
//!   above, is not taken, and the service then lets no account sign in
//!   rather than one it should not; a password's record that cannot be read
//!   leaves that account alone unable to sign in ([`Credential::Damaged`]),
//!   never without a password.
//!
//! Lookups are by user id and by login name, each in a tree, so that they
//! cost the logarithm of the accounts there are.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use proto::accounts::{Account, AccountError, FIRST_UID, Kind, LAST_UID, MAX_ACCOUNTS, NewAccount};
use serde::{Deserialize, Serialize};

use crate::names;
use crate::password::{self, Record, RecordError};

/// The format of what is kept.
pub const FORMAT: u32 = 1;
/// The largest record read back (bytes): [`MAX_ACCOUNTS`] accounts take
/// some 128 KiB.
pub const MAX_RECORD: usize = 1 << 20;
/// The first account's login name and full name, as Veda named its one
/// user before it had accounts.
pub const FIRST_NAME: &str = "user";
pub const FIRST_FULL_NAME: &str = "User";

/// An account's home directory, which its login name names.
pub fn home_of(name: &str) -> String {
    format!("/home/{name}")
}

/// What signs an account in.
#[derive(Clone, PartialEq, Eq)]
pub enum Credential {
    /// No password: anyone at the computer may sign in to it.
    None,
    /// Its password's record.
    Set(Record),
    /// A record that cannot be read (as it was found, kept as it is): no
    /// password signs the account in until an administrator sets one.
    Damaged(String, RecordError),
}

impl fmt::Debug for Credential {
    /// What hashes the password stays out of the log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Credential::None => f.write_str("None"),
            Credential::Set(_) => f.write_str("Set(..)"),
            Credential::Damaged(_, e) => write!(f, "Damaged({e:?})"),
        }
    }
}

/// An account, as the database keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub uid: u32,
    pub name: String,
    pub full_name: String,
    pub kind: Kind,
    pub disabled: bool,
    /// When it was made, its password last set and it last signed in (Unix
    /// time, s; 0: before accounts, never).
    pub created: u64,
    pub password_changed: u64,
    pub last_sign_in: u64,
    pub credential: Credential,
}

impl Entry {
    /// Its home directory.
    pub fn home(&self) -> String {
        home_of(&self.name)
    }

    /// It may sign in, given its password: it is enabled, and its
    /// password's record can be read.
    pub fn can_sign_in(&self) -> bool {
        !self.disabled && !matches!(self.credential, Credential::Damaged(..))
    }

    /// It is an administrator who can sign in.
    fn administers(&self) -> bool {
        self.kind == Kind::Administrator && self.can_sign_in()
    }

    /// The account as the service tells of it, `wait_s` seconds from taking
    /// another password.
    pub fn account(&self, wait_s: u32) -> Account {
        Account {
            uid: self.uid,
            name: self.name.clone(),
            full_name: self.full_name.clone(),
            kind: self.kind,
            home: self.home(),
            password: !matches!(self.credential, Credential::None),
            disabled: self.disabled,
            damaged: matches!(self.credential, Credential::Damaged(..)),
            created: self.created,
            last_sign_in: self.last_sign_in,
            wait_s,
        }
    }
}

/// An account to make, as checked ([`Database::check_new`]): its full name
/// as it is kept. Its password is hashed apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub name: String,
    pub full_name: String,
    pub kind: Kind,
}

/// Why what was kept is not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DatabaseError {
    /// It is larger than [`MAX_RECORD`] bytes.
    TooLarge,
    /// It is not JSON of the database's shape.
    Malformed(String),
    /// It is of another format than [`FORMAT`].
    Format(u32),
    /// It breaks one of the database's rules.
    Broken(&'static str),
}

impl fmt::Display for DatabaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the record of the accounts is damaged: ")?;
        match self {
            DatabaseError::TooLarge => write!(f, "it is larger than {MAX_RECORD} bytes"),
            DatabaseError::Malformed(why) => f.write_str(why),
            DatabaseError::Format(n) => write!(f, "it is of format {n}, and this system reads {FORMAT}"),
            DatabaseError::Broken(why) => f.write_str(why),
        }
    }
}

/// The accounts (see the module's comment).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Database {
    next_uid: u32,
    accounts: BTreeMap<u32, Entry>,
    /// The user ids of the accounts, by login name.
    names: BTreeMap<String, u32>,
    /// The lock screen may still hand over the password it kept before
    /// accounts, as the first account's.
    adoptable: bool,
}

impl Database {
    /// The database as the service first makes it: the first account alone,
    /// without a password until the lock screen hands over the one it kept,
    /// if it kept one.
    pub fn first() -> Database {
        let first = Entry {
            uid: FIRST_UID,
            name: FIRST_NAME.into(),
            full_name: FIRST_FULL_NAME.into(),
            kind: Kind::Administrator,
            disabled: false,
            created: 0,
            password_changed: 0,
            last_sign_in: 0,
            credential: Credential::None,
        };
        let mut db =
            Database { next_uid: FIRST_UID + 1, accounts: BTreeMap::new(), names: BTreeMap::new(), adoptable: true };
        db.insert(first);
        db
    }

    fn insert(&mut self, e: Entry) {
        self.names.insert(e.name.clone(), e.uid);
        self.accounts.insert(e.uid, e);
    }

    /// The account of user id `uid`.
    pub fn get(&self, uid: u32) -> Option<&Entry> {
        self.accounts.get(&uid)
    }

    fn get_mut(&mut self, uid: u32) -> Result<&mut Entry, AccountError> {
        self.accounts.get_mut(&uid).ok_or(AccountError::NotFound)
    }

    /// The account of login name `name`.
    pub fn by_name(&self, name: &str) -> Option<&Entry> {
        self.names.get(name).and_then(|uid| self.accounts.get(uid))
    }

    /// Every account, by user id.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.accounts.values()
    }

    /// How many accounts there are.
    pub fn len(&self) -> usize {
        self.accounts.len()
    }

    /// Whether there are none (never, as read or made).
    pub fn is_empty(&self) -> bool {
        self.accounts.is_empty()
    }

    /// The user id the next account made takes.
    pub fn next_uid(&self) -> u32 {
        self.next_uid
    }

    /// Whether the lock screen may still hand over its password.
    pub fn adoptable(&self) -> bool {
        self.adoptable
    }

    /// Whether account `uid` waits for the lock screen's password, and so
    /// does not sign in yet: the first account, until it is handed over.
    pub fn awaits_password(&self, uid: u32) -> bool {
        self.adoptable && uid == FIRST_UID
    }

    /// The lock screen will hand over no password (there is none to sign
    /// in at): the first account signs in as it is.
    pub fn adopt_nothing(&mut self) {
        self.adoptable = false;
    }

    /// How many administrators who can sign in there are.
    fn administrators(&self) -> usize {
        self.accounts.values().filter(|e| e.administers()).count()
    }

    /// Whether account `uid` is the last administrator who can sign in.
    fn last_administrator(&self, uid: u32) -> bool {
        self.get(uid).is_some_and(Entry::administers) && self.administrators() == 1
    }

    /// Whether another account than `uid` has a full name the same as
    /// `full_name` but for case.
    fn full_name_taken(&self, full_name: &str, uid: Option<u32>) -> bool {
        self.accounts.values().any(|e| Some(e.uid) != uid && names::same_full_name(&e.full_name, full_name))
    }

    /// Checks `new` as an account to make (see the module's comment).
    pub fn check_new(&self, new: &NewAccount) -> Result<Checked, AccountError> {
        if self.accounts.len() >= MAX_ACCOUNTS || self.next_uid > LAST_UID {
            return Err(AccountError::TooMany);
        }
        names::check_name(&new.name)?;
        if self.names.contains_key(&new.name) {
            return Err(AccountError::NameTaken);
        }
        let full_name = names::full_name(&new.full_name)?;
        if self.full_name_taken(&full_name, None) {
            return Err(AccountError::FullNameTaken);
        }
        if !new.password.is_empty() {
            password::acceptable(&new.password)?;
        }
        Ok(Checked { name: new.name.clone(), full_name, kind: new.kind })
    }

    /// Makes account `new`, checked again, with `password`'s record at
    /// `now`: its user id.
    pub fn create(&mut self, new: Checked, password: Option<Record>, now: u64) -> Result<u32, AccountError> {
        let asked = NewAccount { full_name: new.full_name, name: new.name, kind: new.kind, password: String::new() };
        let checked = self.check_new(&asked)?;
        let uid = self.next_uid;
        self.next_uid += 1;
        let credential = password.map_or(Credential::None, Credential::Set);
        let password_changed = if credential == Credential::None { 0 } else { now };
        self.insert(Entry {
            uid,
            name: checked.name,
            full_name: checked.full_name,
            kind: checked.kind,
            disabled: false,
            created: now,
            password_changed,
            last_sign_in: 0,
            credential,
        });
        Ok(uid)
    }

    /// Removes account `uid`: what it was.
    pub fn remove(&mut self, uid: u32) -> Result<Entry, AccountError> {
        if self.get(uid).is_none() {
            return Err(AccountError::NotFound);
        }
        if self.last_administrator(uid) {
            return Err(AccountError::LastAdministrator);
        }
        let e = self.accounts.remove(&uid).ok_or(AccountError::NotFound)?;
        self.names.remove(&e.name);
        if uid == FIRST_UID {
            self.adoptable = false;
        }
        Ok(e)
    }

    /// Gives account `uid` the full name `text` (as [`names::full_name`]
    /// makes it).
    pub fn set_full_name(&mut self, uid: u32, text: &str) -> Result<(), AccountError> {
        let full_name = names::full_name(text)?;
        if self.get(uid).is_none() {
            return Err(AccountError::NotFound);
        }
        if self.full_name_taken(&full_name, Some(uid)) {
            return Err(AccountError::FullNameTaken);
        }
        self.get_mut(uid)?.full_name = full_name;
        Ok(())
    }

    /// Gives account `uid` the password of `record` (`None`: none) at
    /// `now`. A record that could not be read is replaced so.
    pub fn set_password(&mut self, uid: u32, record: Option<Record>, now: u64) -> Result<(), AccountError> {
        let e = self.get_mut(uid)?;
        e.credential = record.map_or(Credential::None, Credential::Set);
        e.password_changed = now;
        if uid == FIRST_UID {
            self.adoptable = false;
        }
        Ok(())
    }

    /// Keeps `record`, made anew with stronger parameters, as account
    /// `uid`'s password, which it was made of: nothing else changes.
    pub fn renew(&mut self, uid: u32, record: Record) -> Result<(), AccountError> {
        let e = self.get_mut(uid)?;
        if !matches!(e.credential, Credential::Set(_)) {
            return Err(AccountError::Invalid);
        }
        e.credential = Credential::Set(record);
        Ok(())
    }

    /// Makes account `uid` of `kind`.
    pub fn set_kind(&mut self, uid: u32, kind: Kind) -> Result<(), AccountError> {
        if self.get(uid).is_none() {
            return Err(AccountError::NotFound);
        }
        if kind != Kind::Administrator && self.last_administrator(uid) {
            return Err(AccountError::LastAdministrator);
        }
        self.get_mut(uid)?.kind = kind;
        Ok(())
    }

    /// Disables account `uid`, or enables it again.
    pub fn set_disabled(&mut self, uid: u32, disabled: bool) -> Result<(), AccountError> {
        if self.get(uid).is_none() {
            return Err(AccountError::NotFound);
        }
        if disabled && self.last_administrator(uid) {
            return Err(AccountError::LastAdministrator);
        }
        self.get_mut(uid)?.disabled = disabled;
        Ok(())
    }

    /// Account `uid` signed in at `now`: the lock screen can hand over its
    /// password no more.
    pub fn signed_in(&mut self, uid: u32, now: u64) -> Result<(), AccountError> {
        self.get_mut(uid)?.last_sign_in = now;
        self.adoptable = false;
        Ok(())
    }

    /// Takes `record`, the password the lock screen kept before accounts,
    /// as the first account's (empty: it kept none): once, before that
    /// account signs in or has a password set. One that cannot be read is
    /// kept as it is: no password signs the account in then, as none
    /// unlocked the lock screen.
    pub fn adopt(&mut self, record: &str, now: u64) -> Result<(), AccountError> {
        if !self.adoptable || self.get(FIRST_UID).is_none() {
            return Err(AccountError::Invalid);
        }
        if record.is_empty() {
            self.adoptable = false;
            return Ok(());
        }
        let credential = match Record::parse(record) {
            Ok(r) => Credential::Set(r),
            Err(e) => Credential::Damaged(truncated(record), e),
        };
        let first = self.get_mut(FIRST_UID)?;
        first.credential = credential;
        first.password_changed = now;
        self.adoptable = false;
        Ok(())
    }

    /// What is kept (see the module's comment).
    pub fn record(&self) -> String {
        let stored = Stored {
            format: FORMAT,
            next_uid: self.next_uid,
            adoptable: self.adoptable,
            accounts: self.accounts.values().map(StoredAccount::of).collect(),
        };
        let mut text = serde_json::to_string(&stored).unwrap_or_default();
        text.push('\n');
        text
    }

    /// The database as it was kept, checked (see the module's comment).
    pub fn parse(bytes: &[u8]) -> Result<Database, DatabaseError> {
        if bytes.len() > MAX_RECORD {
            return Err(DatabaseError::TooLarge);
        }
        let stored: Stored = serde_json::from_slice(bytes).map_err(|e| DatabaseError::Malformed(e.to_string()))?;
        if stored.format != FORMAT {
            return Err(DatabaseError::Format(stored.format));
        }
        if stored.accounts.is_empty() {
            return Err(DatabaseError::Broken("it has no account"));
        }
        if stored.accounts.len() > MAX_ACCOUNTS {
            return Err(DatabaseError::Broken("it has more accounts than a computer keeps"));
        }
        if !(FIRST_UID + 1..=LAST_UID + 1).contains(&stored.next_uid) {
            return Err(DatabaseError::Broken("the next user id is not one an account may have"));
        }
        let mut db = Database {
            next_uid: stored.next_uid,
            accounts: BTreeMap::new(),
            names: BTreeMap::new(),
            adoptable: stored.adoptable,
        };
        for a in stored.accounts {
            let e = a.entry()?;
            if e.uid >= db.next_uid {
                return Err(DatabaseError::Broken("an account has a user id not given yet"));
            }
            if db.accounts.contains_key(&e.uid) {
                return Err(DatabaseError::Broken("two accounts have the same user id"));
            }
            if db.names.contains_key(&e.name) {
                return Err(DatabaseError::Broken("two accounts have the same login name"));
            }
            db.insert(e);
        }
        Ok(db)
    }
}

/// A damaged record, kept as it was found but no longer than a record is.
fn truncated(record: &str) -> String {
    let mut end = record.len().min(password::MAX_RECORD);
    while !record.is_char_boundary(end) {
        end -= 1;
    }
    String::from(&record[..end])
}

/// The database as it is kept.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    format: u32,
    next_uid: u32,
    adoptable: bool,
    accounts: Vec<StoredAccount>,
}

/// An account as it is kept.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredAccount {
    uid: u32,
    name: String,
    full_name: String,
    kind: StoredKind,
    disabled: bool,
    created: u64,
    password_changed: u64,
    last_sign_in: u64,
    /// Its password's record (`$argon2id$...`), if it has one.
    password: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum StoredKind {
    Administrator,
    Standard,
}

impl StoredAccount {
    fn of(e: &Entry) -> StoredAccount {
        StoredAccount {
            uid: e.uid,
            name: e.name.clone(),
            full_name: e.full_name.clone(),
            kind: match e.kind {
                Kind::Administrator => StoredKind::Administrator,
                Kind::Standard => StoredKind::Standard,
            },
            disabled: e.disabled,
            created: e.created,
            password_changed: e.password_changed,
            last_sign_in: e.last_sign_in,
            password: match &e.credential {
                Credential::None => None,
                Credential::Set(r) => Some(r.as_str().into()),
                // Kept as it was, so that it stays damaged.
                Credential::Damaged(text, _) => Some(text.clone()),
            },
        }
    }

    /// The account, checked as far as reading it back goes: what makes a
    /// new account's name taken may change from one version of the system
    /// to the next (a name becomes the system's), but an account made
    /// under the old rules still signs in.
    fn entry(self) -> Result<Entry, DatabaseError> {
        if !(FIRST_UID..=LAST_UID).contains(&self.uid) {
            return Err(DatabaseError::Broken("an account has a user id no account may have"));
        }
        if !names::well_formed(&self.name) {
            return Err(DatabaseError::Broken("an account has a login name that is not one"));
        }
        if names::full_name(&self.full_name).as_deref() != Ok(self.full_name.as_str()) {
            return Err(DatabaseError::Broken("an account has a full name that is not one"));
        }
        let credential = match self.password {
            None => Credential::None,
            Some(text) => match Record::parse(&text) {
                Ok(r) => Credential::Set(r),
                Err(e) => Credential::Damaged(truncated(&text), e),
            },
        };
        Ok(Entry {
            uid: self.uid,
            name: self.name,
            full_name: self.full_name,
            kind: match self.kind {
                StoredKind::Administrator => Kind::Administrator,
                StoredKind::Standard => Kind::Standard,
            },
            disabled: self.disabled,
            created: self.created,
            password_changed: self.password_changed,
            last_sign_in: self.last_sign_in,
            credential,
        })
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/accounts/database/tests.rs"]
mod tests;
