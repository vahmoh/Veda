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
mod tests {
    use super::*;
    use argon2::Params;
    use std::string::ToString;

    const SALT: &[u8; password::SALT_LEN] = b"0123456789abcdef";
    const NOW: u64 = 1_700_000_000;

    /// A record of `password` with cheap parameters: the tests check what
    /// the database does with records, not their cost.
    fn record(password: &str) -> Record {
        Record::create_with(password.as_bytes(), SALT, Params::new(64, 1, 1, Some(32)).unwrap()).unwrap()
    }

    fn new(full_name: &str, name: &str, kind: Kind) -> NewAccount {
        NewAccount { full_name: full_name.into(), name: name.into(), kind, password: String::new() }
    }

    fn make(db: &mut Database, full_name: &str, name: &str, kind: Kind) -> u32 {
        let checked = db.check_new(&new(full_name, name, kind)).unwrap();
        db.create(checked, None, NOW).unwrap()
    }

    #[test]
    fn the_first_account_is_the_one_veda_had() {
        let db = Database::first();
        let first = db.get(FIRST_UID).unwrap();
        assert_eq!((first.name.as_str(), first.full_name.as_str()), ("user", "User"));
        assert_eq!((first.kind, first.home()), (Kind::Administrator, "/home/user".to_string()));
        assert!(first.can_sign_in() && first.credential == Credential::None);
        assert!(db.adoptable() && db.next_uid() == FIRST_UID + 1 && db.len() == 1);
        let shown = first.account(0);
        assert!(!shown.password && !shown.damaged && shown.home == "/home/user");
    }

    #[test]
    fn accounts_are_made_with_names_of_their_own() {
        let mut db = Database::first();
        let alice = make(&mut db, "  Alice   Lidell ", "alice", Kind::Standard);
        assert_eq!(alice, FIRST_UID + 1);
        let a = db.by_name("alice").unwrap();
        assert_eq!((a.uid, a.full_name.as_str(), a.created), (alice, "Alice Lidell", NOW));
        assert_eq!(a.home(), "/home/alice");
        // A login name, or a full name but for case, is one account's.
        assert_eq!(db.check_new(&new("Someone", "alice", Kind::Standard)), Err(AccountError::NameTaken));
        assert_eq!(db.check_new(&new("ALICE LIDELL", "alice2", Kind::Standard)), Err(AccountError::FullNameTaken));
        assert_eq!(db.check_new(&new("Root", "root", Kind::Standard)), Err(AccountError::ReservedName));
        assert_eq!(db.check_new(&new("Bob", "Bob", Kind::Standard)), Err(AccountError::InvalidName));
        assert_eq!(db.check_new(&new("", "bob", Kind::Standard)), Err(AccountError::InvalidFullName));
        let short = NewAccount { password: "abc".into(), ..new("Bob", "bob", Kind::Standard) };
        assert_eq!(db.check_new(&short), Err(AccountError::TooShort));
        // The database checks again as the account is made.
        let checked = db.check_new(&new("Bob", "bob", Kind::Standard)).unwrap();
        make(&mut db, "Robert", "bob", Kind::Standard);
        assert_eq!(db.create(checked, None, NOW), Err(AccountError::NameTaken));
    }

    #[test]
    fn user_ids_are_never_given_twice() {
        let mut db = Database::first();
        let alice = make(&mut db, "Alice", "alice", Kind::Standard);
        db.remove(alice).unwrap();
        let bob = make(&mut db, "Bob", "bob", Kind::Standard);
        assert_eq!(bob, alice + 1);
        // Nor once the database is read back.
        let back = Database::parse(db.record().as_bytes()).unwrap();
        assert_eq!(back.next_uid(), bob + 1);
        // A login name of a removed account is free again; its user id is
        // not.
        let mut back = back;
        assert_eq!(make(&mut back, "Alice", "alice", Kind::Standard), bob + 1);
    }

    #[test]
    fn a_computer_keeps_so_many_accounts() {
        let mut db = Database::first();
        for i in 1..MAX_ACCOUNTS {
            make(&mut db, &std::format!("Person {i}"), &std::format!("person{i}"), Kind::Standard);
        }
        assert_eq!(db.len(), MAX_ACCOUNTS);
        assert_eq!(db.check_new(&new("One more", "more", Kind::Standard)), Err(AccountError::TooMany));
        // Lookups by name find each.
        assert_eq!(db.by_name("person200").map(|e| e.full_name.as_str()), Some("Person 200"));
        // The largest database there is reads back.
        let text = db.record();
        assert!(text.len() < MAX_RECORD / 4, "{}", text.len());
        assert_eq!(Database::parse(text.as_bytes()).unwrap(), db);
        // User ids run out too.
        let mut ran_out = Database::first();
        ran_out.next_uid = LAST_UID + 1;
        assert_eq!(ran_out.check_new(&new("Late", "late", Kind::Standard)), Err(AccountError::TooMany));
    }

    #[test]
    fn the_computer_keeps_an_administrator_who_can_sign_in() {
        let mut db = Database::first();
        let alice = make(&mut db, "Alice", "alice", Kind::Standard);
        for refused in [
            db.clone().remove(FIRST_UID).map(|_| ()),
            db.clone().set_kind(FIRST_UID, Kind::Standard),
            db.clone().set_disabled(FIRST_UID, true),
        ] {
            assert_eq!(refused, Err(AccountError::LastAdministrator));
        }
        // With another, either may go.
        db.set_kind(alice, Kind::Administrator).unwrap();
        db.set_disabled(FIRST_UID, true).unwrap();
        assert!(!db.get(FIRST_UID).unwrap().can_sign_in());
        assert_eq!(db.set_kind(alice, Kind::Standard), Err(AccountError::LastAdministrator));
        // An administrator whose password cannot be read is none who can
        // sign in.
        db.set_disabled(FIRST_UID, false).unwrap();
        db.get_mut(FIRST_UID).unwrap().credential = Credential::Damaged("x".into(), RecordError::Malformed);
        assert_eq!(db.remove(alice).map(|_| ()), Err(AccountError::LastAdministrator));
        // Making it a standard account, or an administrator again, of one
        // who is one, changes nothing of that.
        assert_eq!(db.set_kind(alice, Kind::Administrator), Ok(()));
        assert_eq!(db.remove(FIRST_UID).map(|e| e.uid), Ok(FIRST_UID));
    }

    #[test]
    fn changes_of_accounts_that_are_not_there_are_refused() {
        let mut db = Database::first();
        let gone = FIRST_UID + 7;
        assert_eq!(db.remove(gone).map(|_| ()), Err(AccountError::NotFound));
        assert_eq!(db.set_full_name(gone, "X"), Err(AccountError::NotFound));
        assert_eq!(db.set_password(gone, None, NOW), Err(AccountError::NotFound));
        assert_eq!(db.set_kind(gone, Kind::Standard), Err(AccountError::NotFound));
        assert_eq!(db.set_disabled(gone, true), Err(AccountError::NotFound));
        assert_eq!(db.signed_in(gone, NOW), Err(AccountError::NotFound));
        assert_eq!(db.renew(gone, record("x")), Err(AccountError::NotFound));
    }

    #[test]
    fn full_names_change_and_stay_their_own() {
        let mut db = Database::first();
        let alice = make(&mut db, "Alice", "alice", Kind::Standard);
        db.set_full_name(FIRST_UID, " Vahid  M ").unwrap();
        assert_eq!(db.get(FIRST_UID).unwrap().full_name, "Vahid M");
        assert_eq!(db.set_full_name(FIRST_UID, "alice"), Err(AccountError::FullNameTaken));
        // An account's own, in another case, is its own still.
        assert_eq!(db.set_full_name(alice, "ALICE"), Ok(()));
        assert_eq!(db.set_full_name(alice, "\u{202E}x"), Err(AccountError::InvalidFullName));
    }

    #[test]
    fn passwords_are_set_renewed_and_removed() {
        let mut db = Database::first();
        db.set_password(FIRST_UID, Some(record("secret")), NOW).unwrap();
        let first = db.get(FIRST_UID).unwrap();
        assert!(matches!(&first.credential, Credential::Set(r) if r.verify(b"secret")));
        assert!(first.account(0).password && first.password_changed == NOW);
        // Set, the lock screen's can no longer be handed over.
        assert!(!db.adoptable());
        assert_eq!(db.adopt(record("other").as_str(), NOW), Err(AccountError::Invalid));
        db.renew(FIRST_UID, record("secret")).unwrap();
        db.set_password(FIRST_UID, None, NOW + 1).unwrap();
        assert_eq!(db.get(FIRST_UID).unwrap().credential, Credential::None);
        // Nothing to renew without one.
        assert_eq!(db.renew(FIRST_UID, record("secret")), Err(AccountError::Invalid));
        // Its record stays out of the log.
        db.set_password(FIRST_UID, Some(record("secret")), NOW).unwrap();
        assert!(!std::format!("{db:?}").contains("argon2"));
    }

    #[test]
    fn the_lock_screens_password_becomes_the_first_accounts_once() {
        let mut db = Database::first();
        // Until it is handed over, the first account waits for it.
        assert!(db.awaits_password(FIRST_UID) && !db.awaits_password(FIRST_UID + 1));
        db.adopt(record("kept").as_str(), NOW).unwrap();
        assert!(!db.awaits_password(FIRST_UID));
        assert!(matches!(&db.get(FIRST_UID).unwrap().credential, Credential::Set(r) if r.verify(b"kept")));
        assert_eq!(db.adopt(record("again").as_str(), NOW), Err(AccountError::Invalid));
        // One that could not be read keeps the account from signing in, as
        // it kept the lock screen locked.
        let mut db = Database::first();
        db.adopt("$argon2i$v=19$m=64,t=1,p=1$c2FsdHNhbHQ$x", NOW).unwrap();
        let first = db.get(FIRST_UID).unwrap();
        assert!(!first.can_sign_in() && first.account(0).damaged && first.account(0).password);
        // Once the first account has signed in, nothing is handed over.
        let mut db = Database::first();
        db.signed_in(FIRST_UID, NOW).unwrap();
        assert_eq!(db.adopt(record("late").as_str(), NOW), Err(AccountError::Invalid));
        assert_eq!(db.get(FIRST_UID).unwrap().last_sign_in, NOW);
        // A lock screen that kept none says so: the account signs in as it
        // is, without a password.
        let mut db = Database::first();
        db.adopt("", NOW).unwrap();
        assert!(!db.awaits_password(FIRST_UID) && db.get(FIRST_UID).unwrap().credential == Credential::None);
        assert_eq!(db.adopt(record("late").as_str(), NOW), Err(AccountError::Invalid));
        // With no lock screen to hand anything over, nothing is waited for.
        let mut db = Database::first();
        db.adopt_nothing();
        assert!(!db.awaits_password(FIRST_UID));
    }

    #[test]
    fn what_is_kept_reads_back_as_it_was() {
        let mut db = Database::first();
        db.set_password(FIRST_UID, Some(record("one")), NOW).unwrap();
        let alice = make(&mut db, "Zoë 山田", "alice", Kind::Standard);
        db.set_disabled(alice, true).unwrap();
        db.signed_in(FIRST_UID, NOW + 5).unwrap();
        let text = db.record();
        assert!(text.starts_with("{\"format\":1,") && text.ends_with('\n'));
        let back = Database::parse(text.as_bytes()).unwrap();
        assert_eq!(back, db);
        assert_eq!(back.record(), text);
    }

    #[test]
    fn a_damaged_password_record_stays_damaged() {
        let mut db = Database::first();
        let alice = make(&mut db, "Alice", "alice", Kind::Standard);
        db.set_password(alice, Some(record("pass")), NOW).unwrap();
        // The parameters of its record changed beyond what checking may
        // cost: alice cannot sign in, and is never without a password.
        let text = db.record().replace("m=64,t=1,p=1", "m=4194304,t=1,p=1");
        let back = Database::parse(text.as_bytes()).unwrap();
        let a = back.get(alice).unwrap();
        assert!(matches!(a.credential, Credential::Damaged(_, RecordError::Unsafe)) && !a.can_sign_in());
        assert_eq!(Database::parse(back.record().as_bytes()).unwrap(), back);
        // The others sign in.
        assert!(back.get(FIRST_UID).unwrap().can_sign_in());
    }

    #[test]
    fn what_is_kept_is_checked_as_it_is_read_back() {
        let db = Database::first();
        let good = db.record();
        let damaged = |from: &str, to: &str| {
            let text = good.replace(from, to);
            assert_ne!(text, good, "{from} is not in the record");
            Database::parse(text.as_bytes())
        };
        assert!(matches!(Database::parse(b""), Err(DatabaseError::Malformed(_))));
        assert!(matches!(Database::parse(b"{}"), Err(DatabaseError::Malformed(_))));
        assert!(matches!(Database::parse(&std::vec![b' '; MAX_RECORD + 1]), Err(DatabaseError::TooLarge)));
        assert_eq!(damaged("\"format\":1", "\"format\":2"), Err(DatabaseError::Format(2)));
        assert!(matches!(
            damaged("\"adoptable\":true", "\"adoptable\":true,\"x\":1"),
            Err(DatabaseError::Malformed(_))
        ));
        assert!(matches!(damaged("\"kind\":\"administrator\"", "\"kind\":\"root\""), Err(DatabaseError::Malformed(_))));
        for (from, to) in [
            ("\"uid\":1000", "\"uid\":999"),
            ("\"uid\":1000", "\"uid\":1001"),
            ("\"next_uid\":1001", "\"next_uid\":1000"),
            ("\"next_uid\":1001", "\"next_uid\":60001"),
            ("\"name\":\"user\"", "\"name\":\"../x\""),
            ("\"name\":\"user\"", "\"name\":\"\""),
            ("\"full_name\":\"User\"", "\"full_name\":\" User\""),
            ("\"full_name\":\"User\"", "\"full_name\":\"a\\u0007b\""),
            ("\"accounts\":[{", "\"accounts\":[],\"x\":[{"),
        ] {
            assert!(damaged(from, to).is_err(), "{from} -> {to}");
        }
        // Two accounts of one user id, or one login name.
        let mut two = Database::first();
        make(&mut two, "Alice", "alice", Kind::Standard);
        let text = two.record();
        assert!(Database::parse(text.replace("\"uid\":1001", "\"uid\":1000").as_bytes()).is_err());
        assert!(Database::parse(text.replace("\"name\":\"alice\"", "\"name\":\"user\"").as_bytes()).is_err());
        // A name the system took for itself since the account was made
        // still signs in.
        let old = good.replace("\"name\":\"user\"", "\"name\":\"guest\"");
        assert_eq!(Database::parse(old.as_bytes()).unwrap().get(FIRST_UID).unwrap().name, "guest");
    }

    #[test]
    fn errors_say_what_was_damaged() {
        let e = Database::parse(b"[").unwrap_err();
        assert!(e.to_string().starts_with("the record of the accounts is damaged: "), "{e}");
        assert!(DatabaseError::Format(9).to_string().contains("format 9"));
    }
}
