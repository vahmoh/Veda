// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The agent's ears and voice.
//!
//! * The microphone: a 16 kHz capture stream with echo cancellation, so
//!   the agent can listen while it talks (and be interrupted) without
//!   hearing itself. Beside the sound the audio service delivers how loud
//!   the echo left in it may be, for the echo gate (`agent::gate`).
//! * The voice: a 24 kHz mono playback stream. Speech arrives in bursts,
//!   a sentence at a time as the models service's voice has made it, at
//!   times ahead of what plays and at times behind; what does
//!   not fit in the stream's ring waits in a queue. An answer starts
//!   playing once some of it has arrived (or all of it), a quarter of a
//!   second at first: starting on the first packet would turn every late
//!   one into a gap. Each time the voice runs dry in the middle of an
//!   answer it gathers more before going on, and every answer after that
//!   (up to three quarters of a second); answers that play through bring
//!   it back down little by little. A jitter buffer, as in a phone call.
//!   When someone speaks the voice falls silent at once ([`Voice::hold`]).
//!   It goes on from the last gap between two words, or before that if it
//!   drew breath there ([`Voice::go_on`]); or, if the user interrupts,
//!   [`Voice::stop_speaking`] drops all that is left of it. The stream
//!   stays open between answers; at the end of each it is marked as ended,
//!   so the audio service plays out its last samples and does not take the
//!   silence after it for the voice starving.
//! * Levels for the interface's animation: how loud the voice that is
//!   audible *right now* is (from the stream's played position), and how
//!   loud whoever speaks into the microphone is (with a meter's ballistics:
//!   `audio::level`), not the room or the agent itself.

use std::collections::VecDeque;

use ::agent::gap;
use ::agent::gate::{PACKET, Packet, RATE};
use ::audio::level::{self, LevelMeter};
use abi::{RawHandle, signals};
use proto::audio::{InputSpec, InputStream, OutputStream, StreamSpec, audio, ring};

/// Microphone rate (what the listener takes).
pub const MIC_RATE: u32 = RATE;
/// Voice rate (what the voice gives).
pub const VOICE_RATE: u32 = 24_000;
/// The voice stream's buffer, at least (the voice arrives faster than real
/// time and is written ahead).
const STREAM_FRAMES: u32 = VOICE_RATE * 4;
/// Voice samples kept to measure the audible level, beyond what the
/// stream's buffer holds: what has left it and is not played yet.
const RECENT_PLAYING: u32 = VOICE_RATE;
/// An answer starts playing once this much of it is here (in ms), at
/// least and at most ...
const PREBUFFER_MIN_MS: u32 = 250;
const PREBUFFER_MAX_MS: u32 = 750;
/// ... more by this each time the voice runs dry mid-answer, less by this
/// after an answer that played through ...
const PREBUFFER_STEP_MS: u32 = 125;
const PREBUFFER_RELAX_MS: u32 = 25;
/// ... or once all of it is here, or this long after that much should have
/// arrived.
const PREBUFFER_GRACE_MS: u32 = 150;
/// The levels the animation shows, from nothing to a voice at its loudest
/// (dBFS).
const QUIET_DB: f32 = -50.0;
const LOUD_DB: f32 = -6.0;
/// The voice's level is measured over 25 ms.
const AUDIBLE: usize = (VOICE_RATE / 40) as usize;

/// The microphone and the voice (see the module documentation).
pub struct Voice {
    client: audio::Client,
    mic: Option<InputStream>,
    speaker: Option<OutputStream>,
    /// Voice that did not fit into the stream yet.
    queue: VecDeque<i16>,
    /// Since when the start of an answer is held back to gather some of
    /// it first.
    gathering_since: Option<u64>,
    /// All of the current answer has arrived (or none is under way).
    complete: bool,
    /// How much of an answer is gathered before it plays (ms), and whether
    /// the current one ran dry.
    prebuffer_ms: u32,
    ran_dry: bool,
    /// The stream is marked as ended (all of an answer is in it).
    ended: bool,
    /// The voice waits, with all that it is given.
    held: bool,
    /// The most recent voice samples written, as many as the stream may
    /// still be playing (`recent_most`: its buffer may be longer than was
    /// asked for); `recent_end` is the frame index just after the last one.
    recent: VecDeque<i16>,
    recent_end: u64,
    recent_most: usize,
    /// How loud whoever speaks into the microphone is.
    mic_meter: LevelMeter,
    scratch: Vec<i16>,
    /// What the microphone recorded, and how loud the echo in it may be.
    sound: Vec<i16>,
    echo: Vec<i16>,
}

impl Voice {
    /// Connects to the audio service (streams are opened on demand).
    pub fn new() -> Option<Voice> {
        let client = audio::Client::new(proto::connect(audio::NAME).ok()?);
        let mut mic_meter = LevelMeter::new(MIC_RATE);
        mic_meter.set_range(QUIET_DB, LOUD_DB);
        Some(Voice {
            client,
            mic: None,
            speaker: None,
            queue: VecDeque::new(),
            gathering_since: None,
            complete: true,
            prebuffer_ms: PREBUFFER_MIN_MS,
            ran_dry: false,
            ended: false,
            held: false,
            recent: VecDeque::with_capacity((STREAM_FRAMES + RECENT_PLAYING) as usize),
            recent_end: 0,
            recent_most: (STREAM_FRAMES + RECENT_PLAYING) as usize,
            mic_meter,
            scratch: vec![0; 4096],
            sound: Vec::new(),
            echo: Vec::new(),
        })
    }

    /// The microphone is open.
    pub fn mic_open(&self) -> bool {
        self.mic.is_some()
    }

    /// Opens the microphone, unless it is.
    pub fn open_mic(&mut self) -> bool {
        if self.mic.is_some() {
            return true;
        }
        let spec = InputSpec {
            channels: 2,
            echo_cancel: true,
            notify_frames: PACKET as u32,
            ..InputSpec::mono(MIC_RATE, 2000, "Agent")
        };
        match InputStream::open(&self.client, spec) {
            Ok(m) => {
                self.mic = Some(m);
                true
            }
            Err(e) => {
                println!("cannot open the microphone: {:?}", e);
                false
            }
        }
    }

    /// Closes the microphone.
    pub fn close_mic(&mut self) {
        if let Some(m) = self.mic.take() {
            let _ = self.client.close(m.id);
        }
        self.mic_meter.reset();
    }

    /// Everything the microphone recorded since the last call, and how loud
    /// the echo left in it may be.
    pub fn read_mic(&mut self) -> (&[i16], &[i16]) {
        self.sound.clear();
        self.echo.clear();
        while let Some(frames) = self.mic.as_ref().map(|mic| mic.read(&mut self.scratch)).filter(|&n| n > 0) {
            for &[sound, echo] in self.scratch.as_chunks().0.iter().take(frames) {
                self.sound.push(sound);
                self.echo.push(echo);
            }
        }
        (&self.sound, &self.echo)
    }

    /// Takes a packet of the microphone's for the level the interface shows.
    pub fn meter(&mut self, packet: &Packet) {
        self.mic_meter.process(if packet.speaking { &packet.sound } else { &[0; PACKET] });
    }

    /// How loud whoever speaks into the microphone is (0..=1).
    pub fn mic_level(&self) -> f32 {
        self.mic_meter.normalized()
    }

    /// Opens the voice's stream, unless it is. Once the output has started
    /// for it, the audio service knows when what it plays will be heard: it
    /// is opened before the voice has anything to say.
    pub fn open_speaker(&mut self) -> bool {
        if self.speaker.is_some() {
            return true;
        }
        let spec = StreamSpec {
            rate: VOICE_RATE,
            channels: 1,
            buffer_frames: STREAM_FRAMES,
            notify_frames: VOICE_RATE / 10,
            name: "Agent".into(),
            paused: self.held,
            volume: 1.0,
        };
        match OutputStream::open(&self.client, spec) {
            Ok(s) => {
                self.recent_end = s.written();
                self.recent_most = (s.ring().capacity() + RECENT_PLAYING) as usize;
                self.speaker = Some(s);
                true
            }
            Err(e) => {
                println!("cannot open the speaker: {:?}", e);
                false
            }
        }
    }

    /// Makes other sound play quieter (music under a conversation), or not.
    pub fn duck_others(&self, on: bool) {
        if !matches!(self.client.set_ducking(on), Ok(Ok(()))) {
            println!("the audio service does not duck the other sound");
        }
    }

    /// Closes the voice stream (when the conversation ends).
    pub fn close_speaker(&mut self) {
        self.queue.clear();
        self.gathering_since = None;
        self.complete = true;
        self.ended = false;
        self.held = false;
        if let Some(s) = self.speaker.take() {
            let _ = self.client.close(s.id);
        }
        self.recent.clear();
    }

    /// Plays voice samples (queued behind what is already playing).
    pub fn speak(&mut self, pcm: &[i16]) {
        if !self.open_speaker() {
            return;
        }
        if self.gathering_since.is_none() && !self.speaking() {
            // A new answer, or the voice ran dry: gather some first (more
            // from now on in the second case).
            if self.complete {
                self.ran_dry = false;
            } else {
                self.ran_dry = true;
                if self.prebuffer_ms < PREBUFFER_MAX_MS {
                    self.prebuffer_ms = (self.prebuffer_ms + PREBUFFER_STEP_MS).min(PREBUFFER_MAX_MS);
                    println!("the voice ran dry mid-answer; gathering {} ms before playing now", self.prebuffer_ms);
                }
            }
            self.gathering_since = Some(runtime::time::now_ns());
            self.complete = false;
        }
        self.queue.extend(pcm.iter().copied());
        self.pump();
    }

    /// All of the current answer has arrived: play what is gathered.
    pub fn answer_complete(&mut self) {
        if !self.complete && !self.ran_dry {
            self.prebuffer_ms = self.prebuffer_ms.saturating_sub(PREBUFFER_RELAX_MS).max(PREBUFFER_MIN_MS);
        }
        self.complete = true;
        self.pump();
    }

    /// Moves queued voice into the stream as space allows.
    pub fn pump(&mut self) {
        let Some(s) = self.speaker.as_ref().filter(|_| !self.held) else { return };
        if let Some(since) = self.gathering_since {
            let frames = (self.prebuffer_ms * (VOICE_RATE / 1000)) as usize;
            let wait_ns = (self.prebuffer_ms + PREBUFFER_GRACE_MS) as u64 * 1_000_000;
            let enough =
                self.queue.len() >= frames || self.complete || runtime::time::now_ns().saturating_sub(since) >= wait_ns;
            if !enough {
                return;
            }
            self.gathering_since = None;
        }
        // Signalled again when space frees up (while voice is queued).
        let _ = s.event().clear();
        if self.ended && !self.queue.is_empty() {
            s.ring().set_producer_flags(0);
            self.ended = false;
        }
        while !self.queue.is_empty() {
            let free = s.free() as usize;
            if free == 0 {
                break;
            }
            let n = free.min(self.queue.len()).min(self.scratch.len());
            for (dst, src) in self.scratch[..n].iter_mut().zip(self.queue.drain(..n)) {
                *dst = src;
            }
            let written = s.write(&self.scratch[..n]);
            for &x in &self.scratch[..written] {
                if self.recent.len() >= self.recent_most {
                    self.recent.pop_front();
                }
                self.recent.push_back(x);
            }
            self.recent_end += written as u64;
            if written < n {
                // Put back what did not fit (rare: the ring filled up).
                for &x in self.scratch[written..n].iter().rev() {
                    self.queue.push_front(x);
                }
                break;
            }
        }
        if self.complete && self.queue.is_empty() && !self.ended {
            s.ring().set_producer_flags(ring::flags::END);
            self.ended = true;
        }
    }

    /// Has the voice wait: it falls silent at once.
    pub fn hold(&mut self) {
        self.held = true;
        if let Some(s) = &self.speaker {
            let _ = self.client.set_paused(s.id, true);
        }
    }

    /// Has the voice go on where it was held, or a little before.
    pub fn go_on(&mut self) {
        if !self.held {
            return;
        }
        self.held = false;
        if let Some(s) = &self.speaker {
            let unplayed = s.written().saturating_sub(s.played_now()) as usize;
            // (With nothing left in the stream it was held between answers.)
            if let Some(played) = self.recent.len().checked_sub(unplayed).filter(|_| unplayed > 0) {
                // What it says again goes before what was not heard yet, and
                // that before what is not in the stream.
                let recent = self.recent.make_contiguous();
                let from = gap::last(&recent[..played], VOICE_RATE);
                for &x in recent[from..].iter().rev() {
                    self.queue.push_front(x);
                }
                self.recent.truncate(from);
                let _ = self.client.flush(s.id);
                self.recent_end = s.written();
            }
            let _ = self.client.set_paused(s.id, false);
        }
        self.pump();
    }

    /// Stops talking at once (the user interrupted).
    pub fn stop_speaking(&mut self) {
        self.queue.clear();
        self.gathering_since = None;
        self.complete = true;
        if let Some(s) = &self.speaker {
            let _ = self.client.flush(s.id);
            if self.held {
                let _ = self.client.set_paused(s.id, false);
            }
            self.recent_end = s.written();
            s.ring().set_producer_flags(ring::flags::END);
            self.ended = true;
        }
        self.held = false;
        self.recent.clear();
    }

    /// How much of the voice given has not played yet (frames).
    pub fn unplayed(&self) -> usize {
        let stream = self.speaker.as_ref().map_or(0, |s| s.written().saturating_sub(s.played_now()));
        self.queue.len() + stream as usize
    }

    /// Voice is queued or still playing.
    pub fn speaking(&self) -> bool {
        match &self.speaker {
            Some(s) => !self.queue.is_empty() || s.played_now() + (VOICE_RATE as u64 / 50) < s.written(),
            None => false,
        }
    }

    /// The level (dBFS) of the voice audible right now, over the
    /// [`AUDIBLE`] frames before the stream's played position; `None` when
    /// none plays (once the voice is over, or while it waits, its last
    /// samples are not playing on).
    fn audible_db(&self) -> Option<f32> {
        let s = self.speaker.as_ref()?;
        if self.held || !self.speaking() {
            return None;
        }
        let played = s.played_now();
        let start = self.recent_end.saturating_sub(self.recent.len() as u64);
        if played < start + AUDIBLE as u64 || played > self.recent_end {
            return None;
        }
        let from = (played - AUDIBLE as u64 - start) as usize;
        let mut buf = [0i16; AUDIBLE];
        for (dst, &src) in buf.iter_mut().zip(self.recent.range(from..from + AUDIBLE)) {
            *dst = src;
        }
        Some(level::rms_dbfs(&buf))
    }

    /// Loudness of the voice audible right now (0..=1), over 25 ms.
    pub fn output_level(&self) -> f32 {
        self.audible_db().map_or(0.0, |db| level::normalize(db, QUIET_DB, LOUD_DB))
    }

    /// What to wait on: the microphone's event, and the speaker's while
    /// voice is queued.
    pub fn wait_handles(&self) -> Vec<(RawHandle, u32)> {
        let mut v = Vec::new();
        if let Some(m) = &self.mic {
            v.push((m.event().raw(), signals::SIGNALED));
        }
        let nothing_to_write = self.queue.is_empty() || self.gathering_since.is_some() || self.held;
        if let (Some(s), false) = (&self.speaker, nothing_to_write) {
            v.push((s.event().raw(), signals::SIGNALED));
        }
        v
    }
}
