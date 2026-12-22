// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! One speaker's turn being heard, by the listener on this computer
//! (`proto::models`, [MODELS](../../../../documentation/MODELS.md)).
//!
//! The agent's echo gate (`::agent::gate`) says when someone speaks; from
//! then on their sound goes to the models service's listener, which writes
//! their words as they are said ([`Ears`]). Nothing of it leaves the
//! computer.
//!
//! * **Begun on a thread.** The listener may have to be started first,
//!   which takes as long as loading its models does: a thread asks, the
//!   agent goes on serving everyone, and the sound that comes meanwhile
//!   is held (the first [`HOLD_MAX`] of it) and sent when the listener
//!   hears. With it goes the moment before the speaker began, which the
//!   caller gives, so that the first word is not cut.
//! * **Ended where the speaker has finished** (`::agent::turn`): at each
//!   pause the gate hears, the listener is asked whether they have, and
//!   what they said if so. A turn that is over without that answer asks for
//!   all that was said; a listener that then says nothing in time
//!   ([`END_NS`]) is not waited for: what it had written so far is what was
//!   said.
//! * **One at a time.** The listener hears one speaker; while someone
//!   else is heard (the `model` command), a turn here is not, and its
//!   caller is told so.

use std::sync::Arc;

use ::agent::gate::Packet;
use ::agent::turn::{Do, Turn};
use ::agent::wake;
use abi::{RawHandle, signals};
use proto::models::{Failure, Heard as Said, Hearing, ModelsError, models};
use runtime::object::Event;
use runtime::sync::Mutex;

use crate::voice::MIC_RATE;

/// The most sound held while the listener is started.
const HOLD_MAX: usize = MIC_RATE as usize * 10;
/// Sound goes to the listener in pieces of a tenth of a second.
const PIECE: usize = (MIC_RATE / 10) as usize;
/// How long the listener is waited for once the turn is over (ns).
const END_NS: u64 = 4_000_000_000;
/// How long the listener may take to start (ns): what loading its models
/// takes on a slow computer, and more.
const BEGIN_NS: u64 = 120_000_000_000;

/// What came of a turn being heard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Heard {
    /// What the speaker has said so far.
    Words(String),
    /// The turn is over: all they said (nothing, if it was no speech).
    Said(String),
    /// The listener could not hear them.
    Failed(Failure),
}

/// The listener being asked to hear, by a thread.
struct Opening {
    result: Arc<Mutex<Option<Result<Hearing, Failure>>>>,
    event: Event,
}

/// A speaker's turn being heard (see the module's documentation).
pub(crate) struct Ears {
    opening: Option<Opening>,
    hearing: Option<Hearing>,
    /// Sound the listener has not been sent yet.
    held: Vec<i16>,
    turn: Turn,
    /// Since when the listener hears.
    hears: Option<u64>,
    /// What the listener has written so far.
    words: String,
    /// The turn is over: all that was said, or when the listener was asked
    /// for it.
    said: Option<String>,
    ending: Option<u64>,
    failed: Option<Failure>,
}

impl Ears {
    /// Begins to hear a speaker, whose sound of the moment before is
    /// `before`, and who may call the agent called `name`. `None` if no
    /// thread could be started to ask the listener.
    pub(crate) fn begin(name: &str, before: &[i16], now: u64) -> Option<Ears> {
        let calls = wake::calls(name);
        let (event, result) = (Event::create().ok()?, Arc::new(Mutex::new(None)));
        let signal = event.0.duplicate(None).ok().map(Event::from_handle)?;
        let slot = result.clone();
        runtime::thread::Builder::new()
            .name("hear")
            .spawn(move || {
                let begun = (|| {
                    let channel = proto::connect(models::NAME)
                        .map_err(|_| Failure::new(ModelsError::Engine, "the models service is not there"))?;
                    let service = models::Client::new(channel);
                    service.set_timeout(BEGIN_NS);
                    Hearing::begin(&service, calls)
                })();
                *slot.lock() = Some(begun);
                let _ = signal.signal();
            })
            .ok()?;
        Some(Ears {
            opening: Some(Opening { result, event }),
            hearing: None,
            held: before.to_vec(),
            turn: Turn::new(now),
            hears: None,
            words: String::new(),
            said: None,
            ending: None,
            failed: None,
        })
    }

    /// What says that the listener has something to say.
    pub(crate) fn handles(&self) -> Vec<(RawHandle, u32)> {
        let mut handles = Vec::new();
        if let Some(opening) = &self.opening {
            handles.push((opening.event.raw(), signals::SIGNALED));
        }
        if let Some(hearing) = &self.hearing {
            handles.push((hearing.channel().raw(), signals::READABLE | signals::PEER_CLOSED));
        }
        handles
    }

    /// Sends the listener what is held, all of it or its whole pieces.
    fn send(&mut self, all: bool) {
        let Some(hearing) = &self.hearing else { return };
        let whole = if all { self.held.len() } else { self.held.len() / PIECE * PIECE };
        if whole == 0 {
            return;
        }
        let bytes: Vec<u8> = self.held.drain(..whole).flat_map(i16::to_le_bytes).collect();
        if !hearing.sound(&bytes) {
            self.failed = Some(Failure::new(ModelsError::Engine, "the listener does not take the sound"));
        }
    }

    /// Does what the turn asks for.
    fn act(&mut self, what: Do, now: u64) {
        let asked = match (what, &self.hearing) {
            (Do::Nothing, _) => return,
            (Do::Said(said), _) => {
                self.said = Some(said);
                return;
            }
            // The listener does not hear yet, and its judge is not there
            // to ask.
            (Do::Ask, None) => {
                self.turn.not_judged(now);
                return;
            }
            // The turn ended before the listener heard: it is asked for
            // its end as soon as it does ([`Ears::poll`]).
            (Do::End, None) => return,
            (Do::Ask, Some(_)) => {
                self.send(true);
                self.hearing.as_ref().is_some_and(Hearing::pause)
            }
            (Do::End, Some(_)) => {
                self.send(true);
                self.ending = Some(now);
                self.hearing.as_ref().is_some_and(Hearing::end)
            }
        };
        if !asked {
            self.failed = Some(Failure::new(ModelsError::Engine, "the listener is gone"));
        }
    }

    /// For how long the listener has heard a sound without any words (ms).
    pub(crate) fn wordless_ms(&self, now: u64) -> u32 {
        self.hears.filter(|_| self.words.is_empty()).map_or(0, |since| (now.saturating_sub(since) / 1_000_000) as u32)
    }

    /// Takes the next of the speaker's sound, as the gate has it.
    pub(crate) fn sound(&mut self, packet: &Packet, now: u64) {
        if self.turn.over() {
            return;
        }
        if self.held.len() + packet.sound.len() <= HOLD_MAX {
            self.held.extend_from_slice(&packet.sound);
        }
        self.send(false);
        let what = self.turn.heard(packet.speaking, packet.still, now);
        self.act(what, now);
    }

    /// What has come of the turn, if anything has: asked until `None`.
    /// After [`Heard::Said`] and [`Heard::Failed`] nothing more comes.
    pub(crate) fn poll(&mut self, now: u64) -> Option<Heard> {
        if let Some(opening) = &self.opening {
            let _ = opening.event.clear();
            let begun = opening.result.lock().take()?;
            self.opening = None;
            match begun {
                Ok(hearing) => {
                    self.hearing = Some(hearing);
                    self.hears = Some(now);
                    self.send(false);
                    // A turn that was over before the listener heard.
                    if self.turn.over() {
                        self.act(Do::End, now);
                    }
                }
                Err(failure) => return Some(Heard::Failed(failure)),
            }
        }
        if let Some(failure) = self.failed.take() {
            return Some(Heard::Failed(failure));
        }
        loop {
            if let Some(said) = self.said.take() {
                return Some(Heard::Said(said.trim().into()));
            }
            match self.hearing.as_mut()?.poll() {
                Said::Words(words) if words.text != self.words => {
                    self.words = words.text;
                    self.turn.words(now);
                    return Some(Heard::Words(self.words.clone()));
                }
                Said::Words(_) => {}
                Said::Turn(turn) => {
                    let what = self.turn.judged(turn.likely, turn.said, now);
                    self.act(what, now);
                    if let Some(failure) = self.failed.take() {
                        return Some(Heard::Failed(failure));
                    }
                }
                Said::Final(text) => return Some(Heard::Said(text.trim().into())),
                Said::Failed(failure) => return Some(Heard::Failed(failure)),
                Said::Nothing => break,
            }
        }
        // A listener that does not say the end is not waited for.
        if self.ending.is_some_and(|at| now.saturating_sub(at) >= END_NS) {
            self.ending = None;
            return Some(Heard::Said(self.words.trim().into()));
        }
        None
    }

    /// When to ask again though nothing was signalled: the listener is
    /// waited for until then.
    pub(crate) fn deadline(&self) -> Option<u64> {
        self.ending.map(|at| at + END_NS)
    }
}
