// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Sessions: the account signed in at the computer's screen, which the
//! applications run as.
//!
//! * **One at a time.** The accounts service, which checks who signs in,
//!   begins a session (`launcher::begin_session`) and ends it
//!   (`launcher::end_session`), and no one else may ([`may_change`]).
//!   `init` holds it, so that it outlives a restart of the accounts
//!   service: the service asks for it again as it starts.
//! * **What runs in it.** What the launcher starts for a system service
//!   (the shell, the agent) runs as the session's account, with its `HOME`,
//!   `USER` and `LOGNAME` ([`environment`]); what it starts for an
//!   application runs as that application does, in its session
//!   ([`Sessions::runs_for`]), and nothing for one whose session has ended.
//!   With no session on, it starts nothing for a system service
//!   (`NoSession`). A process's account is fixed as it starts and is in its
//!   identity (`ClientIdentity::uid`, `home`, `admin`), by which services
//!   (the file system first) know whose it is; no process changes it.
//! * **Ending one** ends every process that runs in it, with the processes
//!   each started (its job), also what is left of the job of one that has
//!   ended: nothing of an account's outlives its session.
//! * **The programs the kernel command line asks for** (`run=`, `systest`)
//!   start in the first session, as its account: chosen by the machine's
//!   owner, they run for whoever signs in first, at once on a computer of
//!   one account without a password.
//! * **Without the accounts service** (an image without it), `init` begins
//!   the first account's session itself ([`legacy`]), as Veda ran before it
//!   had accounts.

use alloc::format;
use alloc::string::String;

use proto::accounts::{FIRST_UID, LAST_UID, MAX_NAME};
use proto::init::{ClientIdentity, LaunchError, SessionUser};

/// The system service that alone begins and ends sessions.
pub const ACCOUNTS: &str = "accounts";

/// Whether `who` may begin and end sessions.
pub fn may_change(who: &ClientIdentity) -> bool {
    who.service && who.name == ACCOUNTS
}

/// Whether `user` is an account a session may be of: a user id accounts
/// have, a login name (as far as `init` takes one: ASCII without `/`), and
/// the home it names.
pub fn valid(user: &SessionUser) -> bool {
    let name = user.name.as_bytes();
    (FIRST_UID..=LAST_UID).contains(&user.uid)
        && !name.is_empty()
        && name.len() <= MAX_NAME
        && name.iter().all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
        && user.home == format!("/home/{}", user.name)
}

/// The environment of a program that runs as `user`.
pub fn environment(user: &SessionUser) -> [String; 3] {
    [format!("HOME={}", user.home), format!("USER={}", user.name), format!("LOGNAME={}", user.name)]
}

/// The first account, as Veda had it before it had accounts: the session
/// `init` begins itself where there is no accounts service.
pub fn legacy() -> SessionUser {
    SessionUser { uid: FIRST_UID, name: "user".into(), home: "/home/user".into(), admin: true }
}

/// The session on now, if one is, and the number the next takes.
#[derive(Debug, Default)]
pub struct Sessions {
    current: Option<(u64, SessionUser)>,
    /// The last session's number: none is given twice while the system runs.
    last: u64,
}

impl Sessions {
    /// No session yet.
    pub fn new() -> Sessions {
        Sessions::default()
    }

    /// The session on now: its number and its account.
    pub fn current(&self) -> Option<(u64, &SessionUser)> {
        self.current.as_ref().map(|(id, user)| (*id, user))
    }

    /// Begins the session of `user`: its number. `Denied` while another is
    /// on, or for an account no session may be of.
    pub fn begin(&mut self, user: SessionUser) -> Result<u64, LaunchError> {
        if self.current.is_some() || !valid(&user) {
            return Err(LaunchError::Denied);
        }
        self.last += 1;
        self.current = Some((self.last, user));
        Ok(self.last)
    }

    /// Ends session `id`: its account. `NotFound` if it is not on.
    pub fn end(&mut self, id: u64) -> Result<SessionUser, LaunchError> {
        match self.current.take() {
            Some((on, user)) if on == id => Ok(user),
            other => {
                self.current = other;
                Err(LaunchError::NotFound)
            }
        }
    }

    /// What a program started for a caller runs as: its session and
    /// account. `caller` is the caller's own, for an application (`None`
    /// for the system's processes): it runs in that session, if it is still
    /// on; the system's start it in the session on now.
    pub fn runs_for(&self, caller: Option<(u64, &SessionUser)>) -> Result<(u64, SessionUser), LaunchError> {
        let (on, user) = self.current().ok_or(LaunchError::NoSession)?;
        match caller {
            Some((theirs, _)) if theirs != on => Err(LaunchError::Denied),
            _ => Ok((on, user.clone())),
        }
    }
}

#[cfg(test)]
mod tests {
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
}
