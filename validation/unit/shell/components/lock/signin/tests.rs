// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `lock::signin`.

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
