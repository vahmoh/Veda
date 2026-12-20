// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Turns a test gives the agent.
//!
//! A test has no hands in Veda. With `agent.test=HOST:PORT` on the kernel
//! command line, the agent thinks with the test's stand-in for a
//! language model service at that address, and asks the same stand-in
//! for turns to take: what the user writes to it (`crate::thread`), and
//! notices as the computer gives it (`crate::notice`), which have it ask
//! the model when nothing else does. The test plays the model: what the
//! agent asks waits there until the test says what the model does about
//! it (automation/source/thinktest.rs). Nothing asks for turns without
//! the option, which only whoever starts the computer gives.
//!
//! The stand-in numbers the turns. The agent says which it took last, and
//! is given the one after it, with its number: a turn whose answer was
//! lost on its way comes again, and none comes twice. An agent that has
//! just started says no number, and is given what no agent before it
//! took.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use abi::RawHandle;
use proto::agent::SAY_MAX;
use runtime::object::Event;
use runtime::sync::Mutex;

/// How long the stand-in may leave a question for a turn unanswered: it
/// answers after twenty seconds, with a turn or without.
const WAIT: Duration = Duration::from_secs(40);
/// How long until it is asked again when it could not be reached (the
/// network may still be coming up).
const AGAIN: Duration = Duration::from_millis(500);
/// Turns that wait to be taken: more are not fetched meanwhile.
const WAITING: usize = 8;
/// The most of an answer that is read: a number, a kind and a line.
const ANSWER: usize = SAY_MAX + 64;

/// What a turn is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Given {
    /// What the user writes.
    Says,
    /// A notice of the computer's.
    Notice,
}

/// The turns a test has given, fetched by a thread.
pub(crate) struct Scripted {
    turns: Arc<Mutex<VecDeque<(Given, String)>>>,
    event: Event,
    /// Turns that came while none could be taken.
    held: VecDeque<(Given, String)>,
}

impl Scripted {
    /// Asks the stand-in at `address` (`host:port`) for turns, on a
    /// thread of its own. `None` if the thread could not be started.
    pub(crate) fn start(address: &str) -> Option<Scripted> {
        let event = Event::create().ok()?;
        let signal = event.0.duplicate(None).ok().map(Event::from_handle)?;
        let turns = Arc::new(Mutex::new(VecDeque::new()));
        let (theirs, url) = (turns.clone(), format!("http://{address}/v1/turns"));
        runtime::thread::Builder::new().name("turns").spawn(move || fetch(&url, &theirs, &signal)).ok()?;
        Some(Scripted { turns, event, held: VecDeque::new() })
    }

    /// What says that a turn came.
    pub(crate) fn handle(&self) -> (RawHandle, u32) {
        (self.event.raw(), abi::signals::SIGNALED)
    }

    /// The next turn, if it may be taken: none behind a locked screen
    /// (`unlocked`), where nobody writes to the agent and it is told
    /// nothing; and a notice only once the agent has answered what it was
    /// asked before (`idle`), which a line of the user's replaces. The
    /// others wait.
    pub(crate) fn take(&mut self, unlocked: bool, idle: bool) -> Option<(Given, String)> {
        // Cleared first: what comes meanwhile signals it again.
        let _ = self.event.clear();
        self.held.extend(self.turns.lock().drain(..));
        match self.held.front() {
            Some((given, _)) if unlocked && (idle || *given == Given::Says) => self.held.pop_front(),
            _ => None,
        }
    }

    /// Whether a turn waits to be taken.
    pub(crate) fn waiting(&self) -> bool {
        !self.held.is_empty()
    }
}

/// A turn as the stand-in answers with it: its number, and the turn if
/// one came (`7 says Hello`, `8 notice [System] …`, or `8` alone).
fn turn(answer: &str) -> Option<(u64, Option<(Given, String)>)> {
    let (number, rest) = answer.split_once(' ').unwrap_or((answer, ""));
    let number = number.trim().parse().ok()?;
    let given = match rest.split_once(' ') {
        Some(("says", text)) => Some((Given::Says, text.to_string())),
        Some(("notice", text)) => Some((Given::Notice, text.to_string())),
        _ => None,
    };
    Some((number, given.filter(|(_, text)| !text.trim().is_empty() && text.len() <= SAY_MAX)))
}

/// The thread: asks for a turn, again and again.
fn fetch(url: &str, turns: &Mutex<VecDeque<(Given, String)>>, signal: &Event) {
    let mut taken: Option<u64> = None;
    loop {
        if turns.lock().len() >= WAITING {
            std::thread::sleep(AGAIN);
            continue;
        }
        let url = match taken {
            Some(taken) => format!("{url}?after={taken}"),
            None => url.to_string(),
        };
        let Ok(mut stream) = web::http::send("GET", &url, &[], &[], WAIT, WAIT) else {
            std::thread::sleep(AGAIN);
            continue;
        };
        if stream.status != 200 {
            std::thread::sleep(AGAIN);
            continue;
        }
        let (mut answer, mut buf) = (Vec::new(), [0u8; 1024]);
        while answer.len() <= ANSWER {
            match stream.read(&mut buf) {
                Ok(n) if n > 0 => answer.extend_from_slice(&buf[..n]),
                _ => break,
            }
        }
        // An answer that is not whole is asked for again.
        let Some((number, given)) = turn(&String::from_utf8_lossy(&answer)).filter(|_| answer.len() <= ANSWER) else {
            std::thread::sleep(AGAIN);
            continue;
        };
        taken = Some(number);
        if let Some(given) = given {
            turns.lock().push_back(given);
            let _ = signal.signal();
        }
    }
}
