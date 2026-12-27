// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `init::sessions`.

use super::*;

fn alice() -> SessionUser {
    SessionUser { uid: 1001, name: "alice".into(), home: "/home/alice".into(), admin: false }
}

#[test]
fn only_the_accounts_service_begins_and_ends_sessions() {
    let accounts = ClientIdentity { name: ACCOUNTS.into(), service: true, ..Default::default() };
    assert!(may_change(&accounts));
    let impostor = ClientIdentity { name: ACCOUNTS.into(), app: true, uid: 1000, ..Default::default() };
    let shell = ClientIdentity { name: "shell".into(), service: true, ..Default::default() };
    assert!(!may_change(&impostor) && !may_change(&shell));
}

#[test]
fn sessions_are_of_accounts() {
    assert!(valid(&alice()) && valid(&legacy()));
    for bad in [
        SessionUser { uid: 0, ..alice() },
        SessionUser { uid: 999, ..alice() },
        SessionUser { uid: 60_000, ..alice() },
        SessionUser { name: "".into(), home: "/home/".into(), ..alice() },
        SessionUser { name: "../x".into(), home: "/home/../x".into(), ..alice() },
        SessionUser { name: "Alice".into(), home: "/home/Alice".into(), ..alice() },
        SessionUser { home: "/home/bob".into(), ..alice() },
        SessionUser { home: "/home/alice/".into(), ..alice() },
        SessionUser { home: "/".into(), ..alice() },
    ] {
        assert!(!valid(&bad), "{bad:?}");
    }
    assert_eq!(environment(&alice()), ["HOME=/home/alice", "USER=alice", "LOGNAME=alice"]);
}

#[test]
fn one_session_at_a_time() {
    let mut s = Sessions::new();
    assert_eq!(s.runs_for(None), Err(LaunchError::NoSession));
    let first = s.begin(legacy()).unwrap();
    assert_eq!(s.begin(alice()), Err(LaunchError::Denied));
    assert_eq!(s.current().map(|(id, u)| (id, u.uid)), Some((first, 1000)));
    // Only the session on ends.
    assert_eq!(s.end(first + 1), Err(LaunchError::NotFound));
    assert_eq!(s.end(first).map(|u| u.uid), Ok(1000));
    assert!(s.current().is_none());
    assert_eq!(s.end(first), Err(LaunchError::NotFound));
    // Numbers are not given twice.
    let second = s.begin(alice()).unwrap();
    assert!(second > first);
    assert_eq!(s.begin(SessionUser { uid: 5, ..alice() }), Err(LaunchError::Denied));
}

#[test]
fn programs_run_as_the_session_they_are_started_in() {
    let mut s = Sessions::new();
    let first = s.begin(legacy()).unwrap();
    // For the system's processes, and an application of the session:
    // its account.
    assert_eq!(s.runs_for(None), Ok((first, legacy())));
    assert_eq!(s.runs_for(Some((first, &legacy()))), Ok((first, legacy())));
    // An application of a session that ended starts nothing in the next.
    s.end(first).unwrap();
    let second = s.begin(alice()).unwrap();
    assert_eq!(s.runs_for(Some((first, &legacy()))), Err(LaunchError::Denied));
    assert_eq!(s.runs_for(None).map(|(id, u)| (id, u.uid)), Ok((second, 1001)));
}
