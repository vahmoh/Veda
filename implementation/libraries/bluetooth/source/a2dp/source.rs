// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The signalling of an A2DP source (GAVDP's procedures over AVDTP), for
//! one sink on one signalling channel, as either side starts them: the
//! source may find the sink's endpoints and configure, open, start, suspend
//! and close a stream (the initiator), and must take the sink doing the same
//! (the acceptor), as headphones do when they connect by themselves.
//!
//! It is a state machine without input or output of its own: the service
//! hands it the packets the channel brings and the time ([`Source::receive`],
//! [`Source::tick`]), says what the transport channel did, asks it to
//! start, suspend or close, and carries out the [`Event`]s it gives (packets
//! to send, a transport channel to open, a stream's configuration and
//! state). This computer has one stream endpoint, an SBC source
//! ([`super::LOCAL_SEID`]).
//!
//! One command of this side's waits for its answer at a time, three seconds
//! at most; what the user wants meanwhile (to start, to close) is done once
//! it is answered. The sink's commands are answered at once, whatever this
//! side waits for, and checked: a command the stream's state or the
//! codec's information does not allow is rejected with AVDTP's or A2DP's
//! error.

use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;

use super::{LOCAL_SEID, SbcCapabilities, SbcConfiguration};
use crate::avdtp::{
    self, Capability, Endpoint, Message, MessageType, Reassembler, category, codec, error, media, signal,
};

/// How long a command waits for its answer (GAVDP's TGAVDP100 at most).
const ANSWER_MS: u64 = 3000;
/// How long a stream the sink configured waits for the sink to open it
/// before this side does.
const OPEN_MS: u64 = 3000;
/// How long an opened stream waits for its transport channel.
const TRANSPORT_MS: u64 = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle,
    /// Configured, not opened yet.
    Configured,
    /// Opened, its transport channel not up yet.
    Opening,
    Open,
    Streaming,
}

/// The stream, once configured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stream {
    /// The sink's endpoint.
    pub remote_seid: u8,
    pub configuration: SbcConfiguration,
    /// The sink reports how much it delays the sound.
    pub delay_reporting: bool,
}

/// Why this side's procedure failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The device has no audio sink endpoint.
    NoSink,
    /// Its audio sinks are all in use (by another source).
    Busy,
    /// None of its sinks takes SBC as this source sends it.
    NoCodec,
    /// It rejected a command (AVDTP's or A2DP's error code).
    Rejected(u8),
    /// It did not answer in time.
    NoAnswer,
    /// Its answer could not be read.
    BadAnswer,
}

/// What the service is to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Send this packet on the signalling channel.
    Send(Vec<u8>),
    /// The stream is configured (or reconfigured): encode as it says.
    Configured(Stream),
    /// Open the transport channel (to the AVDTP PSM) now: this side opened
    /// the stream. When the sink opened it, the sink opens the channel,
    /// which comes in.
    OpenTransport,
    /// Media flow (true) or do not (false).
    Streaming(bool),
    /// The sink delays the sound this much (tenths of a millisecond).
    Delay(u16),
    /// The stream is gone: close its transport channel.
    Closed,
    Failed(Failure),
}

/// This side's procedure under way.
enum Procedure {
    Discover,
    /// Asking for the capabilities of the sinks found, one by one.
    Capabilities {
        candidates: Vec<u8>,
        index: usize,
        all: bool,
    },
    Configure {
        candidates: Vec<u8>,
        index: usize,
        stream: Stream,
    },
    Open,
    Start,
    Suspend,
    Close,
    Abort,
}

/// The command waiting for its answer.
struct Pending {
    label: u8,
    signal: u8,
    deadline: u64,
}

pub struct Source {
    /// The sink's AVDTP version, as its service record says (1.3 asks for
    /// all capabilities, delay reporting among them).
    peer_version: Option<u16>,
    state: State,
    stream: Option<Stream>,
    procedure: Option<Procedure>,
    pending: Option<Pending>,
    next_label: u8,
    reassembler: Reassembler,
    events: VecDeque<Event>,
    /// What the user wants: a stream, once the one before is over; media
    /// flowing; the stream closed.
    want_stream: bool,
    want_streaming: bool,
    want_close: bool,
    /// When the sink configured the stream, so that this side opens it if
    /// the sink does not.
    configured_at: Option<u64>,
    /// When the stream was opened, so that a transport channel that does
    /// not come ends it.
    opening_at: Option<u64>,
}

impl Source {
    pub fn new(peer_version: Option<u16>) -> Source {
        Source {
            peer_version,
            state: State::Idle,
            stream: None,
            procedure: None,
            pending: None,
            next_label: 0,
            reassembler: Reassembler::default(),
            events: VecDeque::new(),
            want_stream: false,
            want_streaming: false,
            want_close: false,
            configured_at: None,
            opening_at: None,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn stream(&self) -> Option<&Stream> {
        self.stream.as_ref()
    }

    /// The next thing to do.
    pub fn next_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    /// When [`tick`](Self::tick) is due.
    pub fn deadline(&self) -> Option<u64> {
        let answer = self.pending.as_ref().map(|p| p.deadline);
        let open = self.configured_at.filter(|_| self.state == State::Configured).map(|t| t + OPEN_MS);
        let transport = self.opening_at.filter(|_| self.state == State::Opening).map(|t| t + TRANSPORT_MS);
        [answer, open, transport].into_iter().flatten().min()
    }

    /// Finds the sink's endpoints and configures and opens a stream to the
    /// first that takes SBC; [`Event::OpenTransport`] says when the
    /// transport channel is to open. A stream whose end the sink is being
    /// told ends first.
    pub fn connect(&mut self, now: u64) {
        self.want_close = false;
        self.want_stream =
            self.state == State::Idle && matches!(self.procedure, None | Some(Procedure::Close | Procedure::Abort));
        self.drive(now);
    }

    /// Starts the media, now or once the stream is open.
    pub fn start(&mut self, now: u64) {
        self.want_streaming = true;
        self.drive(now);
    }

    /// Suspends the media (nothing to play): the stream stays open.
    pub fn suspend(&mut self, now: u64) {
        self.want_streaming = false;
        self.drive(now);
    }

    /// Closes the stream (aborts one not open yet).
    pub fn close(&mut self, now: u64) {
        self.want_close = true;
        self.want_stream = false;
        self.want_streaming = false;
        // What this side was setting up is given up: its answer, if it
        // comes, is not waited for.
        if matches!(self.procedure, Some(Procedure::Discover | Procedure::Capabilities { .. })) {
            self.procedure = None;
            self.pending = None;
        }
        self.drive(now);
    }

    /// The transport channel came up.
    pub fn transport_opened(&mut self, now: u64) {
        if self.state == State::Opening {
            self.state = State::Open;
            self.opening_at = None;
            self.drive(now);
        }
    }

    /// The transport channel went, or could not be opened: the stream with
    /// it, on the sink's side too.
    pub fn transport_closed(&mut self, now: u64) {
        if !matches!(self.state, State::Opening | State::Open | State::Streaming) {
            return;
        }
        let seid = self.stream.map(|s| s.remote_seid);
        self.idle();
        if let (Some(seid), None) = (seid, &self.pending) {
            self.command(signal::ABORT, vec![seid << 2], Procedure::Abort, now);
        }
    }

    /// Handles a timer that is due.
    pub fn tick(&mut self, now: u64) {
        if self.pending.as_ref().is_some_and(|p| now >= p.deadline) {
            let ending = matches!(self.procedure, Some(Procedure::Close | Procedure::Abort));
            self.pending = None;
            self.procedure = None;
            if ending {
                // A sink that does not answer a close is closed all the same.
                self.idle();
            } else {
                self.events.push_back(Event::Failed(Failure::NoAnswer));
            }
        }
        if self.state == State::Opening && self.opening_at.is_some_and(|t| now >= t + TRANSPORT_MS) {
            self.events.push_back(Event::Failed(Failure::NoAnswer));
            self.transport_closed(now);
        }
        self.drive(now);
    }

    /// Takes a packet of the signalling channel.
    pub fn receive(&mut self, packet: &[u8], now: u64) {
        let message = match self.reassembler.push(packet) {
            Ok(Some(m)) => m,
            Ok(None) => return,
            Err(_) => {
                // A command whose start packet is bad is rejected, as its
                // signal can be told; other bad packets are dropped.
                if let [first, _, signal, ..] = *packet
                    && first & 3 == MessageType::Command as u8
                    && (first >> 2) & 3 == 1
                {
                    self.respond(first >> 4, signal & 0x3F, MessageType::Reject, vec![error::BAD_HEADER_FORMAT]);
                }
                return;
            }
        };
        match message.kind {
            MessageType::Command => self.command_received(message, now),
            _ => self.answer_received(message, now),
        }
        self.drive(now);
    }

    // ---------------------------------------------------------------
    // This side's commands

    fn command(&mut self, signal: u8, payload: Vec<u8>, procedure: Procedure, now: u64) {
        let label = self.next_label;
        self.next_label = (self.next_label + 1) & 0x0F;
        self.events.push_back(Event::Send(Message::command(label, signal, payload).encode()));
        self.pending = Some(Pending { label, signal, deadline: now + ANSWER_MS });
        self.procedure = Some(procedure);
    }

    /// What is next, once nothing waits for an answer: what the user wants
    /// of the stream's state.
    fn drive(&mut self, now: u64) {
        if self.pending.is_some() {
            return;
        }
        // (The sink may have set one up meanwhile.)
        if core::mem::take(&mut self.want_stream) && self.state == State::Idle {
            return self.command(signal::DISCOVER, Vec::new(), Procedure::Discover, now);
        }
        let Some(stream) = self.stream else { return };
        let seid = stream.remote_seid;
        if self.want_close {
            match self.state {
                State::Open | State::Streaming => self.command(signal::CLOSE, vec![seid << 2], Procedure::Close, now),
                State::Configured | State::Opening => {
                    self.command(signal::ABORT, vec![seid << 2], Procedure::Abort, now)
                }
                State::Idle => self.want_close = false,
            }
            return;
        }
        match self.state {
            State::Open if self.want_streaming => self.command(signal::START, vec![seid << 2], Procedure::Start, now),
            State::Streaming if !self.want_streaming => {
                self.command(signal::SUSPEND, vec![seid << 2], Procedure::Suspend, now)
            }
            State::Configured if self.configured_at.is_some_and(|t| now >= t + OPEN_MS) => {
                self.configured_at = None;
                self.command(signal::OPEN, vec![seid << 2], Procedure::Open, now);
            }
            _ => {}
        }
    }

    fn answer_received(&mut self, m: Message, now: u64) {
        let Some(p) = &self.pending else { return };
        // An answer to another command (one given up) is not this one's.
        if m.label != p.label || m.signal != p.signal {
            return;
        }
        self.pending = None;
        let Some(procedure) = self.procedure.take() else { return };
        let accepted = m.kind == MessageType::Accept;
        match procedure {
            Procedure::Discover => {
                if !accepted {
                    return self.fail(Failure::Rejected(m.payload.first().copied().unwrap_or(0)));
                }
                let Ok(endpoints) = Endpoint::parse_list(&m.payload) else { return self.fail(Failure::BadAnswer) };
                let sinks = endpoints.iter().filter(|e| e.media == media::AUDIO && e.sink);
                let candidates: Vec<u8> = sinks.clone().filter(|e| !e.in_use).map(|e| e.seid).collect();
                if candidates.is_empty() {
                    return self.fail(if sinks.count() > 0 { Failure::Busy } else { Failure::NoSink });
                }
                self.capabilities(candidates, 0, now);
            }
            Procedure::Capabilities { candidates, index, all } => {
                if !accepted {
                    // A sink of AVDTP before 1.3 may not know the newer
                    // command: the older one, then.
                    if all {
                        let seid = candidates[index];
                        let p = Procedure::Capabilities { candidates, index, all: false };
                        return self.command(signal::GET_CAPABILITIES, vec![seid << 2], p, now);
                    }
                    return self.next_candidate(candidates, index, Failure::Rejected(reject_code(&m)), now);
                }
                let Ok(caps) = Capability::parse_list(&m.payload) else {
                    return self.next_candidate(candidates, index, Failure::BadAnswer, now);
                };
                let sbc = avdtp::find(&caps, category::MEDIA_CODEC)
                    .and_then(Capability::codec)
                    .filter(|(media, codec, _)| *media == media::AUDIO && *codec == codec::SBC)
                    .and_then(|(_, _, info)| SbcCapabilities::parse(info))
                    .and_then(|c| SbcConfiguration::choose(&c));
                let Some(configuration) = sbc else {
                    return self.next_candidate(candidates, index, Failure::NoCodec, now);
                };
                let delay_reporting = all && avdtp::find(&caps, category::DELAY_REPORTING).is_some();
                let stream = Stream { remote_seid: candidates[index], configuration, delay_reporting };
                let mut list =
                    vec![Capability::media_transport(), Capability::audio_codec(codec::SBC, &configuration.encode())];
                if delay_reporting {
                    list.push(Capability::delay_reporting());
                }
                let mut payload = vec![stream.remote_seid << 2, LOCAL_SEID << 2];
                payload.extend_from_slice(&Capability::encode_list(&list));
                self.command(
                    signal::SET_CONFIGURATION,
                    payload,
                    Procedure::Configure { candidates, index, stream },
                    now,
                );
            }
            Procedure::Configure { candidates, index, stream } => {
                if !accepted {
                    // A set rejection names a category, then the error.
                    let code = m.payload.get(1).copied().unwrap_or(0);
                    if code == error::SEP_IN_USE {
                        return self.next_candidate(candidates, index, Failure::Busy, now);
                    }
                    return self.fail(Failure::Rejected(code));
                }
                // The sink may have configured this endpoint meanwhile: then
                // its configuration stands, and this side's goes.
                if self.state != State::Idle {
                    return;
                }
                self.state = State::Configured;
                self.stream = Some(stream);
                self.events.push_back(Event::Configured(stream));
                // Closed meanwhile: abort it, as `drive` does.
                if !self.want_close {
                    self.command(signal::OPEN, vec![stream.remote_seid << 2], Procedure::Open, now);
                }
            }
            Procedure::Open => {
                if !accepted {
                    self.events.push_back(Event::Failed(Failure::Rejected(reject_code(&m))));
                    // Back to idle on both sides.
                    let seid = self.stream.map_or(0, |s| s.remote_seid);
                    return self.command(signal::ABORT, vec![seid << 2], Procedure::Abort, now);
                }
                if self.state == State::Configured {
                    self.state = State::Opening;
                    self.opening_at = Some(now);
                    self.events.push_back(Event::OpenTransport);
                }
            }
            Procedure::Start => {
                if accepted && self.state == State::Open {
                    self.state = State::Streaming;
                    self.events.push_back(Event::Streaming(true));
                } else if !accepted {
                    self.want_streaming = false;
                    self.events.push_back(Event::Failed(Failure::Rejected(m.payload.get(1).copied().unwrap_or(0))));
                }
            }
            Procedure::Suspend => {
                if accepted && self.state == State::Streaming {
                    self.state = State::Open;
                    self.events.push_back(Event::Streaming(false));
                }
            }
            Procedure::Close => {
                if accepted {
                    self.idle();
                } else {
                    let seid = self.stream.map_or(0, |s| s.remote_seid);
                    self.command(signal::ABORT, vec![seid << 2], Procedure::Abort, now);
                }
            }
            // An abort cannot be rejected: either way, it is over.
            Procedure::Abort => self.idle(),
        }
    }

    fn capabilities(&mut self, candidates: Vec<u8>, index: usize, now: u64) {
        let all = self.peer_version.is_some_and(|v| v >= 0x0103);
        let seid = candidates[index];
        let signal = if all { signal::GET_ALL_CAPABILITIES } else { signal::GET_CAPABILITIES };
        self.command(signal, vec![seid << 2], Procedure::Capabilities { candidates, index, all }, now);
    }

    /// Tries the sink after `index`, or fails with `why`.
    fn next_candidate(&mut self, candidates: Vec<u8>, index: usize, why: Failure, now: u64) {
        if index + 1 < candidates.len() {
            self.capabilities(candidates, index + 1, now);
        } else {
            self.fail(why);
        }
    }

    fn fail(&mut self, why: Failure) {
        self.procedure = None;
        self.events.push_back(Event::Failed(why));
    }

    /// The stream is gone, its transport to close.
    fn idle(&mut self) {
        let had = self.state != State::Idle;
        self.state = State::Idle;
        self.stream = None;
        self.configured_at = None;
        self.opening_at = None;
        self.want_close = false;
        self.want_streaming = false;
        if had {
            self.events.push_back(Event::Closed);
        }
    }

    // ---------------------------------------------------------------
    // The sink's commands

    fn respond(&mut self, label: u8, signal: u8, kind: MessageType, payload: Vec<u8>) {
        self.events.push_back(Event::Send(Message { label, kind, signal, payload }.encode()));
    }

    fn command_received(&mut self, m: Message, now: u64) {
        let (label, signal) = (m.label, m.signal);
        let accept = |s: &mut Source, payload| s.respond(label, signal, MessageType::Accept, payload);
        let reject = |s: &mut Source, payload| s.respond(label, signal, MessageType::Reject, payload);
        // Commands that name this side's endpoint first; ours is the only
        // one.
        let ours = m.payload.first().map(|b| b >> 2) == Some(LOCAL_SEID);
        match signal {
            signal::DISCOVER => {
                let in_use = self.state != State::Idle;
                let ep = Endpoint { seid: LOCAL_SEID, in_use, media: media::AUDIO, sink: false };
                accept(self, ep.encode().to_vec());
            }
            signal::GET_CAPABILITIES | signal::GET_ALL_CAPABILITIES => {
                if m.payload.len() != 1 {
                    return reject(self, vec![error::BAD_LENGTH]);
                }
                if !ours {
                    return reject(self, vec![error::BAD_ACP_SEID]);
                }
                let mut caps = vec![
                    Capability::media_transport(),
                    Capability::audio_codec(codec::SBC, &SbcCapabilities::ours().encode()),
                ];
                // Delay reporting is AVDTP 1.3's, which only the newer
                // command lists.
                if signal == signal::GET_ALL_CAPABILITIES {
                    caps.push(Capability::delay_reporting());
                }
                accept(self, Capability::encode_list(&caps));
            }
            signal::SET_CONFIGURATION => {
                if m.payload.len() < 2 {
                    return reject(self, vec![0, error::BAD_LENGTH]);
                }
                if !ours {
                    return reject(self, vec![0, error::BAD_ACP_SEID]);
                }
                // In use: configured, or being configured by this side.
                if self.state != State::Idle || matches!(self.procedure, Some(Procedure::Configure { .. })) {
                    return reject(self, vec![0, error::SEP_IN_USE]);
                }
                let remote_seid = m.payload[1] >> 2;
                match configuration(&m.payload[2..]) {
                    Ok((configuration, delay_reporting)) => {
                        let stream = Stream { remote_seid, configuration, delay_reporting };
                        // What this side was setting up, the sink did.
                        if matches!(self.procedure, Some(Procedure::Discover | Procedure::Capabilities { .. })) {
                            self.procedure = None;
                            self.pending = None;
                        }
                        self.state = State::Configured;
                        self.stream = Some(stream);
                        self.configured_at = Some(now);
                        accept(self, Vec::new());
                        self.events.push_back(Event::Configured(stream));
                    }
                    Err((category, code)) => reject(self, vec![category, code]),
                }
            }
            signal::GET_CONFIGURATION => {
                if !ours {
                    return reject(self, vec![error::BAD_ACP_SEID]);
                }
                match self.stream {
                    Some(s) => {
                        let mut list = vec![
                            Capability::media_transport(),
                            Capability::audio_codec(codec::SBC, &s.configuration.encode()),
                        ];
                        if s.delay_reporting {
                            list.push(Capability::delay_reporting());
                        }
                        accept(self, Capability::encode_list(&list));
                    }
                    None => reject(self, vec![error::BAD_STATE]),
                }
            }
            signal::RECONFIGURE => {
                if !ours {
                    return reject(self, vec![0, error::BAD_ACP_SEID]);
                }
                if self.state != State::Open {
                    let code = if self.state == State::Idle { error::SEP_NOT_IN_USE } else { error::BAD_STATE };
                    return reject(self, vec![0, code]);
                }
                let Some(mut stream) = self.stream else { return reject(self, vec![0, error::BAD_STATE]) };
                match reconfiguration(&m.payload[1..]) {
                    Ok(configuration) => {
                        stream.configuration = configuration;
                        self.stream = Some(stream);
                        accept(self, Vec::new());
                        self.events.push_back(Event::Configured(stream));
                    }
                    Err((category, code)) => reject(self, vec![category, code]),
                }
            }
            signal::OPEN => {
                if !ours {
                    return reject(self, vec![error::BAD_ACP_SEID]);
                }
                if self.state != State::Configured || matches!(self.procedure, Some(Procedure::Open)) {
                    return reject(self, vec![error::BAD_STATE]);
                }
                // The sink opens the transport channel, which comes in.
                self.state = State::Opening;
                self.configured_at = None;
                self.opening_at = Some(now);
                accept(self, Vec::new());
            }
            signal::START => {
                if m.payload.is_empty() || !m.payload.iter().all(|b| b >> 2 == LOCAL_SEID) {
                    let seid = m.payload.first().copied().unwrap_or(0);
                    return reject(self, vec![seid, error::BAD_ACP_SEID]);
                }
                if self.state != State::Open {
                    return reject(self, vec![LOCAL_SEID << 2, error::BAD_STATE]);
                }
                self.state = State::Streaming;
                self.want_streaming = true;
                accept(self, Vec::new());
                self.events.push_back(Event::Streaming(true));
            }
            signal::SUSPEND => {
                if m.payload.is_empty() || !m.payload.iter().all(|b| b >> 2 == LOCAL_SEID) {
                    let seid = m.payload.first().copied().unwrap_or(0);
                    return reject(self, vec![seid, error::BAD_ACP_SEID]);
                }
                if self.state != State::Streaming {
                    return reject(self, vec![LOCAL_SEID << 2, error::BAD_STATE]);
                }
                self.state = State::Open;
                self.want_streaming = false;
                accept(self, Vec::new());
                self.events.push_back(Event::Streaming(false));
            }
            signal::CLOSE => {
                if !ours {
                    return reject(self, vec![error::BAD_ACP_SEID]);
                }
                if !matches!(self.state, State::Open | State::Streaming) {
                    return reject(self, vec![error::BAD_STATE]);
                }
                accept(self, Vec::new());
                self.idle();
            }
            signal::ABORT => {
                // Never rejected; an abort of another endpoint is not
                // answered (AVDTP 8.16.2).
                if ours {
                    accept(self, Vec::new());
                    self.idle();
                }
            }
            signal::DELAY_REPORT => {
                if m.payload.len() != 3 {
                    return reject(self, vec![error::BAD_LENGTH]);
                }
                if !ours {
                    return reject(self, vec![error::BAD_ACP_SEID]);
                }
                if self.state == State::Idle {
                    return reject(self, vec![error::BAD_STATE]);
                }
                accept(self, Vec::new());
                self.events.push_back(Event::Delay(u16::from_be_bytes([m.payload[1], m.payload[2]])));
            }
            // No content protection: SCMS-T is not offered.
            signal::SECURITY_CONTROL => reject(self, vec![error::BAD_STATE]),
            _ => self.respond(label, signal, MessageType::GeneralReject, Vec::new()),
        }
    }
}

/// The code of a rejection that carries only one.
fn reject_code(m: &Message) -> u8 {
    m.payload.first().copied().unwrap_or(0)
}

/// The configuration of a set configuration's capabilities: a media
/// transport, SBC within what this source sends, and maybe delay
/// reporting. Else the category and error to reject it with.
fn configuration(payload: &[u8]) -> Result<(SbcConfiguration, bool), (u8, u8)> {
    let caps = Capability::parse_list(payload)?;
    if avdtp::find(&caps, category::MEDIA_TRANSPORT).is_none() {
        return Err((category::MEDIA_TRANSPORT, error::INVALID_CAPABILITIES));
    }
    for c in &caps {
        match c.category {
            category::MEDIA_TRANSPORT | category::MEDIA_CODEC | category::DELAY_REPORTING => {}
            category::CONTENT_PROTECTION => return Err((c.category, super::error::INVALID_CP_TYPE)),
            other => return Err((other, error::BAD_SERV_CATEGORY)),
        }
    }
    let codec = codec_configuration(&caps)?;
    Ok((codec, avdtp::find(&caps, category::DELAY_REPORTING).is_some()))
}

/// A reconfiguration's new codec configuration (it may change only the
/// codec's and content protection's).
fn reconfiguration(payload: &[u8]) -> Result<SbcConfiguration, (u8, u8)> {
    let caps = Capability::parse_list(payload)?;
    if let Some(c) = caps.iter().find(|c| c.category != category::MEDIA_CODEC) {
        return Err((c.category, error::INVALID_CAPABILITIES));
    }
    codec_configuration(&caps)
}

fn codec_configuration(caps: &[Capability]) -> Result<SbcConfiguration, (u8, u8)> {
    let codec_cap =
        avdtp::find(caps, category::MEDIA_CODEC).ok_or((category::MEDIA_CODEC, error::INVALID_CAPABILITIES))?;
    let Some((media, codec_type, info)) = codec_cap.codec() else {
        return Err((category::MEDIA_CODEC, error::BAD_PAYLOAD_FORMAT));
    };
    if media != media::AUDIO {
        return Err((category::MEDIA_CODEC, super::error::INVALID_CODEC_TYPE));
    }
    if codec_type != codec::SBC {
        return Err((category::MEDIA_CODEC, super::error::NOT_SUPPORTED_CODEC_TYPE));
    }
    SbcConfiguration::from_info(info).map_err(|code| (category::MEDIA_CODEC, code))
}
