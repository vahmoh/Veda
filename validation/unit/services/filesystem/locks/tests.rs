// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::locks`.

use super::*;
use alloc::vec;

const FILE: FileId = (1, 10);
const OTHER_FILE: FileId = (1, 11);
const P1: Owner = Owner::Process(1);
const P2: Owner = Owner::Process(2);
const P3: Owner = Owner::Process(3);
const O1: Owner = Owner::Open(1);
const O2: Owner = Owner::Open(2);
const O3: Owner = Owner::Open(3);

fn bytes(kind: Option<Kind>, start: u64, end: u64) -> Request {
    Request { whole: false, kind, start, end }
}

fn whole(kind: Option<Kind>) -> Request {
    Request { whole: true, kind, start: 0, end: LOCK_END }
}

fn shared(start: u64, end: u64) -> Request {
    bytes(Some(Kind::Shared), start, end)
}

fn exclusive(start: u64, end: u64) -> Request {
    bytes(Some(Kind::Exclusive), start, end)
}

fn unlock(start: u64, end: u64) -> Request {
    bytes(None, start, end)
}

/// `owner`'s locks on `file`'s bytes: kind, first and last byte.
fn held(locks: &Locks, file: FileId, owner: Owner) -> Vec<(Kind, u64, u64)> {
    locks
        .files
        .get(&file)
        .map_or(vec![], |f| f.bytes.iter().filter(|l| l.owner == owner).map(|l| (l.kind, l.start, l.end)).collect())
}

/// The number of the request that `outcome` says waits.
fn waiter(outcome: Result<Outcome, FsError>) -> u64 {
    match outcome {
        Ok(Outcome::Waiting(id)) => id,
        other => panic!("not waiting: {other:?}"),
    }
}

#[test]
fn flock_locks_are_shared_or_exclusive() {
    let mut locks = Locks::new();
    assert_eq!(locks.lock(FILE, O1, whole(Some(Kind::Shared)), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(FILE, O2, whole(Some(Kind::Shared)), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(FILE, O3, whole(Some(Kind::Exclusive)), false), Err(FsError::Busy));
    // The same again changes nothing; another file is apart.
    assert_eq!(locks.lock(FILE, O1, whole(Some(Kind::Shared)), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(OTHER_FILE, O3, whole(Some(Kind::Exclusive)), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(FILE, O1, whole(None), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(FILE, O2, whole(None), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(FILE, O3, whole(Some(Kind::Exclusive)), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(FILE, O1, whole(Some(Kind::Shared)), false), Err(FsError::Busy));
    // Unlocking what is not held is no error.
    assert_eq!(locks.lock(FILE, O2, whole(None), false), Ok(Outcome::Done));
    // Only open files hold them.
    assert_eq!(locks.lock(FILE, P1, whole(Some(Kind::Shared)), false), Err(FsError::Invalid));
    assert_eq!(locks.count, 2);
}

#[test]
fn a_flock_lock_changing_kind_goes_first() {
    let mut locks = Locks::new();
    locks.lock(FILE, O1, whole(Some(Kind::Shared)), false).unwrap();
    locks.lock(FILE, O2, whole(Some(Kind::Shared)), false).unwrap();
    // Refused: the shared lock it held is gone, as on Linux.
    assert_eq!(locks.lock(FILE, O1, whole(Some(Kind::Exclusive)), false), Err(FsError::Busy));
    assert_eq!(locks.lock(FILE, O2, whole(Some(Kind::Exclusive)), false), Ok(Outcome::Done));
    // To shared, alone: granted at once.
    assert_eq!(locks.lock(FILE, O2, whole(Some(Kind::Shared)), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(FILE, O1, whole(Some(Kind::Shared)), false), Ok(Outcome::Done));
    assert_eq!(locks.count, 2);
}

#[test]
fn flock_locks_and_locks_on_bytes_are_apart() {
    let mut locks = Locks::new();
    locks.lock(FILE, O1, whole(Some(Kind::Exclusive)), false).unwrap();
    assert_eq!(locks.lock(FILE, P1, exclusive(0, LOCK_END), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(FILE, O2, exclusive(5, 5), false), Err(FsError::Busy));
    assert_eq!(locks.test(FILE, O2, Some(Kind::Shared), 0, 0).map(|l| l.owner), Some(P1));
    // flock's are not in the way of a test of bytes.
    locks.lock(FILE, P1, unlock(0, LOCK_END), false).unwrap();
    assert_eq!(locks.test(FILE, P2, Some(Kind::Exclusive), 0, LOCK_END), None);
}

#[test]
fn one_owners_locks_on_bytes_replace_and_merge() {
    let mut locks = Locks::new();
    locks.lock(FILE, P1, exclusive(0, 9), false).unwrap();
    locks.lock(FILE, P1, shared(10, 19), false).unwrap();
    locks.lock(FILE, P1, shared(20, 29), false).unwrap();
    // Of one kind and touching: merged.
    assert_eq!(held(&locks, FILE, P1), [(Kind::Exclusive, 0, 9), (Kind::Shared, 10, 29)]);
    // Replaced in the middle: split.
    locks.lock(FILE, P1, exclusive(15, 16), false).unwrap();
    assert_eq!(
        held(&locks, FILE, P1),
        [(Kind::Exclusive, 0, 9), (Kind::Shared, 10, 14), (Kind::Exclusive, 15, 16), (Kind::Shared, 17, 29)]
    );
    // An unlock in the middle leaves both sides.
    locks.lock(FILE, P1, unlock(5, 12), false).unwrap();
    assert_eq!(
        held(&locks, FILE, P1),
        [(Kind::Exclusive, 0, 4), (Kind::Shared, 13, 14), (Kind::Exclusive, 15, 16), (Kind::Shared, 17, 29)]
    );
    // One lock over all of them, and past them, makes one.
    locks.lock(FILE, P1, shared(0, LOCK_END), false).unwrap();
    assert_eq!(held(&locks, FILE, P1), [(Kind::Shared, 0, LOCK_END)]);
    // A lock touching another of its kind joins it, at either end.
    locks.lock(FILE, P2, exclusive(100, 199), false).unwrap_err();
    locks.lock(FILE, P1, unlock(0, LOCK_END), false).unwrap();
    locks.lock(FILE, P2, exclusive(100, 199), false).unwrap();
    locks.lock(FILE, P2, exclusive(200, 299), false).unwrap();
    locks.lock(FILE, P2, exclusive(50, 99), false).unwrap();
    assert_eq!(held(&locks, FILE, P2), [(Kind::Exclusive, 50, 299)]);
    assert_eq!(locks.count, 1);
    locks.lock(FILE, P2, unlock(0, LOCK_END), false).unwrap();
    assert_eq!(locks.count, 0);
    assert!(locks.files.is_empty());
}

#[test]
fn locks_on_bytes_are_in_each_others_way_but_for_one_owners() {
    let mut locks = Locks::new();
    locks.lock(FILE, P1, shared(0, 9), false).unwrap();
    // Shared and shared go together; exclusive does not.
    assert_eq!(locks.lock(FILE, P2, shared(5, 14), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(FILE, P3, exclusive(9, 9), false), Err(FsError::Busy));
    assert_eq!(locks.lock(FILE, P3, exclusive(15, 20), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(FILE, P1, shared(20, 20), false), Err(FsError::Busy));
    // An owner's own locks are never in its way.
    assert_eq!(locks.lock(FILE, P1, exclusive(0, 4), false), Ok(Outcome::Done));
    // An open file's locks and a process's are in each other's way.
    assert_eq!(locks.lock(FILE, O1, shared(0, 0), false), Err(FsError::Busy));
    assert_eq!(locks.lock(FILE, O1, shared(5, 5), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(FILE, P2, exclusive(5, 5), false), Err(FsError::Busy));
    // Bytes that end before they start, or past the largest offset.
    assert_eq!(locks.lock(FILE, P1, shared(5, 4), false), Err(FsError::Invalid));
    assert_eq!(locks.lock(FILE, P1, shared(0, LOCK_END + 1), false), Err(FsError::Invalid));
}

#[test]
fn a_test_finds_the_first_lock_in_the_way_as_linux_lists_them() {
    let mut locks = Locks::new();
    // P2 came first: its locks come first, whatever their bytes.
    locks.lock(FILE, P2, shared(50, 59), false).unwrap();
    locks.lock(FILE, P1, exclusive(0, 9), false).unwrap();
    locks.lock(FILE, P2, shared(10, 19), false).unwrap();
    let found = |kind, start, end| locks.test(FILE, P3, Some(kind), start, end);
    assert_eq!(found(Kind::Exclusive, 0, LOCK_END), Some(Lock { owner: P2, kind: Kind::Shared, start: 10, end: 19 }));
    assert_eq!(found(Kind::Shared, 0, LOCK_END), Some(Lock { owner: P1, kind: Kind::Exclusive, start: 0, end: 9 }));
    assert_eq!(found(Kind::Shared, 10, 100), None);
    // Its own are no answer; for no kind, they are.
    assert_eq!(locks.test(FILE, P1, Some(Kind::Exclusive), 0, 9), None);
    assert_eq!(locks.test(FILE, P2, None, 0, LOCK_END).map(|l| l.start), Some(10));
    assert_eq!(locks.test(FILE, P3, None, 0, LOCK_END), None);
    assert_eq!(locks.test(OTHER_FILE, P3, Some(Kind::Exclusive), 0, LOCK_END), None);
    // A process that unlocks all and locks again comes last.
    locks.lock(FILE, P2, unlock(0, LOCK_END), false).unwrap();
    locks.lock(FILE, P2, shared(10, 19), false).unwrap();
    assert_eq!(locks.test(FILE, P3, Some(Kind::Exclusive), 0, LOCK_END).map(|l| l.owner), Some(P1));
}

#[test]
fn waiting_requests_are_granted_in_the_order_they_came() {
    let mut locks = Locks::new();
    locks.lock(FILE, P1, exclusive(0, 9), false).unwrap();
    let a = waiter(locks.lock(FILE, P2, exclusive(0, 0), true));
    let b = waiter(locks.lock(FILE, P3, shared(5, 5), true));
    let c = waiter(locks.lock(FILE, O1, exclusive(0, 9), true));
    assert!(locks.notices().is_empty());
    // Half of it goes: the request for those bytes alone is granted.
    locks.lock(FILE, P1, unlock(0, 4), false).unwrap();
    assert_eq!(locks.notices(), [Notice { waiter: a, result: Ok(true) }]);
    // The rest: P3 is granted, the open file waits for both.
    locks.lock(FILE, P1, unlock(0, LOCK_END), false).unwrap();
    assert_eq!(locks.notices(), [Notice { waiter: b, result: Ok(true) }]);
    locks.lock(FILE, P2, unlock(0, LOCK_END), false).unwrap();
    assert!(locks.notices().is_empty());
    locks.lock(FILE, P3, unlock(0, LOCK_END), false).unwrap();
    assert_eq!(locks.notices(), [Notice { waiter: c, result: Ok(true) }]);
    assert_eq!(held(&locks, FILE, O1), [(Kind::Exclusive, 0, 9)]);
}

#[test]
fn a_grant_that_frees_bytes_lets_those_before_it_go() {
    let mut locks = Locks::new();
    // P2 holds 0..=9 exclusively and waits to share it all with P3.
    locks.lock(FILE, P2, exclusive(0, 9), false).unwrap();
    locks.lock(FILE, P3, exclusive(20, 29), false).unwrap();
    let first = waiter(locks.lock(FILE, P1, shared(5, 5), true));
    let second = waiter(locks.lock(FILE, P2, shared(0, 29), true));
    // P3's lock goes: P2's request is granted, and its exclusive lock
    // becoming shared lets P1's go too.
    locks.lock(FILE, P3, unlock(0, LOCK_END), false).unwrap();
    assert_eq!(
        locks.notices(),
        [Notice { waiter: second, result: Ok(true) }, Notice { waiter: first, result: Ok(true) }]
    );
}

#[test]
fn flock_requests_wait_too() {
    let mut locks = Locks::new();
    locks.lock(FILE, O1, whole(Some(Kind::Shared)), false).unwrap();
    locks.lock(FILE, O2, whole(Some(Kind::Shared)), false).unwrap();
    // A change to exclusive gives up the shared lock, then waits.
    let w = waiter(locks.lock(FILE, O1, whole(Some(Kind::Exclusive)), true));
    assert_eq!(locks.lock(FILE, O3, whole(Some(Kind::Exclusive)), false), Err(FsError::Busy));
    locks.lock(FILE, O2, whole(None), false).unwrap();
    assert_eq!(locks.notices(), [Notice { waiter: w, result: Ok(false) }]);
    assert_eq!(locks.files[&FILE].whole, [(1, Kind::Exclusive)]);
}

#[test]
fn a_waiter_that_gives_up_waits_no_more() {
    let mut locks = Locks::new();
    locks.lock(FILE, P1, exclusive(0, 0), false).unwrap();
    let w = waiter(locks.lock(FILE, P2, exclusive(0, 0), true));
    locks.cancel(w);
    locks.lock(FILE, P1, unlock(0, 0), false).unwrap();
    assert!(locks.notices().is_empty());
    assert!(!locks.holds(FILE, P2));
}

#[test]
fn two_processes_waiting_for_each_other_deadlock() {
    let mut locks = Locks::new();
    locks.lock(FILE, P1, exclusive(0, 0), false).unwrap();
    locks.lock(FILE, P2, exclusive(1, 1), false).unwrap();
    let w = waiter(locks.lock(FILE, P1, exclusive(1, 1), true));
    // P2 would wait for P1, which waits for P2.
    assert_eq!(locks.lock(FILE, P2, exclusive(0, 0), true), Err(FsError::Deadlock));
    // Without waiting it is only busy; P1's request still waits.
    assert_eq!(locks.lock(FILE, P2, exclusive(0, 0), false), Err(FsError::Busy));
    locks.lock(FILE, P2, unlock(1, 1), false).unwrap();
    assert_eq!(locks.notices(), [Notice { waiter: w, result: Ok(true) }]);
}

#[test]
fn deadlocks_are_found_through_other_processes() {
    let mut locks = Locks::new();
    for (n, owner) in [P1, P2, P3].into_iter().enumerate() {
        locks.lock(FILE, owner, exclusive(n as u64, n as u64), false).unwrap();
    }
    // P1 waits for P2, P2 for P3 (on another file's lock too).
    waiter(locks.lock(FILE, P1, exclusive(1, 1), true));
    locks.lock(OTHER_FILE, P3, exclusive(0, 0), false).unwrap();
    waiter(locks.lock(OTHER_FILE, P2, shared(0, 0), true));
    assert_eq!(locks.lock(FILE, P3, exclusive(0, 0), true), Err(FsError::Deadlock));
    // An open file's waits are not followed, nor is a wait on one.
    assert!(locks.lock(FILE, O1, exclusive(2, 2), true).is_ok());
    locks.lock(FILE, O2, exclusive(10, 10), false).unwrap();
    assert!(locks.lock(FILE, P3, exclusive(10, 10), true).is_ok());
}

#[test]
fn deadlocks_are_followed_as_deep_as_linux_follows_them() {
    // Processes 1..=n each hold byte n, and wait for byte n + 1: a
    // request of process n + 1 for byte 1 closes the circle.
    for n in [MAX_DEADLOCK_HOPS, MAX_DEADLOCK_HOPS + 1] {
        let mut locks = Locks::new();
        for p in 1..=n as u64 + 1 {
            locks.lock(FILE, Owner::Process(p), exclusive(p, p), false).unwrap();
        }
        for p in 1..=n as u64 {
            waiter(locks.lock(FILE, Owner::Process(p), exclusive(p + 1, p + 1), true));
        }
        let last = Owner::Process(n as u64 + 1);
        let r = locks.lock(FILE, last, exclusive(1, 1), true);
        if n == MAX_DEADLOCK_HOPS {
            assert_eq!(r, Err(FsError::Deadlock), "{n} deep");
        } else {
            assert!(matches!(r, Ok(Outcome::Waiting(_))), "{n} deep: {r:?}");
        }
    }
}

#[test]
fn a_waiter_finds_a_deadlock_once_its_way_changes() {
    let mut locks = Locks::new();
    // P1 waits to write byte 5, which P2 and P3 share.
    locks.lock(FILE, P2, shared(5, 5), false).unwrap();
    locks.lock(FILE, P3, shared(5, 5), false).unwrap();
    locks.lock(FILE, P1, exclusive(9, 9), false).unwrap();
    let w = waiter(locks.lock(FILE, P1, exclusive(5, 5), true));
    // P3 waits for P1, which waits for P2 (the first in its way).
    let p3 = waiter(locks.lock(FILE, P3, exclusive(9, 9), true));
    // P2's lock goes: P1's request, tried again, would wait for P3,
    // which waits for P1, as Linux finds when its waiter wakes.
    locks.lock(FILE, P2, unlock(5, 5), false).unwrap();
    assert_eq!(locks.notices(), [Notice { waiter: w, result: Err(FsError::Deadlock) }]);
    locks.lock(FILE, P1, unlock(9, 9), false).unwrap();
    assert_eq!(locks.notices(), [Notice { waiter: p3, result: Ok(true) }]);
}

#[test]
fn an_owner_that_goes_takes_its_locks_and_waits_with_it() {
    let mut locks = Locks::new();
    locks.lock(FILE, P1, exclusive(0, 9), false).unwrap();
    locks.lock(OTHER_FILE, P1, shared(0, 0), false).unwrap();
    locks.lock(FILE, O1, whole(Some(Kind::Exclusive)), false).unwrap();
    let a = waiter(locks.lock(FILE, P2, shared(0, 0), true));
    let b = waiter(locks.lock(FILE, O2, whole(Some(Kind::Shared)), true));
    let c = waiter(locks.lock(FILE, O1, exclusive(0, 0), true));
    // P1 goes, from both files: P2 is granted, and is in the way of the
    // open file's request now.
    locks.release(P1);
    assert_eq!(locks.notices(), [Notice { waiter: a, result: Ok(true) }]);
    assert!(!locks.holds(FILE, P1) && !locks.holds(OTHER_FILE, P1));
    // The open file goes: its request fails, and its flock lock lets
    // the other's go.
    locks.release(O1);
    assert_eq!(
        locks.notices(),
        [Notice { waiter: c, result: Err(FsError::BadFd) }, Notice { waiter: b, result: Ok(false) }]
    );
    // The file closes: all of its locks go.
    locks.forget(FILE);
    assert!(!locks.holds(FILE, P2));
    assert_eq!(locks.count, 0);
    assert!(locks.files.is_empty());
}

#[test]
fn a_closed_file_fails_its_waiters() {
    let mut locks = Locks::new();
    locks.lock(FILE, P1, exclusive(0, 0), false).unwrap();
    let w = waiter(locks.lock(FILE, P2, exclusive(0, 0), true));
    locks.forget(FILE);
    assert_eq!(locks.notices(), [Notice { waiter: w, result: Err(FsError::BadFd) }]);
    locks.forget(FILE);
    assert!(locks.notices().is_empty());
}

#[test]
fn locks_are_limited() {
    let mut locks = Locks::new();
    // Kinds by turns, which do not merge.
    let kind = |i: u64| if i.is_multiple_of(2) { Kind::Shared } else { Kind::Exclusive };
    for i in 0..MAX_FILE_LOCKS as u64 {
        locks.lock(FILE, P1, bytes(Some(kind(i)), i, i), false).unwrap();
    }
    let next = MAX_FILE_LOCKS as u64;
    assert_eq!(locks.lock(FILE, P1, bytes(Some(kind(next)), next, next), false), Err(FsError::TooMany));
    assert_eq!(locks.lock(FILE, O1, whole(Some(Kind::Shared)), false), Err(FsError::TooMany));
    // What merges or replaces still goes; splitting one would grow.
    assert_eq!(locks.lock(FILE, P1, bytes(Some(kind(next - 1)), next, next), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(FILE, P1, bytes(Some(kind(0)), 1, 1), false), Ok(Outcome::Done));
    assert_eq!(locks.lock(FILE, P1, exclusive(1000, 1000), false).map(|_| ()), Ok(()));
    assert_eq!(locks.lock(FILE, P1, unlock(next, next), false), Ok(Outcome::Done));
    assert_eq!(locks.count, held(&locks, FILE, P1).len());
    // Other files have room.
    assert_eq!(locks.lock(OTHER_FILE, P1, exclusive(0, 0), false), Ok(Outcome::Done));
}

#[test]
fn owners_are_known_by_their_secrets() {
    let mut owners = Owners::new();
    owners.add(7, 1007, [1; LOCK_OWNER_SIZE]);
    owners.add(8, 1008, [2; LOCK_OWNER_SIZE]);
    // Named once: the first secret and id stay.
    owners.add(7, 9999, [3; LOCK_OWNER_SIZE]);
    assert_eq!(owners.secret(7), Some([1; LOCK_OWNER_SIZE]));
    assert_eq!((owners.find(&[1; LOCK_OWNER_SIZE]), owners.koid(7)), (Some(7), Some(1007)));
    assert_eq!(owners.find(&[2; LOCK_OWNER_SIZE]), Some(8));
    // Another secret, a shorter one, or none: no one.
    let mut near = [1; LOCK_OWNER_SIZE];
    near[LOCK_OWNER_SIZE - 1] = 0;
    assert_eq!(owners.find(&near), None);
    assert_eq!(owners.find(&[1; LOCK_OWNER_SIZE - 1]), None);
    assert_eq!(owners.find(&[]), None);
    owners.remove(7);
    assert_eq!((owners.find(&[1; LOCK_OWNER_SIZE]), owners.secret(7), owners.koid(7)), (None, None, None));
}
