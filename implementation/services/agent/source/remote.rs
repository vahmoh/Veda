// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Asking a language model service for the agent's next turn
//! (`::agent::think`): the request goes out and the answer is read, as it
//! arrives, on a thread of its own, so that the agent goes on serving
//! everyone while a model takes its time.
//!
//! The thread hands the answer to the agent's loop event by event
//! ([`Piece`]), and tells it by an event that there is more. It decides
//! nothing: what an event means is for the loop to say
//! (`::agent::think::Service::heard`). An answer nobody waits for any more
//! ([`Asked`] dropped: the user wrote again, or stopped it) is read no
//! further, and its connection is closed, which ends it at the service.
//!
//! A request that fails for want of a network is sent again for a while
//! if the network changed a moment ago ([`coming_up`]): as Veda starts,
//! the agent can be asked (a reminder is due) before the computer has an
//! address.
//!
//! What a service may send is bounded: an answer of more than
//! [`ANSWER_BYTES`] is given up, as is one whose service says nothing for
//! [`STALL`] (it sends a word of its own every few seconds while a model
//! thinks).

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ::agent::think::{Events, Request};
use abi::RawHandle;
use net::NetError;
use runtime::object::Event;
use runtime::sync::Mutex;
use runtime::time::Duration;
use web::WebError;

/// How long connecting and the first of the answer may take.
const HEAD: Duration = Duration::from_secs(120);
/// How long the service may say nothing in the middle of an answer.
const STALL: Duration = Duration::from_secs(120);
/// The most of an answer that is read.
const ANSWER_BYTES: usize = 8 << 20;
/// The most that is read of what a service refuses a request with.
const REFUSAL_BYTES: usize = 16 << 10;
/// A request that fails for want of a network is sent again after this
/// long ...
const NETWORK_RETRY: Duration = Duration::from_millis(250);
/// ... while the network changed less than this long ago, as it may still
/// be coming up, and for this long at most.
const NETWORK_SETTLE_NS: u64 = 10_000_000_000;

/// What came of asking, in the order it came.
pub(crate) enum Piece {
    /// One event of the answer: its data.
    Event(String),
    /// The service sent all it had.
    Ended,
    /// The service refused the request: the status, and what it said.
    Refused(u16, String),
    /// The service was not reached, or the answer broke off.
    Failed(String),
}

struct Line {
    pieces: Mutex<VecDeque<Piece>>,
    /// Nobody waits for the answer any more.
    dropped: AtomicBool,
}

/// An answer being asked for.
pub(crate) struct Asked {
    line: Arc<Line>,
    event: Event,
}

impl Asked {
    /// Sends `request` on a thread of its own. `None` if the thread could
    /// not be started.
    pub(crate) fn start(request: Request) -> Option<Asked> {
        let event = Event::create().ok()?;
        let signal = event.0.duplicate(None).ok().map(Event::from_handle)?;
        let line = Arc::new(Line { pieces: Mutex::new(VecDeque::new()), dropped: AtomicBool::new(false) });
        let theirs = line.clone();
        runtime::thread::Builder::new().name("ask").spawn(move || ask(&request, &theirs, &signal)).ok()?;
        Some(Asked { line, event })
    }

    /// What says that more of the answer came.
    pub(crate) fn handle(&self) -> (RawHandle, u32) {
        (self.event.raw(), abi::signals::SIGNALED)
    }

    /// What has come since it was last taken.
    pub(crate) fn take(&self) -> Vec<Piece> {
        // Cleared first: what comes meanwhile signals it again.
        let _ = self.event.clear();
        self.line.pieces.lock().drain(..).collect()
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        self.line.dropped.store(true, Ordering::Release);
    }
}

/// Whether a request that failed with `e` may succeed in a moment: it
/// found no route, no network, no name server or no network service, the
/// network changed a moment ago (or its service is not running yet), and
/// the first attempt, at `first`, was not long ago either.
fn coming_up(e: &WebError, first: u64) -> bool {
    let early = matches!(
        e,
        WebError::Net(
            NetError::NoRoute
                | NetError::NetworkDown
                | NetError::HostUnreachable
                | NetError::DnsFailure
                | NetError::Unavailable
        )
    );
    let now = runtime::time::now_ns();
    if !early || now - first >= NETWORK_SETTLE_NS {
        return false;
    }
    match net::status() {
        Ok(s) => now.saturating_sub(u64::from(s.changed_s) * 1_000_000_000) < NETWORK_SETTLE_NS,
        Err(_) => true,
    }
}

/// The thread: sends the request and hands on what the service answers.
fn ask(request: &Request, line: &Line, signal: &Event) {
    let put = |piece: Piece| {
        line.pieces.lock().push_back(piece);
        let _ = signal.signal();
    };
    let headers: Vec<(&str, &str)> = request.headers.iter().map(|(name, value)| (*name, value.as_str())).collect();
    let first = runtime::time::now_ns();
    let mut waited = false;
    let mut stream = loop {
        match web::http::send("POST", &request.url, &headers, &request.body, HEAD, STALL) {
            Ok(stream) => break stream,
            // Nobody waits for the answer once it is dropped.
            Err(e) if !line.dropped.load(Ordering::Acquire) && coming_up(&e, first) => {
                if !waited {
                    println!("cannot reach the service yet ({e}): the network is still coming up");
                    waited = true;
                }
                runtime::time::sleep(NETWORK_RETRY);
            }
            Err(e) => return put(Piece::Failed(e.to_string())),
        }
    };
    let mut buf = [0u8; 4096];
    if stream.status != 200 {
        // Why, in the service's words: so much of them and no more.
        let mut said = Vec::new();
        while said.len() < REFUSAL_BYTES {
            match stream.read(&mut buf) {
                Ok(n) if n > 0 => said.extend_from_slice(&buf[..n]),
                _ => break,
            }
        }
        return put(Piece::Refused(stream.status, String::from_utf8_lossy(&said).into_owned()));
    }
    let (mut events, mut read) = (Events::default(), 0);
    let mut whole = Vec::new();
    loop {
        if line.dropped.load(Ordering::Acquire) {
            // The connection closes with the stream: the service stops.
            return;
        }
        let n = match stream.read(&mut buf) {
            Ok(0) => return put(Piece::Ended),
            Ok(n) => n,
            Err(e) => return put(Piece::Failed(e.to_string())),
        };
        read += n;
        if read > ANSWER_BYTES || !events.push(&buf[..n], &mut whole) {
            return put(Piece::Failed(String::from("the answer is larger than an answer may be")));
        }
        for data in whole.drain(..) {
            put(Piece::Event(data));
        }
    }
}
