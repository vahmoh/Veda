// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Listening for the agent's name while it is asleep.
//!
//! The microphone stays open, and the echo gate ([`agent::gate`]) tells
//! someone who speaks from the room and from what the computer plays itself
//! (music, a video): while nobody speaks, nothing is recognised. When
//! someone does, what they say — with the moment before, so the first word
//! is not cut — goes to the listener the models service has on this computer
//! ([`crate::ears`]), which hears it a turn at a time. Nothing that is said
//! leaves the computer. A call by the agent's name wakes it, and with the
//! rest of the sentence becomes the first thing the user said in the
//! conversation. That may be plain while they still speak ("Hey Veda, play
//! some ...", [`agent::wake::calling`]): the agent wakes there and then, and
//! hears them out ([`Called`]). Or once they have finished, as the listener's
//! judge of a turn's end has it ("What time is it, Veda?",
//! [`agent::wake::call`]).
//!
//! Nothing it hears, the agent's name included, tells the window system
//! that the user is there: it hears whatever is said near the computer,
//! which would otherwise keep an unattended one from locking (see
//! `agent::presence`).
//!
//! Other sound — a television, music from elsewhere — reaches the
//! listener. When it heard no words for a while, the gate is told
//! ([`EchoGate::wordless`]): until that sound stops, recognition starts
//! again only for one that stands out from it, so the television does not
//! keep the listener busy, while someone calling over it still does.
//!
//! The listener's work is this computer's, which a television must not
//! keep busy all day: a budget caps how long recognition may run each
//! hour ([`SharedBudget`]): the agent's, as listening starts anew at every
//! wake, after every conversation and on every change of settings.

use core::cell::RefCell;
use std::rc::Rc;

use abi::RawHandle;
use agent::gate::{EchoGate, Packet};
use agent::said;
use agent::wake::{self, Budget};

use crate::ears::{Ears, Heard};

/// Recognition allowed per hour.
const BUDGET_NS: u64 = 10 * 60_000_000_000;
const HOUR_NS: u64 = 3_600_000_000_000;
/// After the listener could not hear, wait this long before trying again.
const RETRY_NS: u64 = 30_000_000_000;
/// Recognition stops after this long without a word (ms): music.
const WORDLESS_MS: u32 = 8_000;
/// The gate learns the room's background for this long before anything
/// starts recognition (until then, a fan sounds like speech).
const WARM_UP_MS: u32 = 1_600;
/// Near misses are logged with this many words at most.
const LOG_WORDS: usize = 8;

/// The budget of recognition, which every listener draws on.
pub type SharedBudget = Rc<RefCell<Budget>>;

/// The agent's budget of recognition, from `now`.
pub fn budget(now: u64) -> SharedBudget {
    Rc::new(RefCell::new(Budget::new(BUDGET_NS, HOUR_NS, now)))
}

/// Someone called the agent by its name.
pub(crate) enum Called {
    /// And speaks on: their turn is still being heard.
    Speaking(Box<Ears>),
    /// And said this, from the call on.
    Said(String),
}

/// Listening for the agent's name (see the module documentation).
pub struct Listener {
    name: String,
    /// When the turn being heard began.
    started_ns: u64,
    /// A sound that held no words goes on.
    background: bool,
    retry_at: u64,
    budget: SharedBudget,
    /// The turn the listener on this computer hears.
    ears: Option<Ears>,
    /// That listener could not hear: whoever listens looks whether it is
    /// still there.
    failed: bool,
}

impl Listener {
    /// Listens for `name` with the listener on this computer;
    /// recognition draws on `budget`.
    pub fn new(name: &str, budget: SharedBudget) -> Listener {
        println!("listening for its name");
        Listener { name: name.into(), started_ns: 0, background: false, retry_at: 0, budget, ears: None, failed: false }
    }

    /// The listener on this computer could not hear.
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// What to wait on besides the microphone.
    pub fn wait_handles(&self) -> Vec<(RawHandle, u32)> {
        self.ears.as_ref().map(Ears::handles).unwrap_or_default()
    }

    /// When to look again though nothing was signalled.
    pub fn deadline(&self) -> Option<u64> {
        self.ears.as_ref().and_then(Ears::deadline)
    }

    /// Takes a packet of what the microphone hears, as `gate` has it.
    pub fn hears(&mut self, packet: &Packet, gate: &mut EchoGate, now: u64) {
        if self.background && !gate.over_background() {
            println!("the sound without words stopped");
        }
        self.background = gate.over_background();
        if let Some(ears) = &mut self.ears {
            ears.sound(packet, now);
            return;
        }
        gate.keep(packet);
        if !packet.begins || gate.heard_ms() < WARM_UP_MS || !self.may_recognise(now) {
            return;
        }
        println!("someone is speaking");
        self.started_ns = now;
        self.ears = Ears::begin(&self.name, &gate.before(), now);
        if self.ears.is_none() {
            self.retry_at = now + RETRY_NS;
        }
    }

    fn may_recognise(&mut self, now: u64) -> bool {
        let mut budget = self.budget.borrow_mut();
        if !budget.allows(now) {
            if budget.report_exhausted() {
                println!("listening for its name paused: much speech this hour");
            }
            return false;
        }
        now >= self.retry_at
    }

    /// Ends recognition (quietly or after an error), whose ears someone else
    /// may use from here on.
    fn stop(&mut self, now: u64) -> Option<Ears> {
        let ears = self.ears.take()?;
        self.budget.borrow_mut().spend(now.saturating_sub(self.started_ns));
        Some(ears)
    }

    /// Moves recognition along; says so if someone called the agent by its
    /// name.
    pub(crate) fn poll(&mut self, gate: &mut EchoGate, now: u64) -> Option<Called> {
        while let Some(ears) = &mut self.ears {
            let Some(heard) = ears.poll(now) else { break };
            match heard {
                Heard::Words(words) => {
                    gate.worded();
                    if wake::calling(&words, &self.name) {
                        println!("woken by its name, by someone who may speak on");
                        return self.stop(now).map(|ears| Called::Speaking(Box::new(ears)));
                    }
                }
                // The speaker has finished.
                Heard::Said(said) => {
                    if said.is_empty() {
                        gate.mistaken(ears.wordless_ms(now));
                    } else {
                        gate.worded();
                    }
                    self.stop(now);
                    if let Some(said) = wake::call(&said, &self.name) {
                        println!("woken by its name");
                        return Some(Called::Said(said));
                    }
                    if wake::resembles(&said, &self.name) {
                        let start = said.split_whitespace().take(LOG_WORDS).collect::<Vec<_>>().join(" ");
                        println!("heard something like its name, not a call: \"{}\"", said::said(&start));
                    } else {
                        println!("it was not a call");
                    }
                }
                Heard::Failed(failure) => {
                    println!("cannot listen for its name: {failure}");
                    self.stop(now);
                    self.retry_at = now + RETRY_NS;
                    self.failed = true;
                }
            }
        }
        let over = gate.over_background();
        if self.ears.as_ref().is_some_and(|ears| gate.wordless(ears.wordless_ms(now), WORDLESS_MS)) {
            if over {
                println!("what stood out of the sound held no words");
            } else {
                println!("sound without words; listening for its name over it");
            }
            self.stop(now);
        }
        None
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop(runtime::time::now_ns());
    }
}
