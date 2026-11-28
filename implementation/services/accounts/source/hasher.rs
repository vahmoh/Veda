// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The hasher: checks and hashes passwords on a thread of its own. Argon2
//! takes a fraction of a second on purpose (seconds under emulation), and
//! the service goes on answering meanwhile: the lock screen asking how
//! long an account waits, Settings listing the accounts.
//!
//! A job checks a password, hashes a new one, or both, in that order: a
//! change that goes with a password is hashed only once the password is
//! found right. The passwords it is given are wiped from memory once it is
//! done with them (`Zeroizing`), and Argon2 wipes the memory it hashed them
//! in (its `zeroize` feature).

use std::collections::VecDeque;
use std::sync::Arc;

use abi::RawHandle;
use accounts::password::{Record, RecordError, SALT_LEN};
use runtime::object::Event;
use runtime::sync::{Condvar, Mutex};
use zeroize::Zeroizing;

/// A new salt, from the kernel's random number generator.
pub fn salt() -> [u8; SALT_LEN] {
    let mut s = [0u8; SALT_LEN];
    runtime::object::random_bytes(&mut s);
    s
}

/// Passwords to check and to hash.
pub struct Job {
    pub ticket: u64,
    /// Whether this password is this record's, first: the rest of the job
    /// is done only if it is. Should the record be outdated, the right
    /// password is hashed anew.
    pub check: Option<(Record, Zeroizing<String>)>,
    /// A new password to hash, then.
    pub hash: Option<Zeroizing<String>>,
}

/// A job done.
pub struct Done {
    pub ticket: u64,
    /// The password checked was right (or none was to be).
    pub right: bool,
    /// The record of the new password, if one was to be hashed and the
    /// password checked was right.
    pub hashed: Option<Result<Record, RecordError>>,
    /// The record of the password checked, made anew with stronger
    /// parameters, if the one it was checked against was outdated.
    pub renewed: Option<Record>,
}

struct Shared {
    jobs: Mutex<VecDeque<Job>>,
    wake: Condvar,
    done: Mutex<Vec<Done>>,
}

/// The main loop's handle on the hasher: [`Hasher::event_handle`] is
/// signalled when jobs are done ([`Hasher::take`]).
pub struct Hasher {
    shared: Arc<Shared>,
    event: Event,
}

impl Hasher {
    /// Starts the thread. Argon2 takes 19 MiB of memory, from the heap;
    /// the thread's stack holds little.
    pub fn start() -> Option<Hasher> {
        let event = Event::create().ok()?;
        let theirs = Event::from_handle(event.0.duplicate(None).ok()?);
        let shared =
            Arc::new(Shared { jobs: Mutex::new(VecDeque::new()), wake: Condvar::new(), done: Mutex::new(Vec::new()) });
        let worker = shared.clone();
        runtime::thread::Builder::new()
            .name("hasher")
            .stack_size(256 * 1024)
            .spawn(move || work(&worker, &theirs))
            .ok()?;
        Some(Hasher { shared, event })
    }

    /// Hands `job` to the thread.
    pub fn give(&self, job: Job) {
        self.shared.jobs.lock().push_back(job);
        self.shared.wake.notify_one();
    }

    /// The jobs done since the last call.
    pub fn take(&self) -> Vec<Done> {
        let _ = self.event.clear();
        core::mem::take(&mut *self.shared.done.lock())
    }

    /// Signalled when a job is done.
    pub fn event_handle(&self) -> RawHandle {
        self.event.raw()
    }
}

/// Does `job`.
fn done(job: Job) -> Done {
    let (right, renewed) = match &job.check {
        None => (true, None),
        Some((record, password)) => {
            let right = record.verify(password.as_bytes());
            let renewed = (right && record.outdated()).then(|| Record::create(password.as_bytes(), &salt()).ok());
            (right, renewed.flatten())
        }
    };
    let hashed = match &job.hash {
        Some(new) if right => Some(Record::create(new.as_bytes(), &salt())),
        _ => None,
    };
    Done { ticket: job.ticket, right, hashed, renewed }
}

/// The thread: does the jobs, one at a time.
fn work(shared: &Shared, event: &Event) {
    loop {
        let job = {
            let mut q = shared.jobs.lock();
            loop {
                if let Some(j) = q.pop_front() {
                    break j;
                }
                q = shared.wake.wait(q);
            }
        };
        let result = done(job);
        shared.done.lock().push(result);
        let _ = event.signal();
    }
}
