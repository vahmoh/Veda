// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Telling someone who speaks from every other sound the microphone hears:
//! the computer's own first of all.
//!
//! What the computer plays, the agent's voice with it, comes back into the
//! microphone. The audio service takes that echo out (`audio::aec`), but no
//! canceller takes out all of it, and what is left of a voice is still speech
//! to a detector and to a recogniser: the agent would take itself for the
//! user, stop in the middle of a sentence and answer words nobody said.
//!
//! So the audio service says with the sound how loud the echo left in it may
//! be, moment by moment. [`EchoGate`] hears someone speak where a voice
//! detector does and the sound is clearly louder than what there is without
//! them: that echo, or, while the computer plays nothing, the room
//! ([`MARGIN_DB`] and [`ROOM_DB`], on average over a fifth of a second). The
//! echo is not, however loud the computer plays, nor is the hiss of a
//! microphone turned up; someone talking over them is.
//!
//! Two kinds of sound pass for someone all the same, which only the words
//! show, or their absence. Whoever listens tells the gate:
//!
//! * **A moment of echo** ([`EchoGate::mistaken`]): a sound card lost a piece
//!   of sound, or the computer was moved. The gate is harder to convince for
//!   a while.
//! * **A sound that goes on without words** ([`EchoGate::wordless`]): music, a
//!   television, heard at a stretch or, as it has pauses, a piece at a time.
//!   While it goes on, only a sound that stands out of it is
//!   someone, louder than its usual peaks by [`STAND_OUT_DB`]; so a television
//!   does not keep the recogniser busy, and someone calling over it is heard.
//!   They have paused once the sound is back at its usual level: the detector
//!   hears music as speech all the time. It has stopped once it has been far
//!   below that level for longer than the pause between two songs, not when
//!   the detector hears nothing like speech for a while, which a quiet passage
//!   does.
//!
//! The gate also keeps the sound of the moment before someone speaks
//! ([`EchoGate::before`]): being sure of it takes a while, and the first word
//! is not to be cut.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use audio::level::rms_dbfs;
use audio::vad::Vad;

/// The microphone's rate, and its packets of 20 ms.
pub const RATE: u32 = 16_000;
pub const PACKET: usize = (RATE / 50) as usize;
pub const PACKET_MS: u32 = 20;
/// Someone speaks once so many of the last `SPAN` packets are more likely
/// speech than this, as the detector has it: a word takes longer, a knock or
/// a cough does not ...
const SPAN: usize = 10;
const ENOUGH: usize = 7;
const LIKELY: f32 = 0.3;
/// ... and all of them are, on average, this much louder than the echo that
/// may be left (dB), or than this much above the room's noise ...
const MARGIN_DB: f32 = 3.0;
const ROOM_DB: f32 = 3.0;
/// ... where one packet counts for this much at the least and the most.
const LEAST_DB: f32 = -6.0;
const MOST_DB: f32 = 15.0;
/// The room before anything of it was heard (dBFS): digital silence.
const LEAST_ROOM_DB: f32 = -100.0;
/// Who speaks goes on while a single packet passes for them, though it is
/// this much quieter (dB) ...
const GOES_ON_DB: f32 = 2.0;
/// ... and has paused once none did for so many packets (300 ms).
const PAUSE: u32 = 15;
/// It is still once so many packets were no louder than the echo or the room
/// (100 ms).
const STILL: u32 = 5;
/// Sound kept from before someone speaks (samples).
const BEFORE: usize = RATE as usize * 6 / 10;
/// After each mistake the margin is this much wider (dB), up to three times,
/// and as much narrower again after this many packets (half a minute).
const WARY_DB: f32 = 3.0;
const WARY_PACKETS: u32 = 30_000 / PACKET_MS;
/// Two sounds without words are one that goes on where so many packets lie
/// between them (half a minute), and no words.
const APART: u32 = 30_000 / PACKET_MS;
/// The levels kept to judge a sound without words by: ten seconds' (music
/// builds up).
const LEVELS: usize = 500;
/// Over such a sound, someone is this much louder than its usual peaks ...
const STAND_OUT_DB: f32 = 10.0;
/// ... the loudest tenth of the levels kept ...
const PEAKS: f32 = 0.9;
/// ... at some moment of the last tenth of a second.
const RECENT: usize = 5;
/// It has stopped once it has been this much quieter than its usual level for
/// this many packets (five seconds): longer than the pause between two songs.
const GONE_DB: f32 = 15.0;
const GONE_PACKETS: u32 = 5_000 / PACKET_MS;
/// Someone speaking over it is this much louder than its usual level, and is
/// taken to go on for this many packets after the last that was: the quiet
/// between two syllables.
const OVER_DB: f32 = 6.0;
const OVER_HOLD: u32 = 10;

/// A packet of what the microphone hears.
#[derive(Debug, Clone, PartialEq)]
pub struct Packet {
    pub sound: Vec<i16>,
    /// Someone speaks, for certain: whoever does not listen yet begins to.
    pub begins: bool,
    /// Who spoke goes on: they do not pause.
    pub speaking: bool,
    /// Nothing is to be heard but what there is without them, as after their
    /// last word, before it is certain that they pause.
    pub still: bool,
    /// How much louder it has been than what there is without them (dB).
    pub over_db: f32,
}

/// The level below which `share` of `levels` lie (`None` for none).
fn quantile(levels: impl Iterator<Item = f32>, share: f32) -> Option<f32> {
    let mut sorted: Vec<f32> = levels.collect();
    sorted.sort_by(f32::total_cmp);
    let i = ((sorted.len() as f32 * share) as usize).min(sorted.len().checked_sub(1)?);
    Some(sorted[i])
}

/// A sound going on that held no words: music, a television.
#[derive(Debug, Clone, PartialEq)]
struct Background {
    /// Its usual level (dBFS): the median of the sound when it was found.
    usual_db: f32,
    /// Packets since it was last heard near that level.
    quiet: u32,
    /// Packets for which someone speaking over it is taken to go on.
    over: u32,
}

impl Background {
    /// Takes the newest level (dBFS): whether the sound goes on.
    fn goes_on(&mut self, level_db: f32) -> bool {
        self.quiet = if level_db >= self.usual_db - GONE_DB { 0 } else { self.quiet + 1 };
        self.quiet <= GONE_PACKETS
    }

    /// Whether someone speaks over it, as the newest of `levels` and the usual
    /// one among them have it. What someone says does not move that while it
    /// is shorter than half of the time kept; said for longer, it is the
    /// usual level itself, and the pause after it is told all the same.
    fn spoken_over(&mut self, levels: &VecDeque<f32>) -> bool {
        let usual = quantile(levels.iter().copied(), 0.5).unwrap_or(f32::NEG_INFINITY);
        let newest = levels.back().copied().unwrap_or(f32::NEG_INFINITY);
        self.over = if newest > usual + OVER_DB { OVER_HOLD } else { self.over.saturating_sub(1) };
        self.over > 0
    }
}

/// Whether the newest of `levels` stand out of the others: someone calling
/// over music does, its own loud moments do not (once maybe, as it grows much
/// louder than it has been: a quiet start).
fn stands_out(levels: &VecDeque<f32>) -> bool {
    let peaks = quantile(levels.iter().copied(), PEAKS).unwrap_or(f32::NEG_INFINITY);
    let newest = levels.iter().rev().take(RECENT).copied().fold(f32::NEG_INFINITY, f32::max);
    newest > peaks + STAND_OUT_DB
}

/// Tells someone who speaks from every other sound (see the module's
/// documentation).
pub struct EchoGate {
    vad: Vad,
    /// The sound of packets that are not whole yet, and how loud the echo
    /// left in it may be.
    sound: VecDeque<i16>,
    echo: VecDeque<i16>,
    /// How much louder than what there is without anyone the last packets
    /// were (dB), and whether the detector took them for speech: a ring.
    last: [(f32, bool); SPAN],
    at: usize,
    /// Packets since one passed for someone who speaks, and since one was
    /// louder than what there is without them.
    quiet: u32,
    still: u32,
    /// The room's noise (dBFS).
    room_db: f32,
    margin_db: f32,
    /// Packets until the margin is narrower again.
    wary: u32,
    /// For how long the gate has heard the room (ms).
    heard_ms: u32,
    /// The levels of the last packets (dBFS), the newest last.
    levels: VecDeque<f32>,
    background: Option<Background>,
    /// For how long sound without a word was listened to of late (ms), and
    /// the packets since.
    wordless_ms: u32,
    since: u32,
    /// The sound of the last moment.
    before: VecDeque<i16>,
}

impl Default for EchoGate {
    fn default() -> EchoGate {
        EchoGate {
            vad: Vad::new(RATE),
            sound: VecDeque::new(),
            echo: VecDeque::new(),
            last: [(LEAST_DB, false); SPAN],
            at: 0,
            quiet: PAUSE,
            still: 0,
            room_db: LEAST_ROOM_DB,
            margin_db: MARGIN_DB,
            wary: 0,
            heard_ms: 0,
            levels: VecDeque::with_capacity(LEVELS),
            background: None,
            wordless_ms: 0,
            since: 0,
            before: VecDeque::with_capacity(BEFORE + PACKET),
        }
    }
}

impl EchoGate {
    /// Takes what the microphone recorded, without the echo that could be
    /// taken out, and how loud the echo left in it may be (a constant
    /// amplitude; zero while the computer plays nothing).
    pub fn hear(&mut self, sound: &[i16], echo: &[i16]) {
        self.sound.extend(sound);
        self.echo.extend(echo);
    }

    /// The next packet of it, once it is whole.
    pub fn packet(&mut self) -> Option<Packet> {
        if self.sound.len() < PACKET {
            return None;
        }
        let sound: Vec<i16> = self.sound.drain(..PACKET).collect();
        let echo: Vec<i16> = self.echo.drain(..PACKET.min(self.echo.len())).collect();
        let level_db = rms_dbfs(&sound);
        self.vad.process(&sound);
        self.heard_ms = self.heard_ms.saturating_add(PACKET_MS);
        self.since = self.since.saturating_add(1);
        self.calm();

        // How loud it would be without anyone. The detector takes a sentence
        // without a pause for the room's noise in the end, so while someone
        // speaks the room is no louder than it was.
        let noise_db = self.vad.noise_db();
        self.room_db = if self.quiet < PAUSE { self.room_db.min(noise_db) } else { noise_db };
        let plays = echo.iter().any(|&e| e != 0);
        let nobody_db = if plays { rms_dbfs(&echo) } else { self.room_db + ROOM_DB };

        let (louder_db, likely) = (level_db - nobody_db, self.vad.probability() > LIKELY);
        let theirs = likely && louder_db > self.margin_db - GOES_ON_DB;
        self.quiet = if theirs { 0 } else { self.quiet.saturating_add(1) };
        self.still = if louder_db > 0.0 { 0 } else { self.still.saturating_add(1) };
        self.last[self.at] = (louder_db.clamp(LEAST_DB, MOST_DB), likely);
        self.at = (self.at + 1) % SPAN;
        let over_db = self.last.iter().map(|&(db, _)| db).sum::<f32>() / SPAN as f32;
        let enough = self.last.iter().filter(|&&(_, likely)| likely).count() >= ENOUGH;

        // A sound without words.
        if self.levels.len() == LEVELS {
            self.levels.pop_front();
        }
        self.levels.push_back(level_db);
        if self.background.as_mut().is_some_and(|b| !b.goes_on(level_db)) {
            self.background = None;
        }
        let (stands_out, over) = match &mut self.background {
            Some(b) => (stands_out(&self.levels), b.spoken_over(&self.levels)),
            None => (true, true),
        };

        Some(Packet {
            sound,
            begins: enough && over_db > self.margin_db && stands_out,
            speaking: self.quiet < PAUSE && over,
            still: self.still >= STILL,
            over_db,
        })
    }

    /// For how long the gate has heard the room (ms): a fan sounds like
    /// speech to a detector that has not heard it for a while.
    pub fn heard_ms(&self) -> u32 {
        self.heard_ms
    }

    /// Keeps the sound of a packet that nobody listens to yet: someone may be
    /// beginning to speak.
    pub fn keep(&mut self, packet: &Packet) {
        self.before.extend(&packet.sound);
        let excess = self.before.len().saturating_sub(BEFORE);
        self.before.drain(..excess);
    }

    /// The sound of the last moment that was kept, for whoever listens from
    /// now on.
    pub fn before(&mut self) -> Vec<i16> {
        self.before.drain(..).collect()
    }

    /// Whoever was taken for someone speaking says words.
    pub fn worded(&mut self) {
        self.wordless_ms = 0;
    }

    /// What was taken for someone speaking was an echo or a noise, and is
    /// over: that takes more for a while. It was listened to for `ms` without
    /// a word.
    pub fn mistaken(&mut self, ms: u32) {
        self.margin_db = (self.margin_db + WARY_DB).min(MARGIN_DB + 3.0 * WARY_DB);
        self.wary = WARY_PACKETS;
        self.last = [(LEAST_DB, false); SPAN];
        self.quiet = PAUSE;
        self.wordless_ms = ms + if self.since < APART { self.wordless_ms } else { 0 };
        self.since = 0;
    }

    /// What is taken for someone speaking has gone on for `ms` without a word.
    /// With what was listened to in vain shortly before, is that more than
    /// `most`? Then it is nobody, and until it stops only what stands out of
    /// it is someone.
    pub fn wordless(&mut self, ms: u32, most: u32) -> bool {
        let before = if self.background.is_none() && self.since < APART { self.wordless_ms } else { 0 };
        if before + ms <= most {
            return false;
        }
        self.wordless_ms = 0;
        if self.background.is_none() {
            // (The quiet before it, and between its pieces, is none of it.)
            let room_db = self.room_db + ROOM_DB;
            self.levels.retain(|&db| db > room_db);
            self.background =
                quantile(self.levels.iter().copied(), 0.5).map(|usual_db| Background { usual_db, quiet: 0, over: 0 });
        }
        true
    }

    /// Whether such a sound goes on.
    pub fn over_background(&self) -> bool {
        self.background.is_some()
    }

    fn calm(&mut self) {
        if self.wary > 0 {
            self.wary -= 1;
            if self.wary == 0 && self.margin_db > MARGIN_DB {
                self.margin_db -= WARY_DB;
                self.wary = WARY_PACKETS;
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/agent/gate/tests.rs"]
mod tests;
