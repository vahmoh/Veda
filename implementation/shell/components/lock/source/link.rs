// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The lock service's link to the accounts service (`proto::accounts`), on
//! a thread of its own: checking a password takes it a moment on purpose
//! (Argon2), and the lock screen keeps drawing meanwhile (the light runs
//! round its ring).
//!
//! The thread asks in the order it is asked: the password the lock screen
//! kept before Veda had accounts is handed over first, as the service
//! starts, so that the first account signs in with it and with nothing
//! else. The passwords it carries are wiped from memory once sent.

use std::collections::VecDeque;
use std::sync::Arc;

use abi::RawHandle;
use proto::accounts::{Account, LinkError, Session, accounts};
use runtime::object::{Channel, Event};
use runtime::sync::{Condvar, Mutex};
use zeroize::Zeroizing;

/// How long the link waits for an answer: checking a password under
/// emulation takes seconds.
const TIMEOUT_NS: u64 = 60_000_000_000;

/// What the lock service asks.
pub enum Ask {
    /// The accounts and the session.
    Refresh,
    /// News of them, on a channel of its own.
    Watch,
    /// The password the lock screen kept before accounts (its record; empty
    /// if it kept none), and its count of wrong ones.
    Adopt { record: Zeroizing<String>, throttle: String },
    /// Signs account `uid` in with `password`.
    SignIn { ticket: u64, uid: u32, password: Zeroizing<String> },
    /// Whether `password` is the session account's.
    Unlock { ticket: u64, password: Zeroizing<String> },
}

/// What the accounts service answered.
pub enum Answer {
    Accounts(Result<(Vec<Account>, Option<Session>), LinkError>),
    Watching(Result<Channel, LinkError>),
    Adopted(Result<(), LinkError>),
    SignedIn { ticket: u64, result: Result<Session, LinkError> },
    Unlocked { ticket: u64, result: Result<(), LinkError> },
}

impl Ask {
    /// The answer to it when the service gives none.
    fn unanswered(&self, e: LinkError) -> Answer {
        match self {
            Ask::Refresh => Answer::Accounts(Err(e)),
            Ask::Watch => Answer::Watching(Err(e)),
            Ask::Adopt { .. } => Answer::Adopted(Err(e)),
            Ask::SignIn { ticket, .. } => Answer::SignedIn { ticket: *ticket, result: Err(e) },
            Ask::Unlock { ticket, .. } => Answer::Unlocked { ticket: *ticket, result: Err(e) },
        }
    }
}

struct Shared {
    asks: Mutex<VecDeque<Ask>>,
    wake: Condvar,
    answers: Mutex<Vec<Answer>>,
}

/// The main loop's handle on the link: [`Link::event_handle`] is signalled
/// when answers are waiting ([`Link::take`]).
pub struct Link {
    shared: Arc<Shared>,
    event: Event,
}

impl Link {
    /// Starts the thread.
    pub fn start() -> Option<Link> {
        let event = Event::create().ok()?;
        let theirs = Event::from_handle(event.0.duplicate(None).ok()?);
        let shared = Arc::new(Shared {
            asks: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            answers: Mutex::new(Vec::new()),
        });
        let worker = shared.clone();
        runtime::thread::Builder::new().name("accounts").spawn(move || work(&worker, &theirs)).ok()?;
        Some(Link { shared, event })
    }

    /// Asks the accounts service `ask`.
    pub fn ask(&self, ask: Ask) {
        self.shared.asks.lock().push_back(ask);
        self.shared.wake.notify_one();
    }

    /// The answers since the last call.
    pub fn take(&self) -> Vec<Answer> {
        let _ = self.event.clear();
        core::mem::take(&mut *self.shared.answers.lock())
    }

    /// Signalled when answers are waiting.
    pub fn event_handle(&self) -> RawHandle {
        self.event.raw()
    }
}

/// A connection to the accounts service: what is asked of one that has not
/// registered yet waits for it.
fn connect() -> Option<accounts::Client> {
    let client = proto::connect(accounts::NAME).ok().map(accounts::Client::new)?;
    client.set_timeout(TIMEOUT_NS);
    Some(client)
}

/// Whether the accounts service has registered.
fn registered() -> bool {
    proto::with_registry(|r| r.list())
        .ok()
        .and_then(|r| r.ok())
        .is_some_and(|names| names.iter().any(|n| n == accounts::NAME))
}

/// Asks `ask` through `c`: the answer, or `None` if none came.
fn call(c: &accounts::Client, ask: &Ask) -> Option<Answer> {
    let refused = |e| LinkError::Accounts(e);
    Some(match ask {
        Ask::Refresh => {
            let list = c.list().ok()?.map_err(refused);
            let session = c.session().ok()?.map_err(refused);
            Answer::Accounts(list.and_then(|l| session.map(|s| (l, s))))
        }
        Ask::Watch => Answer::Watching(c.watch().ok()?.map_err(refused)),
        Ask::Adopt { record, throttle } => {
            Answer::Adopted(c.adopt(record.to_string(), throttle.clone()).ok()?.map_err(refused))
        }
        Ask::SignIn { ticket, uid, password } => {
            let result = c.sign_in(*uid, password.to_string()).ok()?.map_err(refused);
            Answer::SignedIn { ticket: *ticket, result }
        }
        Ask::Unlock { ticket, password } => {
            Answer::Unlocked { ticket: *ticket, result: c.unlock(password.to_string()).ok()?.map_err(refused) }
        }
    })
}

/// The thread: asks, in order, and connects again after the service
/// restarts.
fn work(shared: &Shared, event: &Event) {
    // The service starts beside this one and may register a moment later:
    // what is asked first waits for that, as asking again takes seconds.
    let mut client = connect();
    loop {
        let ask = {
            let mut q = shared.asks.lock();
            loop {
                if let Some(a) = q.pop_front() {
                    break a;
                }
                q = shared.wake.wait(q);
            }
        };
        if client.is_none() && registered() {
            client = connect();
        }
        let answer = match &client {
            None => ask.unanswered(LinkError::NotRunning),
            Some(c) => match call(c, &ask) {
                Some(a) => a,
                None => {
                    client = None;
                    ask.unanswered(LinkError::NotResponding)
                }
            },
        };
        // The passwords it carried go with it (`Zeroizing`).
        drop(ask);
        shared.answers.lock().push(answer);
        let _ = event.signal();
    }
}
