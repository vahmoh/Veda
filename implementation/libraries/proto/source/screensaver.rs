// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The screensaver's service (`screensaver`): what Settings shows and
//! changes of the screensaver (which one shows, how long the screen waits
//! without input before it starts, and whether it shows the time), and a
//! preview of one.
//!
//! The screensaver itself is the window system's to start and end
//! (`display`): it comes on once no input has come for the time the
//! screensaver service tells it (`display::set_saver_timeout`), unless a
//! window keeps the screen awake, and goes as soon as input comes; the
//! service draws it. The choice is the service's to keep, in its private
//! directory, and Settings' alone to read and change, as the lock screen's
//! settings are: a program that could change it could keep the screen from
//! ever resting, or show the screensaver over what the user is doing.
//!
//! [`SaverLink`] calls the service from a thread of its own, so that
//! Settings never waits on it while it draws.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;

use abi::RawHandle;
use ipc::{enumeration, message, protocol};
use runtime::object::Event;
use runtime::sync::{Condvar, Mutex};

/// The times the screen may wait without input before the screensaver
/// starts (seconds), as Settings offers them: never (0), or 1, 2, 5, 10, 15
/// or 30 minutes.
pub const AFTER_CHOICES_S: [u32; 7] = [0, 60, 120, 300, 600, 900, 1800];
/// How long it waits until the user chooses (seconds): ten minutes, after
/// the lock screen's five while a password is set, so that a locked screen
/// rests on the lock screen first.
pub const DEFAULT_AFTER_S: u32 = 600;
/// The choice that shows a different screensaver each time.
pub const SHUFFLE: &str = "shuffle";
/// The longest name of a screensaver taken (bytes).
pub const MAX_NAME: usize = 32;

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum SaverError {
        /// The caller may not do this: only Settings reads and changes the
        /// screensaver, and previews one.
        Denied = 1,
        /// There is no screensaver of that name, or the time is not one of
        /// [`AFTER_CHOICES_S`].
        Invalid = 2,
        /// The service could not keep the choice (its store could not be
        /// written), or cannot show the screensaver now (the window system
        /// is away).
        Unavailable = 3,
    }
}

impl fmt::Display for SaverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaverError::Denied => f.write_str("Only Settings may change the screensaver."),
            SaverError::Invalid => f.write_str("There is no such screensaver, or it cannot start after that time."),
            SaverError::Unavailable => f.write_str("The screensaver could not keep the change, or show itself now."),
        }
    }
}

message! {
    /// What is chosen.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct SaverChoice {
        /// The screensaver's name ("ribbons"), or [`SHUFFLE`].
        pub saver: String,
        /// How long the screen waits without input before it starts
        /// (seconds; 0: never): one of [`AFTER_CHOICES_S`].
        pub after_s: u32,
        /// The time shows over it.
        pub clock: bool,
    }
}

protocol! {
    /// The screensaver.
    pub mod screensaver = "screensaver" {
        /// Settings only: what is chosen.
        1 => fn choice() -> Result<SaverChoice, SaverError>;
        /// Settings only: chooses, from now on and after a restart (`Invalid`
        /// for a name the service does not know, or a time not offered).
        2 => fn choose(choice: SaverChoice) -> Result<(), SaverError>;
        /// Settings only: shows screensaver `saver` (or [`SHUFFLE`]) now, as
        /// it would come on by itself, until input comes.
        3 => fn preview(saver: String) -> Result<(), SaverError>;
    }
}

/// How long [`SaverLink`] waits for an answer.
const LINK_TIMEOUT_NS: u64 = 5_000_000_000;

/// Why [`SaverLink`] got no answer, or the answer it got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    /// The screensaver service is not running.
    NotRunning,
    /// It stopped answering.
    NotResponding,
    /// It refused.
    Saver(SaverError),
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LinkError::NotRunning => f.write_str("The screensaver is not running."),
            LinkError::NotResponding => f.write_str("The screensaver is not responding."),
            LinkError::Saver(e) => e.fmt(f),
        }
    }
}

/// An answer from [`SaverLink`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaverReply {
    /// The outcome of [`SaverLink::request_choice`].
    Choice(Result<SaverChoice, LinkError>),
    /// The outcome of [`SaverLink::choose`]: the choice taken, or why not.
    Chosen(Result<SaverChoice, LinkError>),
    /// The outcome of [`SaverLink::preview`].
    Previewed(Result<(), LinkError>),
}

enum Request {
    Choice,
    Choose(SaverChoice),
    Preview(String),
}

impl Request {
    /// The answer to this request when the service gives none.
    fn unanswered(self, e: LinkError) -> SaverReply {
        match self {
            Request::Choice => SaverReply::Choice(Err(e)),
            Request::Choose(_) => SaverReply::Chosen(Err(e)),
            Request::Preview(_) => SaverReply::Previewed(Err(e)),
        }
    }
}

struct Shared {
    requests: Mutex<VecDeque<Request>>,
    wake: Condvar,
    replies: Mutex<Vec<SaverReply>>,
}

/// Calls the screensaver service from a background thread. Requests are
/// answered in order through [`SaverLink::take`];
/// [`SaverLink::event_handle`] is signalled when answers are waiting.
///
/// The worker connects only once the registry lists the service
/// (connecting earlier would wait for it for ever), and again after the
/// service restarts.
pub struct SaverLink {
    shared: Arc<Shared>,
    event: Event,
}

impl SaverLink {
    /// Starts the worker thread.
    pub fn start() -> Option<SaverLink> {
        let event = Event::create().ok()?;
        let theirs = Event::from_handle(event.0.duplicate(None).ok()?);
        let shared = Arc::new(Shared {
            requests: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            replies: Mutex::new(Vec::new()),
        });
        let s = shared.clone();
        runtime::thread::Builder::new().name("screensaver-link").spawn(move || worker(s, theirs)).ok()?;
        Some(SaverLink { shared, event })
    }

    fn send(&self, r: Request) {
        self.shared.requests.lock().push_back(r);
        self.shared.wake.notify_one();
    }

    /// Asks what is chosen ([`SaverReply::Choice`]).
    pub fn request_choice(&self) {
        self.send(Request::Choice);
    }

    /// Chooses ([`SaverReply::Chosen`]).
    pub fn choose(&self, choice: SaverChoice) {
        self.send(Request::Choose(choice));
    }

    /// Shows screensaver `saver` now ([`SaverReply::Previewed`]).
    pub fn preview(&self, saver: &str) {
        self.send(Request::Preview(saver.into()));
    }

    /// The answers received so far.
    pub fn take(&self) -> Vec<SaverReply> {
        let _ = self.event.clear();
        core::mem::take(&mut *self.shared.replies.lock())
    }

    /// Signalled when answers are waiting.
    pub fn event_handle(&self) -> RawHandle {
        self.event.raw()
    }
}

/// Whether the screensaver service has registered.
fn registered() -> bool {
    match crate::with_registry(|r| r.list()) {
        Ok(Ok(names)) => names.iter().any(|n| n == screensaver::NAME),
        _ => false,
    }
}

fn worker(shared: Arc<Shared>, event: Event) {
    let mut client: Option<screensaver::Client> = None;
    loop {
        let req = {
            let mut q = shared.requests.lock();
            loop {
                if let Some(r) = q.pop_front() {
                    break r;
                }
                q = shared.wake.wait(q);
            }
        };
        if client.is_none() && registered() {
            client = crate::connect(screensaver::NAME).ok().map(screensaver::Client::new);
            if let Some(c) = &client {
                c.set_timeout(LINK_TIMEOUT_NS);
            }
        }
        let reply = match (&client, req) {
            (None, req) => req.unanswered(LinkError::NotRunning),
            (Some(c), Request::Choice) => match c.choice() {
                Ok(r) => SaverReply::Choice(r.map_err(LinkError::Saver)),
                Err(_) => {
                    client = None;
                    SaverReply::Choice(Err(LinkError::NotResponding))
                }
            },
            (Some(c), Request::Choose(choice)) => match c.choose(choice.clone()) {
                Ok(r) => SaverReply::Chosen(r.map(|()| choice).map_err(LinkError::Saver)),
                Err(_) => {
                    client = None;
                    SaverReply::Chosen(Err(LinkError::NotResponding))
                }
            },
            (Some(c), Request::Preview(saver)) => match c.preview(saver) {
                Ok(r) => SaverReply::Previewed(r.map_err(LinkError::Saver)),
                Err(_) => {
                    client = None;
                    SaverReply::Previewed(Err(LinkError::NotResponding))
                }
            },
        };
        shared.replies.lock().push(reply);
        let _ = event.signal();
    }
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn the_choice_says_what_it_is_on_the_wire() {
        let c = SaverChoice { saver: "ribbons".into(), after_s: 900, clock: true };
        assert_eq!(roundtrip(c.clone()), c);
        for r in [Ok(c), Err(SaverError::Denied), Err(SaverError::Invalid)] {
            let r: Result<SaverChoice, SaverError> = r;
            assert_eq!(roundtrip(r.clone()), r);
        }
    }

    #[test]
    fn the_default_time_is_one_settings_offers() {
        assert!(AFTER_CHOICES_S.contains(&DEFAULT_AFTER_S));
        // Never, then shortest first, as Settings shows them.
        assert_eq!(AFTER_CHOICES_S[0], 0);
        assert!(AFTER_CHOICES_S.windows(2).all(|w| w[0] < w[1]));
        // After the lock screen's, so that a locked screen rests first.
        const { assert!(DEFAULT_AFTER_S > crate::lock::DEFAULT_IDLE_S) };
    }

    #[test]
    fn refusals_say_what_to_do() {
        let e = LinkError::Saver(SaverError::Invalid);
        assert_eq!(e.to_string(), SaverError::Invalid.to_string());
        assert!(LinkError::NotRunning.to_string().contains("not running"));
    }
}
