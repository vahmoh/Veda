// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `accounts::password`.

use super::*;

const SALT: &[u8; SALT_LEN] = b"0123456789abcdef";

/// Cheap parameters: the tests check what records say, not their cost.
fn cheap() -> Params {
    Params::new(64, 1, 1, Some(HASH_LEN)).unwrap()
}

fn record(password: &str) -> Record {
    Record::create_with(password.as_bytes(), SALT, cheap()).unwrap()
}

#[test]
fn a_record_knows_its_password_alone() {
    let r = record("correct horse");
    assert!(r.verify(b"correct horse"));
    assert!(!r.verify(b"correct hors"));
    assert!(!r.verify(b"Correct horse"));
    assert!(!r.verify(b""));
    // Read back, it says the same.
    let back = Record::parse(r.as_str()).unwrap();
    assert!(back.verify(b"correct horse") && !back.verify(b"wrong"));
}

#[test]
fn records_are_argon2id_with_their_salt_and_parameters() {
    // As a new record is made: Argon2's defaults (OWASP's choice).
    let r = Record::create(b"1234", SALT).unwrap();
    assert!(r.as_str().starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{}", r.as_str());
    assert!(r.verify(b"1234") && !r.outdated());
    // The same password with another salt has another hash.
    let other = Record::create_with(b"same", b"fedcba9876543210", cheap()).unwrap();
    assert_ne!(record("same").as_str(), other.as_str());
    // A weaker record is hashed anew when next typed.
    assert!(record("old").outdated());
    // What hashes the password stays out of the log.
    assert_eq!(std::format!("{r:?}"), "Record(..)");
}

#[test]
fn records_read_back_are_checked() {
    let good = record("pass").as_str().to_string();
    assert_eq!(Record::parse(""), Err(RecordError::Malformed));
    assert_eq!(Record::parse("not a record"), Err(RecordError::Malformed));
    assert_eq!(Record::parse(&good[..good.len() - 5]), Err(RecordError::Malformed));
    assert_eq!(Record::parse(&std::format!("{good}{}", "A".repeat(MAX_RECORD))), Err(RecordError::Malformed));
    // Only Argon2id 1.3.
    assert_eq!(Record::parse(&good.replace("argon2id", "argon2i")), Err(RecordError::Unsupported));
    assert_eq!(Record::parse(&good.replace("argon2id", "argon2d")), Err(RecordError::Unsupported));
    assert_eq!(Record::parse(&good.replace("v=19", "v=16")), Err(RecordError::Unsupported));
    // Nothing that would take all of the machine's memory or time.
    assert_eq!(Record::parse(&good.replace("m=64", "m=4194304")), Err(RecordError::Unsafe));
    assert_eq!(Record::parse(&good.replace("t=1", "t=1000")), Err(RecordError::Unsafe));
    assert_eq!(Record::parse(&good.replace("m=64,t=1,p=1", "m=1024,t=1,p=64")), Err(RecordError::Unsafe));
    // A record whose parameters were changed knows no password.
    let changed = Record::parse(&good.replace("t=1", "t=2")).unwrap();
    assert!(!changed.verify(b"pass"));
    // White space around it, as an editor leaves it, is not part of it.
    assert!(Record::parse(&std::format!("{good}\n")).unwrap().verify(b"pass"));
}

#[test]
fn short_salts_are_refused() {
    assert_eq!(Record::create_with(b"pass", b"salt", cheap()), Err(RecordError::Unsafe));
    // Eight bytes of salt ("saltsalt"), which PHC strings may have, are
    // not taken.
    let short = "$argon2id$v=19$m=64,t=1,p=1$c2FsdHNhbHQ$vgKvRqbW5RUmsZlFLtCxKXCYhrjhVEV4bE3DzAqKaog";
    assert_eq!(Record::parse(short), Err(RecordError::Unsafe));
}

#[test]
fn new_passwords_are_long_enough_and_not_too_long() {
    assert_eq!(acceptable("abc"), Err(AccountError::TooShort));
    assert_eq!(acceptable(""), Err(AccountError::TooShort));
    assert_eq!(acceptable("1234"), Ok(()));
    // Characters, not bytes: four letters with accents are four.
    assert_eq!(acceptable("éèêë"), Ok(()));
    assert_eq!(acceptable(&"a".repeat(MAX_PASSWORD)), Ok(()));
    assert_eq!(acceptable(&"a".repeat(MAX_PASSWORD + 1)), Err(AccountError::TooLong));
}
