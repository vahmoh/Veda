// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Listening for the agent's name while it is asleep.
//!
//! The microphone stays open and a voice detector runs here, on the
//! computer: while nobody speaks, nothing leaves it. When someone does, what
//! they say — with the moment before, so the first word is not cut — is
//! streamed to Deepgram's speech recognition (Nova-3, with the agent's name
//! as a key term), until they have been quiet for a few seconds, or nothing
//! was said in words for a while. Each piece of transcript, and what was
//! said since the last pause, is checked for the agent's name
//! ([`agent::wake::call`]). A call wakes it once the sentence is over
//! (the recogniser may finish "Hey Veda," before the rest of it), and with
//! the rest of the sentence becomes the first thing the user said in the
//! conversation.
//!
//! Nothing it hears, the agent's name included, tells the window system
//! that the user is there: it hears whatever is said near the computer,
//! which would otherwise keep an unattended one from locking (see
//! `agent::presence`).
//!
//! The detector is [`audio::vad::Vad`]; music or a television can seem
//! like speech to it. What the computer plays itself (music, a video)
//! comes back into the microphone too. The audio service cancels most of
//! it, but what is left still sounds like speech, and gets louder with the
//! music. So while something plays, recognition starts only for a sound
//! louder than that sound's echo can be, as the conversation's echo gate
//! decides ([`agent::gate`]): in the microphone as recorded too, since
//! someone calling over the music adds sound to the room, and what the
//! canceller lets through does not.
//!
//! Other sound — a television, music from elsewhere — reaches the
//! recogniser. When it heard no words for a while, the sound it was given
//! is taken for such a background ([`agent::wake::Background`]): until
//! it stops, recognition starts again only for a sound that stands out
//! from it (louder than its usual peaks), so the television does not keep
//! the recogniser busy, while someone calling over it still does. It
//! stops when the sound has been well below its usual level for longer
//! than a pause between songs, not when the detector hears nothing like
//! speech for a while, which a quiet passage of the music does.
//!
//! Recognition costs a fraction of a conversation, and a budget caps how
//! long it may run each hour ([`SharedBudget`]): the agent's, as listening
//! starts anew at every wake, after every conversation and on every change
//! of settings.
//!
//! Where the agent asks its language model itself and speech is on this
//! computer (`crate::spoken`), the recogniser is the models service's
//! listener ([`Listener::local`], [`crate::ears`]), and nothing that is
//! said leaves the computer. All of the above holds there too: the
//! listener's work is this computer's, which a television must not keep
//! busy all day either. What it hears is taken a turn at a time: a call
//! wakes the agent when the speaker has finished, as the listener's judge
//! of a turn's end has it.

use core::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use abi::{RawHandle, signals};
use agent::deepgram;
use agent::gate::{EchoGate, Verdict};
use agent::said;
use agent::wake::{self, Background, Budget, Over};
use audio::vad::Vad;
use serde_json::json;
use web::ws::{Message, WebSocket};
use web::{Conn, WebError};

use crate::ears::{Ears, Heard};
use crate::session::{self, Connector};
use crate::voice::MIC_RATE;

/// A detector frame: 20 ms.
const FRAME: usize = (MIC_RATE / 50) as usize;
/// Audio kept from before speech starts.
const PREROLL: usize = (MIC_RATE as usize) * 6 / 10;
/// The most audio held while the connection opens.
const HOLD_MAX: usize = (MIC_RATE as usize) * 10;
/// Audio goes out in 100 ms messages.
const PACKET: usize = (MIC_RATE / 10) as usize;
/// Recognition stops after this much quiet...
const QUIET_NS: u64 = 3_000_000_000;
/// ... or this long (someone talking on and on).
const STREAM_MAX_NS: u64 = 60_000_000_000;
/// Recognition allowed per hour.
const BUDGET_NS: u64 = 10 * 60_000_000_000;
const HOUR_NS: u64 = 3_600_000_000_000;
/// After a failed connection, wait this long before trying again.
const RETRY_NS: u64 = 30_000_000_000;
/// Recognition also stops after this long without a word (music).
const WORDLESS_NS: u64 = 8_000_000_000;
/// The levels kept to judge such sound by: ten seconds' (music builds up).
const BACKGROUND_FRAMES: usize = 500;
/// A sound stands out from it when its last tenth of a second does.
const RECENT_FRAMES: usize = 5;
/// Speech starts an utterance after this long (ms): a name takes longer,
/// a knock or a cough does not.
const START_MS: u32 = 200;
/// The detector learns the room's background for this long before
/// anything starts recognition (until then, a fan sounds like speech).
const WARM_UP_NS: u64 = 1_600_000_000;
/// Near misses are logged with this many words at most.
const LOG_WORDS: usize = 8;
/// After a call, the rest of the sentence is awaited until the speaker
/// pauses, or no words came for this long ...
const CALL_REST_NS: u64 = 1_500_000_000;
/// ... and at most this long.
const CALL_MAX_NS: u64 = 6_000_000_000;

/// The budget of recognition, which every listener draws on.
pub type SharedBudget = Rc<RefCell<Budget>>;

/// The agent's budget of recognition, from `now`.
pub fn budget(now: u64) -> SharedBudget {
    Rc::new(RefCell::new(Budget::new(BUDGET_NS, HOUR_NS, now)))
}

/// A call heard while the speaker may still be talking ("Hey Veda," ...
/// "what time is it?").
struct Call {
    /// What was said, from the call on.
    said: String,
    /// Something was asked, with the name or after it.
    asked: bool,
    /// The recogniser heard the speaker pause after the latest words.
    ended: bool,
    /// When the call was heard, and the latest words after it.
    at: u64,
    words_ns: u64,
}

/// Listening for the agent's name (see the module documentation).
pub struct Listener {
    name: String,
    key: String,
    url: String,
    vad: Vad,
    /// Audio not yet a whole frame, and beside it what was playing and the
    /// microphone as recorded (empty if the audio service does not say).
    partial: Vec<i16>,
    partial_playing: Vec<i16>,
    partial_recorded: Vec<i16>,
    /// Tells the echo of what the computer plays from someone in the room.
    gate: EchoGate,
    preroll: VecDeque<i16>,
    /// Audio waiting for the connection.
    held: Vec<i16>,
    connector: Option<Connector>,
    stream: Option<WebSocket<Conn>>,
    started_ns: u64,
    last_speech_ns: u64,
    last_words_ns: u64,
    /// The level of each recent frame (dBFS), newest last.
    levels: VecDeque<f32>,
    /// The sound going on that held no words (see the module
    /// documentation), while it goes on.
    background: Option<Background>,
    /// Whether someone speaks over it.
    over: Over,
    /// What was said in this stretch of speech (final transcripts).
    heard: String,
    /// A call waiting for the rest of its sentence.
    call: Option<Call>,
    retry_at: u64,
    /// When listening began.
    since_ns: u64,
    budget: SharedBudget,
    /// The recogniser is the listener on this computer, and the turn it
    /// hears.
    local: bool,
    ears: Option<Ears>,
    /// When recognition last ended.
    ended_ns: u64,
    /// That listener could not hear: whoever listens looks whether it is
    /// still there.
    failed: bool,
}

impl Listener {
    /// Listens for `name`; `url` is Deepgram's (or a simulator's), and
    /// recognition draws on `budget`.
    pub fn new(name: &str, key: &str, url: String, now: u64, budget: SharedBudget) -> Listener {
        println!("listening for its name");
        let mut vad = Vad::new(MIC_RATE);
        vad.set_timing(START_MS, 600);
        Listener {
            name: name.into(),
            key: key.into(),
            url,
            vad,
            partial: Vec::new(),
            partial_playing: Vec::new(),
            partial_recorded: Vec::new(),
            gate: EchoGate::new(),
            preroll: VecDeque::with_capacity(PREROLL),
            held: Vec::new(),
            connector: None,
            stream: None,
            started_ns: 0,
            last_speech_ns: 0,
            last_words_ns: 0,
            levels: VecDeque::with_capacity(BACKGROUND_FRAMES),
            background: None,
            over: Over::default(),
            heard: String::new(),
            call: None,
            retry_at: 0,
            since_ns: now,
            budget,
            local: false,
            ears: None,
            ended_ns: 0,
            failed: false,
        }
    }

    /// Listens for `name` with the listener on this computer;
    /// recognition draws on `budget`.
    pub fn local(name: &str, now: u64, budget: SharedBudget) -> Listener {
        let mut listener = Listener::new(name, "", String::new(), now, budget);
        listener.local = true;
        listener
    }

    /// The listener on this computer could not hear.
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// What to wait on besides the microphone.
    pub fn wait_handles(&self) -> Vec<(RawHandle, u32)> {
        let mut v = Vec::new();
        if let Some(c) = &self.connector {
            v.push((c.handle(), signals::SIGNALED));
        }
        if let Some(s) = &self.stream {
            v.push((web::Connection::handle(s.connection()), signals::READABLE | signals::PEER_CLOSED));
        }
        if let Some(ears) = &self.ears {
            v.extend(ears.handles());
        }
        v
    }

    /// When to look again though nothing was signalled.
    pub fn deadline(&self) -> Option<u64> {
        self.ears.as_ref().and_then(Ears::deadline)
    }

    fn recognising(&self) -> bool {
        self.connector.is_some() || self.stream.is_some() || self.ears.is_some()
    }

    /// Takes echo-cancelled microphone audio, and what was playing and the
    /// microphone as recorded at the same moments (empty if unknown).
    pub fn hear(&mut self, pcm: &[i16], playing: &[i16], recorded: &[i16], now: u64) {
        use audio::level::rms_dbfs;
        let mut partial = core::mem::take(&mut self.partial);
        partial.extend_from_slice(pcm);
        self.partial_playing.extend_from_slice(playing);
        self.partial_recorded.extend_from_slice(recorded);
        let whole = partial.len() / FRAME * FRAME;
        for (k, f) in partial[..whole].chunks(FRAME).enumerate() {
            let at = k * FRAME..(k + 1) * FRAME;
            let level = rms_dbfs(f);
            // All the computer plays counts as its own voice here: none of
            // it is someone calling.
            let playing_db = self.partial_playing.get(at.clone()).map_or(-100.0, rms_dbfs);
            let recorded_db = self.partial_recorded.get(at).map_or(level, rms_dbfs);
            let echo = self.gate.packet(level, recorded_db, playing_db, playing_db) == Verdict::Hold;
            self.vad.process(f);
            let speaking = self.vad.speaking();
            if speaking {
                self.last_speech_ns = now;
            }
            if self.levels.len() == BACKGROUND_FRAMES {
                self.levels.pop_front();
            }
            self.levels.push_back(level);
            if let Some(b) = &mut self.background
                && !b.hear(level, now)
            {
                println!("the sound without words stopped");
                self.background = None;
            }
            // Over a sound without words the detector hears speech all
            // the time: who speaks over it is louder than it, and has
            // paused when it alone is left.
            let over = match self.background {
                Some(_) => {
                    let window: Vec<f32> = self.levels.iter().copied().collect();
                    self.over.hear(&window, level)
                }
                None => true,
            };
            if let Some(ears) = &mut self.ears {
                ears.sound(f, speaking && !echo && over, now);
            } else if self.recognising() {
                if self.held.len() + f.len() <= HOLD_MAX {
                    self.held.extend_from_slice(f);
                }
            } else if speaking && !echo && (self.background.is_none() || self.stands_out()) && self.may_recognise(now) {
                println!("someone is speaking");
                self.held.clear();
                self.held.extend(self.preroll.drain(..));
                self.held.extend_from_slice(f);
                self.heard.clear();
                self.started_ns = now;
                if self.local {
                    // A sound that goes on from one turn to the next
                    // without a word is one sound without words. What
                    // stands out of a background is a sound of its own,
                    // listened to for as long as any.
                    if self.background.is_some() || now.saturating_sub(self.ended_ns) > QUIET_NS {
                        self.last_words_ns = now;
                    }
                    self.ears = Ears::begin(&core::mem::take(&mut self.held), now);
                } else {
                    self.last_words_ns = now;
                    self.connector = Connector::start(self.url.clone(), self.key.clone());
                }
                if !self.recognising() {
                    self.retry_at = now + RETRY_NS;
                }
            } else {
                for &s in f {
                    if self.preroll.len() == PREROLL {
                        self.preroll.pop_front();
                    }
                    self.preroll.push_back(s);
                }
            }
        }
        partial.drain(..whole);
        self.partial = partial;
        let side = whole.min(self.partial_playing.len());
        self.partial_playing.drain(..side);
        let side = whole.min(self.partial_recorded.len());
        self.partial_recorded.drain(..side);
    }

    /// The last tenth of a second is clearly louder than the background's
    /// usual peaks ([`wake::stands_out`]).
    fn stands_out(&self) -> bool {
        let window: Vec<f32> = self.levels.iter().copied().collect();
        wake::stands_out(&window, &window[window.len().saturating_sub(RECENT_FRAMES)..])
    }

    fn may_recognise(&mut self, now: u64) -> bool {
        if now < self.since_ns + WARM_UP_NS {
            return false;
        }
        let mut budget = self.budget.borrow_mut();
        if !budget.allows(now) {
            if budget.report_exhausted() {
                println!("listening for its name paused: much speech this hour");
            }
            return false;
        }
        now >= self.retry_at
    }

    /// Ends recognition (quietly or after an error).
    fn stop(&mut self, now: u64) {
        if let Some(mut s) = self.stream.take() {
            let _ = s.send_text(&json!({ "type": "CloseStream" }).to_string());
            self.budget.borrow_mut().spend(now.saturating_sub(self.started_ns));
        }
        if self.ears.take().is_some() {
            self.budget.borrow_mut().spend(now.saturating_sub(self.started_ns));
            self.ended_ns = now;
        }
        self.connector = None;
        self.held.clear();
        self.heard.clear();
        self.call = None;
    }

    /// Moves the listener on this computer along; returns what was said
    /// if it addressed the agent by name.
    fn poll_local(&mut self, now: u64) -> Option<String> {
        while let Some(heard) = self.ears.as_mut().and_then(|ears| ears.poll(now)) {
            match heard {
                Heard::Words(words) => {
                    self.last_words_ns = now;
                    self.heard = words;
                }
                // The speaker has finished: a call wakes the agent.
                Heard::Said(said) => {
                    self.stop(now);
                    if let Some(said) = wake::call(&said, &self.name) {
                        println!("woken by its name");
                        return Some(said);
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
        if self.ears.is_some() && now.saturating_sub(self.last_words_ns) > WORDLESS_NS {
            if self.background.is_none() {
                println!("sound without words; listening for its name over it");
                self.background = Background::new(self.levels.iter().copied(), now);
            } else {
                println!("what stood out of the sound held no words");
            }
            self.stop(now);
        }
        None
    }

    /// Moves recognition along; returns what was said if it addressed the
    /// agent by name.
    pub fn poll(&mut self, now: u64) -> Option<String> {
        if self.local {
            return self.poll_local(now);
        }
        if let Some(c) = &self.connector
            && let Some(r) = c.take()
        {
            self.connector = None;
            match r {
                Ok(mut ws) => {
                    session::bound_writes(&mut ws);
                    self.stream = Some(ws);
                }
                Err(e) => {
                    println!("cannot listen for its name: {}", e);
                    let auth = matches!(e, WebError::Status { code: 401 | 403, .. });
                    self.retry_at = now + if auth { 10 * RETRY_NS } else { RETRY_NS };
                    self.held.clear();
                }
            }
        }
        let mut failed = false;
        let mut near_misses = Vec::new();
        if let Some(ws) = &mut self.stream {
            // What was held while connecting, then the live audio.
            for chunk in self.held.chunks(PACKET) {
                let bytes: Vec<u8> = chunk.iter().flat_map(|s| s.to_le_bytes()).collect();
                if ws.send_binary(&bytes).is_err() {
                    failed = true;
                    break;
                }
            }
            self.held.clear();
            loop {
                match ws.poll() {
                    Ok(Some(Message::Text(t))) => {
                        let Some(h) = deepgram::parse_listen_result(&t) else { continue };
                        let piece = h.text.trim();
                        if let Some(c) = &mut self.call {
                            // The rest of the sentence (interim words say
                            // that the speaker goes on).
                            if !piece.is_empty() {
                                c.asked = true;
                                c.ended = false;
                                c.words_ns = now;
                                if h.is_final {
                                    c.said.push(' ');
                                    c.said.push_str(piece);
                                }
                            }
                            c.ended |= h.speech_final;
                            continue;
                        }
                        if h.is_final && !piece.is_empty() {
                            self.last_words_ns = now;
                            if !self.heard.is_empty() {
                                self.heard.push(' ');
                            }
                            self.heard.push_str(piece);
                            // This piece on its own (other words may come
                            // before it: a song, someone else), or with what
                            // came before it since the last pause ("Hey" ...
                            // "Veda").
                            let call = wake::call(piece, &self.name).or_else(|| wake::call(&self.heard, &self.name));
                            if let Some(said) = call {
                                let asked = wake::addressed(&said, &self.name).is_some_and(|r| !r.is_empty());
                                self.call = Some(Call { said, asked, ended: h.speech_final, at: now, words_ns: now });
                                continue;
                            }
                            if wake::resembles(piece, &self.name) {
                                near_misses
                                    .push(piece.split_whitespace().take(LOG_WORDS).collect::<Vec<_>>().join(" "));
                            }
                        }
                        if h.speech_final {
                            self.heard.clear();
                        }
                    }
                    Ok(Some(Message::Close { .. })) | Err(_) => {
                        failed = true;
                        break;
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                }
            }
        }
        for m in near_misses {
            println!("heard something like its name, not a call: \"{}\"", said::said(&m));
        }
        // A call wakes the agent once the speaker has finished the sentence:
        // the recogniser heard them pause (after just the name, the detector
        // must hear them stop too), or no words came for a moment.
        let finished = self.call.as_ref().is_some_and(|c| {
            failed
                || (c.ended && (c.asked || !self.vad.speaking()))
                || now.saturating_sub(c.words_ns) > CALL_REST_NS
                || now.saturating_sub(c.at) > CALL_MAX_NS
        });
        if finished {
            let said = self.call.take().map(|c| c.said);
            self.stop(now);
            println!("woken by its name");
            return said;
        }
        if failed {
            println!("listening for its name: the connection ended");
            self.stop(now);
            self.retry_at = now + RETRY_NS / 6;
        } else if self.recognising() && self.call.is_none() {
            let wordless = self.stream.is_some() && now.saturating_sub(self.last_words_ns) > WORDLESS_NS;
            if wordless && self.background.is_none() {
                println!("sound without words; listening for its name over it");
                self.background = Background::new(self.levels.iter().copied(), now);
            }
            if wordless
                || now.saturating_sub(self.last_speech_ns) > QUIET_NS
                || now.saturating_sub(self.started_ns) > STREAM_MAX_NS
            {
                self.stop(now);
            }
        }
        None
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop(runtime::time::now_ns());
    }
}
