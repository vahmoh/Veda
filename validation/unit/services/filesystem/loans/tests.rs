// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::loans`.

use super::*;
use crate::paths;

fn comps(path: &str) -> Vec<&str> {
    paths::components(path).unwrap()
}

const SECRET: [u8; LOAN_SIZE] = [7; LOAN_SIZE];

#[test]
fn a_loan_is_taken_once_for_its_place() {
    let mut loans = Loans::new();
    loans.lend(1, (&comps("/home/user/Documents"), None), SECRET, 0).unwrap();
    // Another place, or another secret: no loan, and it stays.
    assert!(loans.take(&SECRET, &comps("/home/user/Pictures"), 1).is_none());
    assert!(loans.take(&SECRET, &comps("/home/user"), 1).is_none());
    assert!(loans.take(&SECRET, &comps("/home/user/Documents/a"), 1).is_none());
    let mut other = SECRET;
    other[LOAN_SIZE - 1] ^= 1;
    assert!(loans.take(&other, &comps("/home/user/Documents"), 1).is_none());
    assert!(loans.take(&SECRET[..LOAN_SIZE - 1], &comps("/home/user/Documents"), 1).is_none());
    assert!(loans.take(&[], &comps("/home/user/Documents"), 1).is_none());
    // Its own: once.
    assert!(loans.take(&SECRET, &comps("/home/user/Documents"), 1).is_some());
    assert!(loans.take(&SECRET, &comps("/home/user/Documents"), 2).is_none());
}

#[test]
fn a_loan_lapses() {
    let mut loans = Loans::new();
    loans.lend(1, (&comps("/a"), None), SECRET, 100).unwrap();
    assert!(loans.take(&SECRET, &comps("/a"), 100 + LAPSE_NS - 1).is_some());
    loans.lend(1, (&comps("/a"), None), [8; LOAN_SIZE], 100).unwrap();
    assert!(loans.take(&[8; LOAN_SIZE], &comps("/a"), 100 + LAPSE_NS).is_none());
    // And as its lender's connection closes.
    loans.lend(1, (&comps("/a"), None), SECRET, 0).unwrap();
    loans.lend(2, (&comps("/b"), None), [9; LOAN_SIZE], 0).unwrap();
    assert!(loans.forget(1).is_empty());
    assert!(loans.take(&SECRET, &comps("/a"), 1).is_none());
    assert!(loans.take(&[9; LOAN_SIZE], &comps("/b"), 1).is_some());
}

#[test]
fn a_lender_holds_a_few_untaken_loans() {
    let mut loans = Loans::new();
    for i in 0..MAX_UNTAKEN {
        loans.lend(1, (&comps("/a"), None), [i as u8; LOAN_SIZE], 0).unwrap();
    }
    assert_eq!(loans.lend(1, (&comps("/a"), None), [99; LOAN_SIZE], 0), Err(FsError::TooMany));
    // Others lend as before; and one taken, lapsed or taken back makes
    // room.
    loans.lend(2, (&comps("/a"), None), [99; LOAN_SIZE], 0).unwrap();
    assert!(loans.take(&[0; LOAN_SIZE], &comps("/a"), 1).is_some());
    loans.lend(1, (&comps("/a"), None), [100; LOAN_SIZE], 1).unwrap();
    assert_eq!(loans.lend(1, (&comps("/a"), None), [101; LOAN_SIZE], 1), Err(FsError::TooMany));
    assert_eq!(loans.take_back(1, &[1; LOAN_SIZE]), None);
    loans.lend(1, (&comps("/a"), None), [101; LOAN_SIZE], 1).unwrap();
    assert_eq!(loans.lend(1, (&comps("/a"), None), [102; LOAN_SIZE], 1), Err(FsError::TooMany));
    loans.lend(1, (&comps("/a"), None), [102; LOAN_SIZE], LAPSE_NS).unwrap();
}

/// A loan of `path` from connection 1, taken and held by connection 2.
fn held(loans: &mut Loans, path: &str, secret: [u8; LOAN_SIZE]) -> u64 {
    loans.lend(1, (&comps(path), None), secret, 0).unwrap();
    let taken = loans.take(&secret, &comps(path), 1).unwrap();
    let id = taken.id();
    loans.hold(taken, 2);
    id
}

#[test]
fn a_held_loan_is_taken_back_by_its_lender() {
    let mut loans = Loans::new();
    let documents = held(&mut loans, "/home/user/Documents", SECRET);
    let pictures = held(&mut loans, "/home/user/Pictures", [8; LOAN_SIZE]);
    assert_ne!(documents, pictures);
    // Another secret, or another connection with the secret, takes
    // back nothing.
    let mut other = SECRET;
    other[0] ^= 1;
    assert_eq!(loans.take_back(1, &other), None);
    assert_eq!(loans.take_back(1, &SECRET[1..]), None);
    assert_eq!(loans.take_back(2, &SECRET), None);
    assert_eq!(loans.take_back(3, &SECRET), None);
    // Its lender, with its secret: the place, out of the borrower's view.
    let back = TakenBack { borrower: 2, id: documents, path: "/home/user/Documents".into() };
    assert_eq!(loans.take_back(1, &SECRET), Some(back));
    // Once; the other stays.
    assert_eq!(loans.take_back(1, &SECRET), None);
    assert_eq!(loans.take_back(1, &[8; LOAN_SIZE]).map(|b| b.id), Some(pictures));
}

#[test]
fn a_loan_not_taken_yet_is_taken_back() {
    let mut loans = Loans::new();
    loans.lend(1, (&comps("/a"), None), SECRET, 0).unwrap();
    loans.lend(1, (&comps("/b"), None), [8; LOAN_SIZE], 0).unwrap();
    // By another connection: it stays.
    assert_eq!(loans.take_back(2, &SECRET), None);
    assert!(loans.take(&[8; LOAN_SIZE], &comps("/b"), 1).is_some());
    // By its lender: there is no place to take back yet, and it can be
    // taken no more.
    assert_eq!(loans.take_back(1, &SECRET), None);
    assert!(loans.take(&SECRET, &comps("/a"), 1).is_none());
}

#[test]
fn a_taken_loan_not_held_has_nothing_to_take_back() {
    // Its place did not join a view (the taker reached it already).
    let mut loans = Loans::new();
    loans.lend(1, (&comps("/a"), None), SECRET, 0).unwrap();
    assert!(loans.take(&SECRET, &comps("/a"), 1).is_some());
    assert_eq!(loans.take_back(1, &SECRET), None);
    assert!(loans.forget(1).is_empty());
}

#[test]
fn held_loans_end_with_their_connections() {
    let mut loans = Loans::new();
    let documents = held(&mut loans, "/home/user/Documents", SECRET);
    let page = held(&mut loans, "/home/user/page.html", [8; LOAN_SIZE]);
    // Another lender's, held by another borrower.
    loans.lend(3, (&comps("/tmp/x"), None), [9; LOAN_SIZE], 0).unwrap();
    let other = loans.take(&[9; LOAN_SIZE], &comps("/tmp/x"), 1).unwrap();
    let x = other.id();
    loans.hold(other, 4);
    loans.lend(1, (&comps("/tmp/untaken"), None), [10; LOAN_SIZE], 0).unwrap();
    // As the lender's connection closes, its places are taken back, and
    // what it did not lend stays.
    let mut back = loans.forget(1);
    back.sort_by_key(|b| b.id);
    let paths: Vec<(u64, u64, &str)> = back.iter().map(|b| (b.borrower, b.id, b.path.as_str())).collect();
    assert_eq!(paths, [(2, documents, "/home/user/Documents"), (2, page, "/home/user/page.html")]);
    assert!(loans.take(&[10; LOAN_SIZE], &comps("/tmp/untaken"), 1).is_none());
    // As a borrower's closes, what it held is forgotten: nothing to take
    // back, then or after.
    assert!(loans.forget(4).is_empty());
    assert_eq!(loans.take_back(3, &[9; LOAN_SIZE]), None);
    assert!(loans.forget(3).is_empty());
    assert_ne!(x, documents);
}

#[test]
fn a_loan_knows_where_links_led() {
    let mut loans = Loans::new();
    loans.lend(1, (&comps("/a/link"), Some(&comps("/b"))), SECRET, 0).unwrap();
    // It is for the place that was named.
    assert!(loans.take(&SECRET, &comps("/b"), 1).is_none());
    let taken = loans.take(&SECRET, &comps("/a/link"), 1).unwrap();
    assert_eq!(taken.led(), Some(comps("/b")));
    loans.hold(taken, 2);
    assert_eq!(loans.take_back(1, &SECRET).unwrap().path, "/a/link");
}
