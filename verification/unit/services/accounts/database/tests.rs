// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `accounts::database`.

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
    assert!(matches!(damaged("\"adoptable\":true", "\"adoptable\":true,\"x\":1"), Err(DatabaseError::Malformed(_))));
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
