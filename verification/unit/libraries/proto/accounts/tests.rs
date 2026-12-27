// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::accounts`.

use alloc::string::ToString;
use alloc::vec::Vec;

use ipc::{Decode, Decoder, Encode, Encoder};

use super::*;

fn roundtrip<T: Encode + Decode>(v: T) -> T {
    let mut e = Encoder::new();
    v.encode(&mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    let out = T::decode(&mut d).unwrap();
    d.finish().unwrap();
    out
}

fn account() -> Account {
    Account {
        uid: 1001,
        name: "alice".into(),
        full_name: "Alice Lidell".into(),
        kind: Kind::Standard,
        home: "/home/alice".into(),
        password: true,
        disabled: false,
        damaged: false,
        created: 1_700_000_000,
        last_sign_in: 0,
        wait_s: 30,
    }
}

#[test]
fn accounts_say_what_they_are_on_the_wire() {
    assert_eq!(roundtrip(account()), account());
    let session = Session { id: 7, uid: 1001 };
    assert_eq!(roundtrip(session), session);
    let new =
        NewAccount { full_name: "Bob".into(), name: "bob".into(), kind: Kind::Administrator, password: "x".into() };
    assert_eq!(roundtrip(new.clone()), new);
    for event in [AccountEvent::AccountsChanged {}, AccountEvent::SessionChanged {}] {
        assert_eq!(roundtrip(event.clone()), event);
    }
    let refused: Result<Session, AccountError> = Err(AccountError::Throttled);
    assert_eq!(roundtrip(refused), refused);
}

#[test]
fn a_new_accounts_password_stays_out_of_the_log() {
    let new =
        NewAccount { full_name: "Bob".into(), name: "bob".into(), kind: Kind::Standard, password: "secret".into() };
    let shown = alloc::format!("{new:?}");
    assert!(!shown.contains("secret") && shown.contains("bob"), "{shown}");
}

#[test]
fn requests_that_hash_are_answered_apart() {
    for m in [method::SIGN_IN, method::UNLOCK, method::CREATE, method::REMOVE, method::SET_PASSWORD] {
        assert!(method::hashes(m));
    }
    assert!(method::hashes(method::SET_KIND) && method::hashes(method::SET_DISABLED));
    // Those that do not are the protocol's own dispatch's.
    for m in [1, 2, 3, 6, 9, 13, 14] {
        assert!(!method::hashes(m), "{m}");
    }
}

#[test]
fn the_links_copies_of_passwords_are_wiped() {
    let mut r = AccountsRequest::SetPassword { uid: 1000, authorization: "old one".into(), new: "new one".into() };
    r.wipe();
    let AccountsRequest::SetPassword { authorization, new, .. } = &r else { unreachable!() };
    assert!(authorization.is_empty() && new.is_empty());
    let mut r = AccountsRequest::Create {
        authorization: "mine".into(),
        account: NewAccount {
            full_name: "B".into(),
            name: "b".into(),
            kind: Kind::Standard,
            password: "theirs".into(),
        },
    };
    r.wipe();
    let AccountsRequest::Create { authorization, account } = &r else { unreachable!() };
    assert!(authorization.is_empty() && account.password.is_empty() && account.name == "b");
}

#[test]
fn unanswered_requests_say_what_they_were() {
    let r = AccountsRequest::SetKind { authorization: String::new(), uid: 1002, kind: Kind::Standard };
    assert_eq!(
        r.unanswered(LinkError::NotRunning),
        AccountsReply::Changed { change: Change::Kind, uid: Some(1002), result: Err(LinkError::NotRunning) }
    );
    assert_eq!(
        AccountsRequest::List.unanswered(LinkError::NotResponding),
        AccountsReply::List(Err(LinkError::NotResponding))
    );
}

#[test]
fn refusals_say_what_to_do() {
    assert!(AccountError::TooShort.to_string().contains(&MIN_PASSWORD.to_string()));
    assert!(AccountError::TooLong.to_string().contains(&MAX_PASSWORD.to_string()));
    assert!(AccountError::InvalidName.to_string().contains(&MAX_NAME.to_string()));
    assert!(AccountError::InvalidFullName.to_string().contains(&MAX_FULL_NAME.to_string()));
    let e = LinkError::Accounts(AccountError::WrongPassword);
    assert_eq!(e.to_string(), AccountError::WrongPassword.to_string());
    // Every refusal is a sentence.
    for code in 1..=22u32 {
        let mut enc = Encoder::new();
        code.encode(&mut enc);
        let e = AccountError::decode(&mut Decoder::new(&enc.bytes, Vec::new())).unwrap();
        let s = e.to_string();
        assert!(s.ends_with('.') && s.chars().next().unwrap().is_uppercase(), "{s}");
    }
}

#[test]
fn kinds_have_names_for_people() {
    assert_eq!((Kind::Administrator.label(), Kind::Standard.label()), ("Administrator", "Standard"));
}
