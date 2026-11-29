// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Keeping the agent from hearing itself.
//!
//! The microphone is echo-cancelled in the audio service, but no canceller
//! removes everything: loudspeakers and microphones a hand apart (a
//! laptop), a hypervisor's long audio path, the first second before the
//! canceller has learnt the room. What is left of the agent's own voice is
//! still speech to the recogniser, which then hears "the user" start
//! talking: the agent stops mid-sentence and answers words nobody said.
//!
//! [`EchoGate`] decides, for every 20 ms of microphone audio while the
//! agent's voice is audible (and for its echo's length after), whether it
//! is sent or replaced with silence. It is sent only when it is clearly
//! louder than the echo could be — the user talking over the agent — which
//! is how a person barges in anyway. The echo expected is that of
//! everything playing (the voice, and music under it, say). Music on its
//! own goes through: it holds none of the agent's words, and holding it
//! back would make talking to the agent over it hard.
//!
//! The echo's loudness is learnt while sound plays: how much louder or
//! quieter the microphone is than what is playing, at the loudest, slowly
//! forgotten. An echo is not steady: a laptop that cancels it in its own
//! audio path lets a burst through at the start of each sentence, before
//! it adapts, and is nearly silent in between — so the loudest echo heard
//! is remembered across sentences, not for a moment. Before anything is
//! learnt the gate assumes the echo may be a little louder than the sound
//! itself (a microphone's gain can be high).
//! It is learnt twice: in the echo-cancelled microphone (what the
//! recogniser hears) and in the microphone as recorded. Opening takes both:
//! the cancelled microphone clearly above its echo, and the recorded one
//! above its own. A canceller that loses track of the echo for a moment
//! makes the first louder but not the second; only someone talking adds
//! sound to the room.
//!
//! Only echo teaches the gate. While the recorded microphone is louder than
//! its echo can be, nothing is learnt until that ends: a burst shorter than
//! speech was echo after all, anything longer someone talking — whom the
//! canceller may hold back for a moment (it suppresses what starts while
//! the agent talks), so that the cancelled microphone does not show it yet.
//! Learning that as echo would set the echo expected above the voice,
//! which then could never open the gate.
//!
//! Nor does an echo come before its sound. Someone still talking as the
//! agent's voice starts — a recogniser takes a pause in a sentence for its
//! end, and the answer comes over the rest — is not its echo, but would
//! pass for a loud one: the echo's loudness may not be known yet, and the
//! voice's first packets are soft. So whoever was talking when the sound
//! began is taken to go on until the recorded microphone has been quiet for
//! a while, and nothing is learnt meanwhile; for a few seconds at most, as
//! an echo or a noisy room keeps the microphone from going quiet. And
//! nothing is learnt as louder than an echo is ever taken to be.
//!
//! Until the echo's loudness is known (the first seconds of sound after the
//! agent starts), loudness cannot tell an echo from someone talking as
//! loudly as the voice; and learning their voice as the echo would leave
//! the gate deaf to them. What tells them apart is that an echo follows its
//! sound: at its delay, the microphone is as loud as the echo whenever the
//! sound is loud, and never much quieter. Someone talking pauses between
//! words whatever plays. So for every delay an echo may have, the gate
//! keeps the quietest the microphones have been after loud sound; the delay
//! at which that is loudest says how loud an echo can be at its quietest,
//! and it does not get much louder than that. Until this has shown:
//!
//! - a quiet microphone teaches at once, as ever;
//! - a short sound followed by quiet was a burst of echo, and is learnt;
//! - sound that goes on is learnt once it has shown to follow the voice,
//!   and dropped if it was far louder than an echo can be here, or stopped
//!   while the voice went on: that was someone talking, and the echo is
//!   taken to be no louder than it can be, so that they are heard.
//!
//! A hole in what the microphone recorded (nothing at all) says nothing
//! about the room. The gate holds meanwhile as before, assuming a loud
//! echo.
//!
//! Levels are in dBFS, computed by the caller.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;

/// Packets of 20 ms.
const PACKET_MS: u32 = 20;
/// How long the sound played is taken to echo: playback and capture
/// latencies plus the room (a hypervisor adds hundreds of milliseconds).
const ECHO_SPAN: usize = (900 / PACKET_MS) as usize;
/// How fast the loudest echo heard is forgotten, per packet of sound
/// playing (a quarter of a dB a second).
const FORGET_DB: f32 = PACKET_MS as f32 / 4000.0;
/// The echo's loudness is trusted once it has been heard this long.
const WARM_UP_PACKETS: u32 = 1000 / PACKET_MS;
/// Below this nothing counts as playing (or the voice as audible).
const PLAYING_FLOOR_DB: f32 = -60.0;
/// The echo-cancelled microphone must be this much louder than its
/// expected echo ...
const MARGIN_DB: f32 = 6.0;
/// ... the recorded microphone this much louder than its own ...
const RAW_MARGIN_DB: f32 = 2.0;
/// ... for this many packets in a row (speech, not a click) ...
const OPEN_PACKETS: u32 = 5;
/// ... and louder than this at all.
const SPEECH_FLOOR_DB: f32 = -50.0;
/// Once open, the gate stays open this long after the speech was last
/// loud enough.
const HANGOVER_PACKETS: u32 = 600 / PACKET_MS;
/// Someone talking when the sound begins is taken to go on until the
/// recorded microphone has been quiet for `HANGOVER_PACKETS`, and this long
/// at most.
const TALKING_ON_PACKETS: u32 = 3000 / PACKET_MS;
/// The echo is assumed this much louder than what plays until learnt ...
const UNKNOWN_COUPLING_DB: f32 = 6.0;
/// ... and never taken (or learnt) to be louder than this (any louder, and
/// nothing the user says could be told from it).
const MAX_COUPLING_DB: f32 = 12.0;
/// Until the echo's loudness is known, sound in the recorded microphone may
/// be echo or someone talking. A burst of echo is shorter than this ...
const SOUND_PACKETS: u32 = 400 / PACKET_MS;
/// ... and over once the microphone has been quiet this long.
const LULL_PACKETS: u32 = 200 / PACKET_MS;
/// What a delay's echo is like may show once this many packets of loud
/// sound have had that delay to echo, and is taken as it is after three
/// times as many ...
const DELAY_PACKETS: u32 = 500 / PACKET_MS;
/// ... loud being within this of the loudest playing.
const LOUD_DB: f32 = 10.0;
/// An echo at a delay is taken to be at least as loud as the microphone was
/// there in all but one packet in this many (the start of a sound, or one
/// cut short, says nothing) ...
const ODD_PACKETS: u32 = 12;
/// ... so this many of the lowest levels are kept for each delay, and no
/// more packets taken than they can tell of.
const LOWS: usize = 8;
/// An echo is taken to get this much louder than at its quietest.
const SPREAD_DB: f32 = 6.0;
/// A microphone this quiet holds nothing at all: a hole in what was
/// recorded, which says nothing about the room.
const HOLE_DB: f32 = -85.0;
/// Audio kept from before the gate opens, so the user's first words are
/// not lost.
pub const PREROLL_PACKETS: usize = (300 / PACKET_MS) as usize;

/// What the gate did with one packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing plays: send the microphone.
    Pass,
    /// Echo (or too little to tell): send silence.
    Hold,
    /// The user talks over the agent: send what was held back from just
    /// before (the pre-roll), then the microphone.
    Open,
    /// Still open (the user is talking): send the microphone.
    Through,
}

/// How loud an echo is relative to what plays (dB): the loudest learnt,
/// slowly forgotten.
#[derive(Debug, Clone)]
struct Coupling {
    peak: f32,
    heard: u32,
    /// What it is taken to be until a second of it has been heard.
    guess: f32,
}

impl Coupling {
    fn new() -> Coupling {
        Coupling { peak: -80.0, heard: 0, guess: UNKNOWN_COUPLING_DB }
    }

    fn learn(&mut self, db: f32) {
        self.peak = db.min(MAX_COUPLING_DB).max(self.peak - FORGET_DB);
        self.heard = self.heard.saturating_add(1);
    }

    /// Learns sound that lasted `packets` and was `db` at its loudest.
    fn learn_sound(&mut self, db: f32, packets: u32) {
        self.learn(db);
        self.heard = self.heard.saturating_add(packets.saturating_sub(1));
    }

    /// A second of it has been heard.
    fn known(&self) -> bool {
        self.heard >= WARM_UP_PACKETS
    }

    /// Not known yet, however much was heard: the sound that tells is still
    /// to be learnt.
    fn wait(&mut self) {
        self.heard = self.heard.min(WARM_UP_PACKETS - 1);
    }

    /// The loudest heard, or the guess until a second of it has been heard.
    fn estimate(&self) -> f32 {
        if !self.known() {
            return self.guess.max(self.peak);
        }
        self.peak.max(-80.0)
    }
}

/// One delay an echo may have: the lowest the cancelled and the recorded
/// microphone have been relative to loud sound that played that long
/// before (lowest first), and how many packets of such sound there were.
#[derive(Debug, Clone, Copy)]
struct Delay {
    mic: [f32; LOWS],
    raw: [f32; LOWS],
    heard: u32,
}

impl Delay {
    fn new() -> Delay {
        Delay { mic: [f32::INFINITY; LOWS], raw: [f32::INFINITY; LOWS], heard: 0 }
    }

    /// Takes the microphones' levels relative to loud sound that played
    /// this long before, while more can tell.
    fn hear(&mut self, mic: f32, raw: f32) {
        if self.heard == ODD_PACKETS * LOWS as u32 {
            return;
        }
        for (lows, db) in [(&mut self.mic, mic), (&mut self.raw, raw)] {
            if let Some(at) = lows.iter().position(|&low| db < low) {
                lows.copy_within(at..LOWS - 1, at + 1);
                lows[at] = db;
            }
        }
        self.heard += 1;
    }

    /// How loud an echo at this delay can be at its quietest: what the
    /// microphones were above for all but the odd packet.
    fn floor(&self) -> (f32, f32) {
        let at = ((self.heard / ODD_PACKETS) as usize).min(LOWS - 1);
        (self.mic[at], self.raw[at])
    }

    /// The quietest the recorded microphone has been.
    fn least(&self) -> f32 {
        self.raw[0]
    }
}

/// Sound in the microphone that may be echo or someone talking: its loudest
/// in the cancelled and in the recorded microphone (dBFS), and how many
/// packets of it there were.
#[derive(Debug, Clone, Copy)]
struct Sound {
    mic: f32,
    raw: f32,
    packets: u32,
}

impl Sound {
    const NONE: Sound = Sound { mic: f32::NEG_INFINITY, raw: f32::NEG_INFINITY, packets: 0 };

    fn add(&mut self, other: Sound) {
        self.mic = self.mic.max(other.mic);
        self.raw = self.raw.max(other.raw);
        self.packets += other.packets;
    }
}

/// What the gate goes by until it knows how loud the echo is.
#[derive(Debug, Clone)]
struct Doubt {
    /// Every delay an echo may have, in packets.
    delays: Vec<Delay>,
    /// The loudest that played (dBFS).
    played: f32,
    /// The sound going on, and for how many packets the microphone has been
    /// quiet since.
    run: Sound,
    lull: u32,
    /// Sound that went on for longer than a burst of echo does.
    lasting: Sound,
    /// The loudest sound there was, whoever made it.
    loudest: Sound,
}

impl Doubt {
    fn new() -> Doubt {
        Doubt {
            delays: alloc::vec![Delay::new(); ECHO_SPAN],
            played: f32::NEG_INFINITY,
            run: Sound::NONE,
            lull: 0,
            lasting: Sound::NONE,
            loudest: Sound::NONE,
        }
    }

    /// The sound going on is over: a burst if it was short (returned, to be
    /// learnt as echo), kept for later otherwise.
    fn end_sound(&mut self) -> Option<Sound> {
        let run = core::mem::replace(&mut self.run, Sound::NONE);
        if run.packets >= SOUND_PACKETS {
            self.lasting.add(run);
            return None;
        }
        (run.packets > 0).then_some(run)
    }

    /// Sound is still to be told from echo.
    fn waiting(&self) -> bool {
        self.run.packets > 0 || self.lasting.packets > 0
    }
}

#[derive(Debug, Clone)]
pub struct EchoGate {
    /// The level of the agent's voice and of everything playing, packet by
    /// packet, over the echo span.
    voice: VecDeque<f32>,
    playing: VecDeque<f32>,
    /// The echo in the cancelled microphone and in the recorded one.
    coupling: Coupling,
    raw_coupling: Coupling,
    /// What tells echo from someone talking until its loudness is known.
    doubt: Option<Box<Doubt>>,
    /// The current run of packets in which the recorded microphone is
    /// louder than its echo can be, as the levels of the cancelled
    /// microphone, of the recorded one and of the loudest playing — the
    /// first `OPEN_PACKETS` of them: echo after all if the run ends sooner.
    burst: Vec<(f32, f32, f32)>,
    /// Packets in a row that sound like the user.
    talking: u32,
    hangover: u32,
    open: bool,
    /// Packets for which whoever was talking before the sound began is
    /// taken to be talking still (nothing is learnt meanwhile), and how
    /// many more that can last.
    talking_on: u32,
    talking_on_limit: u32,
    /// The cancelled echo expected for the last packet (dBFS).
    expected_db: f32,
    /// Packets held back (silenced) and openings, for the log.
    pub held: u64,
    pub openings: u64,
}

impl Default for EchoGate {
    fn default() -> EchoGate {
        EchoGate::new()
    }
}

impl EchoGate {
    pub fn new() -> EchoGate {
        EchoGate {
            voice: VecDeque::with_capacity(ECHO_SPAN),
            playing: VecDeque::with_capacity(ECHO_SPAN),
            coupling: Coupling::new(),
            raw_coupling: Coupling::new(),
            doubt: Some(Box::new(Doubt::new())),
            burst: Vec::with_capacity(OPEN_PACKETS as usize),
            talking: 0,
            hangover: 0,
            open: false,
            talking_on: 0,
            talking_on_limit: TALKING_ON_PACKETS,
            expected_db: -100.0,
            held: 0,
            openings: 0,
        }
    }

    /// How loud the echo is taken to be relative to what plays (dB): in
    /// the cancelled microphone and in the recorded one.
    pub fn coupling_db(&self) -> (f32, f32) {
        (self.coupling.estimate(), self.raw_coupling.estimate())
    }

    /// The loudest echo expected in the cancelled microphone for the last
    /// packet (dBFS).
    pub fn expected_db(&self) -> f32 {
        self.expected_db
    }

    /// The agent's voice may be echoing right now.
    pub fn echoing(&self) -> bool {
        self.voice.iter().any(|&v| v > PLAYING_FLOOR_DB)
    }

    /// Letting the microphone through because the user talks.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Takes the levels of 20 ms of echo-cancelled microphone audio, of the
    /// same 20 ms as recorded (before cancellation; the cancelled level
    /// again if unknown), of everything that was playing at the time and of
    /// the agent's voice in it.
    pub fn packet(&mut self, mic_db: f32, raw_db: f32, playing_db: f32, voice_db: f32) -> Verdict {
        for (window, db) in [(&mut self.voice, voice_db), (&mut self.playing, playing_db)] {
            if window.len() == ECHO_SPAN {
                window.pop_front();
            }
            window.push_back(db);
        }
        let loudest = self.playing.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        // The voice quiet for the whole echo span: none of it can be in the
        // microphone.
        let echoing = self.echoing() && loudest > PLAYING_FLOOR_DB;
        if echoing {
            self.weigh(mic_db, raw_db, loudest);
        }
        let expected = loudest + self.coupling.estimate();
        let expected_raw = loudest + self.raw_coupling.estimate();
        // Someone talking adds sound to the room; a canceller that lost
        // track of the echo does not.
        let loud = raw_db > expected_raw + RAW_MARGIN_DB;
        let speech = mic_db > SPEECH_FLOOR_DB && mic_db > expected + MARGIN_DB && loud;
        if !echoing {
            self.open = false;
            self.burst.clear();
            self.talking = 0;
            self.expected_db = -100.0;
            // Whoever talks now (over music, louder than its echo) may
            // still be talking when the voice starts.
            self.talking_on = if speech { HANGOVER_PACKETS } else { self.talking_on.saturating_sub(1) };
            self.talking_on_limit = TALKING_ON_PACKETS;
            if let Some(doubt) = &mut self.doubt {
                // Sound that was not over may be someone who goes on: not
                // a burst of echo for all the gate knows.
                (doubt.run, doubt.lull) = (Sound::NONE, 0);
            }
            return Verdict::Pass;
        }
        self.expected_db = expected;
        if self.talking_on > 0 {
            // They go on until the room has been quiet for a while (the
            // canceller may hold them back meanwhile): how loud tells
            // nothing while the echo's loudness is unknown.
            self.talking_on_limit = self.talking_on_limit.saturating_sub(1);
            self.talking_on = if self.talking_on_limit == 0 {
                0
            } else if raw_db > SPEECH_FLOOR_DB {
                HANGOVER_PACKETS
            } else {
                self.talking_on - 1
            };
        }
        if self.open {
            if speech || mic_db > expected + MARGIN_DB / 2.0 {
                self.hangover = HANGOVER_PACKETS;
            } else if self.hangover > 0 {
                self.hangover -= 1;
            }
            if self.hangover > 0 {
                return Verdict::Through;
            }
            self.open = false;
        }
        self.talking = if speech { self.talking + 1 } else { 0 };
        if self.talking >= OPEN_PACKETS {
            self.open = true;
            self.hangover = HANGOVER_PACKETS;
            self.openings += 1;
            self.talking = 0;
            self.burst.clear();
            return Verdict::Open;
        }
        if self.talking_on > 0 {
            // Someone who was talking before the sound began: no echo to
            // learn from.
            self.burst.clear();
        } else if loud {
            // Someone talking, or a burst of echo louder than any before:
            // which one shows when it ends.
            if self.burst.len() < OPEN_PACKETS as usize {
                self.burst.push((mic_db, raw_db, loudest));
            }
        } else {
            // Holding: what the microphone hears now is (at most) echo,
            // which teaches the gate how loud the echo gets. So was a burst
            // too short to be speech: the echo can be that loud.
            let burst = core::mem::take(&mut self.burst);
            if burst.len() < OPEN_PACKETS as usize {
                for &(mic, raw, loudest) in &burst {
                    self.learn(mic, raw, loudest);
                }
            }
            self.burst = burst;
            self.burst.clear();
            self.learn(mic_db, raw_db, loudest);
        }
        self.held += 1;
        Verdict::Hold
    }

    /// Learns from a packet that held echo at most: the levels of the
    /// microphones, and of the loudest playing. Until the echo's loudness
    /// is known, sound to speak of may be someone talking no louder than an
    /// echo could be: it is learnt only once it has shown to be echo.
    fn learn(&mut self, mic_db: f32, raw_db: f32, loudest: f32) {
        let Some(doubt) = &mut self.doubt else {
            self.coupling.learn(mic_db - loudest);
            self.raw_coupling.learn(raw_db - loudest);
            return;
        };
        if raw_db > SPEECH_FLOOR_DB {
            doubt.run.add(Sound { mic: mic_db, raw: raw_db, packets: 1 });
            doubt.lull = 0;
            return;
        }
        self.coupling.learn(mic_db - loudest);
        self.raw_coupling.learn(raw_db - loudest);
        doubt.lull += 1;
        if doubt.lull == LULL_PACKETS
            && let Some(burst) = doubt.end_sound()
        {
            // Too short for someone talking: a burst of echo.
            self.coupling.learn_sound(burst.mic - doubt.played, burst.packets);
            self.raw_coupling.learn_sound(burst.raw - doubt.played, burst.packets);
        }
        if doubt.lull >= WARM_UP_PACKETS {
            // An echo lasts as long as its sound: what went on and then
            // stopped was someone talking.
            doubt.lasting = Sound::NONE;
        }
        if doubt.waiting() {
            self.coupling.wait();
            self.raw_coupling.wait();
        } else if self.coupling.known() {
            self.doubt = None;
        }
    }

    /// Until the echo's loudness is known: takes what a packet says about
    /// an echo at each delay, and once that is clear, how loud an echo can
    /// be here and whether the sound that went on was one.
    fn weigh(&mut self, mic_db: f32, raw_db: f32, loudest: f32) {
        let Some(doubt) = &mut self.doubt else { return };
        doubt.played = doubt.played.max(loudest);
        if raw_db > SPEECH_FLOOR_DB {
            doubt.loudest.add(Sound { mic: mic_db, raw: raw_db, packets: 1 });
        }
        if raw_db > HOLE_DB {
            // The newest of what played is the shortest delay.
            for (delay, &played) in doubt.delays.iter_mut().zip(self.playing.iter().rev()) {
                if played > PLAYING_FLOOR_DB && played >= loudest - LOUD_DB {
                    delay.hear(mic_db - played, raw_db - played);
                }
            }
        }
        let heard = doubt.delays.iter().map(|d| d.heard).min().unwrap_or(0);
        if heard < DELAY_PACKETS {
            return;
        }
        // An echo follows its sound at some delay, and is at least as loud
        // there whenever the sound is: the delay at which the microphones
        // were loudest at their quietest says how loud an echo can be
        // (`floor`). At the delay of a real one, the recorded microphone
        // never was much quieter than that (`steady`). Someone talking
        // follows the sound at no delay.
        let none = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        let (mut floor, mut steady) = (none, none);
        for delay in &doubt.delays {
            let (mic, raw) = delay.floor();
            floor = (floor.0.max(mic), floor.1.max(raw));
            if raw - delay.least() <= SPREAD_DB && raw > steady.1 {
                steady = (mic, raw);
            }
        }
        let mut lasting = doubt.lasting;
        if doubt.run.packets >= SOUND_PACKETS {
            lasting.add(doubt.run);
        }
        let far = SPREAD_DB + MARGIN_DB;
        let above = |sound: Sound, (mic, raw): (f32, f32), by: f32| {
            sound.raw - doubt.played > raw + by || sound.mic - doubt.played > mic + by
        };
        // Every delay heard for long enough is taken as it is.
        let all = heard >= 3 * DELAY_PACKETS;
        // Sound far louder than an echo gets is someone talking, who is to
        // be heard: an echo is taken to be no louder than it can be, and
        // nothing is learnt from them.
        let someone = doubt.loudest.packets > 0 && above(doubt.loudest, floor, far);
        // Sound that went on, no louder than a steady echo gets, was one.
        // So was any that was not far louder, if nothing more can tell.
        let echo = lasting.packets > 0 && (!above(lasting, steady, SPREAD_DB) || all && !above(lasting, floor, far));
        if someone || all {
            self.coupling.guess = self.coupling.guess.min(floor.0 + SPREAD_DB);
            self.raw_coupling.guess = self.raw_coupling.guess.min(floor.1 + SPREAD_DB);
        }
        if echo {
            self.coupling.learn_sound(lasting.mic - doubt.played, lasting.packets);
            self.raw_coupling.learn_sound(lasting.raw - doubt.played, lasting.packets);
        }
        if echo || someone {
            (doubt.run, doubt.lasting, doubt.loudest) = (Sound::NONE, Sound::NONE, Sound::NONE);
        }
        if self.coupling.known() {
            self.doubt = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// Sound at -20 dBFS (with dips between syllables); its echo `coupling`
    /// dB louder in the cancelled microphone and `raw` dB louder in the
    /// recorded one, `delay` packets later; and the user's speech level,
    /// packet by packet.
    fn run(
        gate: &mut EchoGate,
        packets: usize,
        delay: usize,
        coupling: impl Fn(usize) -> f32,
        raw: impl Fn(usize) -> f32,
        user: impl Fn(usize) -> f32,
    ) -> Vec<Verdict> {
        run_held_back(gate, packets, delay, coupling, raw, user, |_| 0.0)
    }

    /// The same, with the canceller taking `held_back` dB off the user's
    /// voice, packet by packet.
    fn run_held_back(
        gate: &mut EchoGate,
        packets: usize,
        delay: usize,
        coupling: impl Fn(usize) -> f32,
        raw: impl Fn(usize) -> f32,
        user: impl Fn(usize) -> f32,
        held_back: impl Fn(usize) -> f32,
    ) -> Vec<Verdict> {
        let playing = |i: usize| {
            if i >= packets.saturating_sub(10) {
                -100.0
            } else if i % 9 < 3 {
                -35.0
            } else {
                -20.0
            }
        };
        let power = |db: f32| 10f32.powf(db / 10.0);
        let sum = |a: f32, b: f32| 10.0 * (power(a) + power(b) + 1e-10).log10();
        (0..packets)
            .map(|i| {
                let source = if i >= delay { playing(i - delay) } else { -100.0 };
                let mic = sum(source + coupling(i), user(i) - held_back(i));
                let recorded = sum(source + raw(i), user(i));
                gate.packet(mic, recorded, playing(i), playing(i))
            })
            .collect()
    }

    #[test]
    fn passes_when_nothing_plays() {
        let mut g = EchoGate::new();
        for _ in 0..50 {
            assert_eq!(g.packet(-30.0, -30.0, -100.0, -100.0), Verdict::Pass);
        }
        assert!(!g.echoing());
    }

    #[test]
    fn music_on_its_own_goes_through() {
        let mut g = EchoGate::new();
        for i in 0..200 {
            let music = if i % 9 < 3 { -30.0 } else { -18.0 };
            assert_eq!(g.packet(-35.0, -30.0, music, -100.0), Verdict::Pass);
        }
        assert!(!g.echoing());
    }

    #[test]
    fn the_voice_over_music_expects_the_echo_of_both() {
        // Music louder than the voice: its echo (6 dB under it) is far
        // above the voice's own, and holding on to the voice alone would
        // take it for the user.
        let mut g = EchoGate::new();
        let mut opened = 0;
        for _ in 0..300 {
            if g.packet(-18.0, -18.0, -12.0, -24.0) == Verdict::Open {
                opened += 1;
            }
        }
        assert_eq!(opened, 0);
    }

    #[test]
    fn holds_back_loud_echo_from_the_first_word() {
        // Strong echo (only 3 dB quieter than the sound), late (400 ms): the
        // cautious guess covers the first second, the learnt echo the rest.
        let mut g = EchoGate::new();
        let v = run(&mut g, 300, 20, |_| -3.0, |_| -3.0, |_| -100.0);
        assert!(v[..290].iter().all(|&x| x == Verdict::Hold), "the echo leaked: {v:?}");
        assert_eq!(g.openings, 0);
        // After the sound and its echo are over, the microphone passes again.
        for _ in 0..ECHO_SPAN {
            g.packet(-70.0, -70.0, -100.0, -100.0);
        }
        assert_eq!(g.packet(-70.0, -70.0, -100.0, -100.0), Verdict::Pass);
    }

    #[test]
    fn the_user_can_talk_over_the_agent() {
        // A moderately cancelled echo (-18 dB, -4 dB as recorded); the user
        // starts talking at -12 dBFS after three seconds.
        let mut g = EchoGate::new();
        let v = run(&mut g, 400, 10, |_| -18.0, |_| -4.0, |i| if i >= 150 { -12.0 } else { -100.0 });
        assert!(v[..150].iter().all(|&x| x == Verdict::Hold));
        let opened = v.iter().position(|&x| x == Verdict::Open).expect("the gate never opened");
        assert!((150..160).contains(&opened), "opened at packet {opened}");
        assert!(v[opened + 1..380].iter().all(|&x| x == Verdict::Through), "{:?}", &v[opened..]);
    }

    #[test]
    fn the_user_held_back_at_first_is_not_learnt_as_echo() {
        // The user talks in syllables (400 ms of every second) at -10 dBFS
        // from packet 150. The canceller suppresses every fourth packet of
        // the first syllable (by 30 dB, echo and voice), so that it never
        // sounds like speech for long enough; that is no echo to learn, and
        // the next syllable opens the gate.
        let mut g = EchoGate::new();
        let talking = |i: usize| i >= 150 && (i - 150) % 50 < 20;
        let suppressed = |i: usize| talking(i) && i < 200 && i.is_multiple_of(4);
        let v = run_held_back(
            &mut g,
            400,
            10,
            |i| if suppressed(i) { -48.0 } else { -18.0 },
            |_| -4.0,
            |i| if talking(i) { -10.0 } else { -100.0 },
            |i| if suppressed(i) { 30.0 } else { 0.0 },
        );
        let opened = v.iter().position(|&x| x == Verdict::Open).expect("the gate never opened");
        assert!((200..210).contains(&opened), "opened at packet {opened}: {v:?}");
        assert!(g.coupling_db().0 < -12.0, "learnt {:?}", g.coupling_db());
    }

    #[test]
    fn quiet_talk_does_not_open_it_over_loud_echo() {
        let mut g = EchoGate::new();
        let v = run(&mut g, 300, 10, |_| -6.0, |_| -6.0, |i| if i >= 100 { -24.0 } else { -100.0 });
        assert_eq!(g.openings, 0, "{v:?}");
    }

    #[test]
    fn a_canceller_losing_track_does_not_open_it() {
        // The canceller removes 16 dB of a -2 dB echo, then for a second
        // removes nothing: the cancelled microphone jumps far above what
        // the gate learnt, the recorded one does not change.
        let mut g = EchoGate::new();
        let lost = |i: usize| if (200..250).contains(&i) { -2.0 } else { -18.0 };
        let v = run(&mut g, 400, 15, lost, |_| -2.0, |_| -100.0);
        assert_eq!(g.openings, 0, "{v:?}");
        assert!(v[..390].iter().all(|&x| x == Verdict::Hold));
    }

    #[test]
    fn echo_bursting_at_each_sentence_does_not_open_it() {
        // What a laptop that cancels the echo itself lets through: a burst
        // 400 ms into each sentence, nearly nothing for the rest. The
        // loudest burst comes first; later, quieter ones are still far
        // above the echo in between.
        let mut g = EchoGate::new();
        let sentences = [(0, -3.0), (250, -26.0), (500, -26.0), (900, -24.0)];
        let mut opened = Vec::new();
        for i in 0..1100 {
            let sentence = sentences.iter().find(|&&(start, _)| (start..start + 150).contains(&i));
            let playing = match sentence {
                Some(_) if i % 9 < 3 => -36.0,
                Some(_) => -16.0,
                None => -100.0,
            };
            let echo = match sentences.iter().find(|&&(start, _)| (start + 20..start + 170).contains(&i)) {
                Some(&(start, burst)) if i < start + 32 => -16.0 + burst,
                Some(_) => -65.0,
                None => -85.0,
            };
            if g.packet(echo, echo, playing, playing) == Verdict::Open {
                opened.push(i);
            }
        }
        assert!(opened.is_empty(), "opened at {opened:?}");
    }

    #[test]
    fn short_bursts_of_echo_are_learnt() {
        // Echo at -20 dB (0 dB as recorded), with bursts 14 dB louder
        // lasting 60 ms: too short to open the gate, and learnt (so longer
        // ones would not open it either).
        let mut g = EchoGate::new();
        let burst = |i: usize| i >= 150 && i % 20 < 3;
        let v = run(
            &mut g,
            300,
            5,
            |i| if burst(i) { -6.0 } else { -20.0 },
            |i| if burst(i) { 14.0 } else { 0.0 },
            |_| -100.0,
        );
        assert_eq!(g.openings, 0, "{v:?}");
        assert!(g.coupling_db().0 > -8.0, "learnt {:?}", g.coupling_db());
    }

    /// The agent's voice over `answers` (each from one packet to before
    /// another), starting softly as a word does; its echo `coupling` dB
    /// louder in the cancelled microphone and `raw` dB louder in the
    /// recorded one, `delay` packets later; and what else the microphone
    /// holds, packet by packet.
    fn run_answers(
        gate: &mut EchoGate,
        packets: usize,
        answers: &[(usize, usize)],
        delay: usize,
        echo: (f32, f32),
        room: impl Fn(usize) -> f32,
    ) -> Vec<Verdict> {
        run_answers_held_back(gate, packets, answers, delay, echo, room, |_| 0.0)
    }

    /// The same, with the canceller taking `held_back` dB off what else the
    /// microphone holds, packet by packet.
    fn run_answers_held_back(
        gate: &mut EchoGate,
        packets: usize,
        answers: &[(usize, usize)],
        delay: usize,
        (coupling, raw): (f32, f32),
        room: impl Fn(usize) -> f32,
        held_back: impl Fn(usize) -> f32,
    ) -> Vec<Verdict> {
        let playing = |i: usize| match answers.iter().find(|a| (a.0..a.1).contains(&i)).map(|a| i - a.0) {
            Some(0) => -48.0,
            Some(1) => -36.0,
            Some(2) => -26.0,
            Some(k) if k % 9 < 3 => -35.0,
            Some(_) => -20.0,
            None => -100.0,
        };
        let power = |db: f32| 10f32.powf(db / 10.0);
        let sum = |a: f32, b: f32| 10.0 * (power(a) + power(b) + 1e-10).log10();
        (0..packets)
            .map(|i| {
                let source = if i >= delay { playing(i - delay) } else { -100.0 };
                let mic = sum(source + coupling, room(i) - held_back(i));
                gate.packet(mic, sum(source + raw, room(i)), playing(i), playing(i))
            })
            .collect()
    }

    /// Speech at `db`, in syllables: 240 ms of every 320 ms, and 25 dB
    /// quieter in between.
    fn syllables(i: usize, db: f32) -> f32 {
        if i % 16 < 12 { db } else { db - 25.0 }
    }

    #[test]
    fn the_user_still_talking_as_the_voice_starts_is_not_learnt_as_echo() {
        // As seen with the real Deepgram, which took a pause in a sentence
        // for its end: the answer's voice starts while the user is still
        // talking (at -18 dBFS, for three seconds), and is stopped 160 ms
        // later. No echo to speak of (a virtual machine's microphone). What
        // the microphone holds then is the user, not the voice's echo 30 dB
        // louder than the voice: when the user talks over the next answer
        // at the same level, the gate opens.
        let mut g = EchoGate::new();
        let user = |i: usize| if i < 150 || (600..700).contains(&i) { syllables(i, -18.0) } else { -100.0 };
        let v = run_answers(&mut g, 900, &[(64, 72), (250, 850)], 5, (-70.0, -70.0), user);
        assert!(v[250..600].iter().all(|&x| x == Verdict::Hold));
        let opened = v[600..].iter().position(|&x| x == Verdict::Open).expect("the gate never opened");
        assert!(opened < 10, "opened {opened} packets late; learnt {:?}", g.coupling_db());
        assert!(g.coupling_db().0 < -40.0, "learnt {:?}", g.coupling_db());
    }

    #[test]
    fn the_user_finishing_a_sentence_over_the_voice_is_not_learnt_as_echo() {
        // The same over loudspeakers (an echo at -18 dB, -4 dB as recorded,
        // 200 ms late), and the voice goes on: the user finishes the
        // sentence at -12 dBFS a second and a half into it, and talks over
        // it again later. In between, the echo is held back as ever.
        let mut g = EchoGate::new();
        let user = |i: usize| if i < 140 || (450..550).contains(&i) { syllables(i, -12.0) } else { -100.0 };
        let v = run_answers(&mut g, 700, &[(64, 664)], 10, (-18.0, -4.0), user);
        assert!(v[170..450].iter().all(|&x| x == Verdict::Hold), "the echo leaked: {:?}", &v[170..450]);
        let opened = v[450..].iter().position(|&x| x == Verdict::Open).expect("the gate never opened");
        assert!(opened < 10, "opened {opened} packets late; learnt {:?}", g.coupling_db());
        assert!(g.coupling_db().0 < -12.0, "learnt {:?}", g.coupling_db());
    }

    #[test]
    fn the_user_talking_on_shows_in_the_recorded_microphone() {
        // A canceller that leaves little of the echo (-45 dB; -4 dB as
        // recorded) and, while the agent talks, little of the user either
        // (40 dB less): the cancelled microphone is quiet from the voice's
        // first word, but the user is still finishing a sentence, which
        // must not teach the gate how loud the echo is as recorded.
        let mut g = EchoGate::new();
        let user = |i: usize| if i < 140 || (450..550).contains(&i) { syllables(i, -18.0) } else { -100.0 };
        let held_back = |i: usize| if (64..140).contains(&i) { 40.0 } else { 0.0 };
        let v = run_answers_held_back(&mut g, 700, &[(64, 664)], 10, (-45.0, -4.0), user, held_back);
        let opened = v[450..].iter().position(|&x| x == Verdict::Open).expect("the gate never opened");
        assert!(opened < 10, "opened {opened} packets late; learnt {:?}", g.coupling_db());
        assert!(g.coupling_db().1 < 0.0, "learnt {:?}", g.coupling_db());
    }

    #[test]
    fn a_noisy_room_is_learnt_all_the_same() {
        // A fan at -44 dBFS, before the voice and under it, is not someone
        // talking for ever: the gate learns that the microphone is never
        // quieter than that while the voice plays, and the user at -20 dBFS
        // can talk over the agent seven seconds into its answer.
        let mut g = EchoGate::new();
        let room = |i: usize| if (400..500).contains(&i) { syllables(i, -20.0) } else { -44.0 };
        let v = run_answers(&mut g, 700, &[(50, 650)], 5, (-70.0, -70.0), room);
        assert!(v[50..400].iter().all(|&x| x == Verdict::Hold));
        let opened = v[400..].iter().position(|&x| x == Verdict::Open).expect("the gate never opened");
        assert!(opened < 10, "opened {opened} packets late; learnt {:?}", g.coupling_db());
    }

    #[test]
    fn nothing_is_learnt_louder_than_an_echo_can_be() {
        // A click (60 ms at -10 dBFS) just as the voice starts softly is
        // nearly 40 dB louder than anything that played: too short to be
        // speech, but no echo of that either.
        let mut g = EchoGate::new();
        let click = |i: usize| if (200..203).contains(&i) { -10.0 } else { -100.0 };
        run_answers(&mut g, 210, &[(50, 130), (200, 210)], 10, (-18.0, -4.0), click);
        let (cancelled, recorded) = g.coupling_db();
        assert!(cancelled <= MAX_COUPLING_DB && recorded <= MAX_COUPLING_DB, "learnt {:?}", g.coupling_db());
    }

    #[test]
    fn echo_between_pauses_is_not_taken_for_a_quiet_room() {
        // A voice that pauses a lot (loud for 120 ms in every 300), and its
        // echo 25 dB quieter, 200 ms late: quiet in the pauses, sound to
        // speak of otherwise. The pauses must not teach the gate that the
        // room is quiet before the echo has shown to be one, or it would
        // take the echo for someone talking.
        let mut g = EchoGate::new();
        let playing = |i: usize| {
            if i >= 590 {
                -100.0
            } else if i % 15 < 6 {
                -20.0
            } else {
                -45.0
            }
        };
        for i in 0..600 {
            let echo = if i >= 10 { playing(i - 10) - 25.0 } else { -100.0 };
            assert_eq!(g.packet(echo, echo, playing(i), playing(i)), Verdict::Hold, "packet {i}");
        }
        assert!((-28.0..-20.0).contains(&g.coupling_db().0), "learnt {:?}", g.coupling_db());
    }

    #[test]
    fn an_echo_that_wavers_is_still_an_echo() {
        // An echo 4 dB quieter than the sound, 200 ms late, 5 dB louder or
        // quieter from one packet to the next (a loudspeaker and a room
        // favour some sounds over others): louder than at its quietest, but
        // not by so much that it must be someone talking. Held back, and
        // learnt at its loudest.
        let mut g = EchoGate::new();
        let v =
            run(&mut g, 400, 10, |i| [1.0, -4.0, -9.0, -4.0][i % 4], |i| [1.0, -4.0, -9.0, -4.0][i % 4], |_| -100.0);
        assert!(v[..390].iter().all(|&x| x == Verdict::Hold), "the echo leaked: {v:?}");
        assert!(g.coupling_db().1 > -1.0, "learnt {:?}", g.coupling_db());
    }

    #[test]
    fn someone_who_stops_talking_does_not_keep_the_gate_in_doubt() {
        // No echo, and nothing at all in the microphone (a virtual
        // machine's) but the user, who says a word or two over the start of
        // the first answer and stops. Nothing shows whether that was echo;
        // but an echo lasts as long as its sound, and the voice goes on:
        // the room is quiet, and the user is heard three seconds later.
        let mut g = EchoGate::new();
        let user =
            |i: usize| if (100..135).contains(&i) || (300..400).contains(&i) { syllables(i, -20.0) } else { -100.0 };
        let v = run_answers(&mut g, 500, &[(100, 480)], 5, (-100.0, -100.0), user);
        let opened = v[300..].iter().position(|&x| x == Verdict::Open).expect("the gate never opened");
        assert!(opened < 10, "opened {opened} packets late; learnt {:?}", g.coupling_db());
        assert!(g.coupling_db().0 < -12.0, "learnt {:?}", g.coupling_db());
    }

    #[test]
    fn the_user_starting_within_the_first_second_is_heard_and_not_learnt() {
        // As seen with the real Deepgram on a virtual machine's microphone
        // (no echo): the user says a long sentence (5.6 s, as loud as the
        // agent's voice or louder) from a second before the agent's very
        // first answer to a second after its start. Before the echo's
        // loudness is known, that could be a loud echo, and is held back;
        // but it follows the voice at no delay, so it is someone talking:
        // heard within two seconds of the voice's start, and never learnt.
        for level in [-20.0, -12.0] {
            for start in (50..=160).step_by(3) {
                let mut g = EchoGate::new();
                let user =
                    |i: usize| if (start..start + 280).contains(&i) { syllables(i - start, level) } else { -100.0 };
                let v = run_answers(&mut g, 500, &[(100, 400)], 5, (-70.0, -70.0), user);
                let opened = v.iter().position(|&x| x == Verdict::Open);
                let by = (100 + 100).max(start + 10);
                assert!(opened.is_some_and(|at| at < by), "from {start} at {level} dBFS: opened at {opened:?}");
                let held = v[start..start + 280].iter().filter(|&&x| x == Verdict::Hold).count();
                assert!(held <= 100, "from {start} at {level} dBFS: {held} packets held back");
                // Their own voice is as loud as the agent's (or 8 dB
                // louder): an echo is taken to be far quieter than that.
                let echo = g.coupling_db().0;
                assert!(echo < level + 20.0 - 12.0, "from {start} at {level} dBFS: learnt {:?}", g.coupling_db());
            }
        }
    }

    #[test]
    fn a_late_echo_is_learnt_as_one_from_the_first_answer() {
        // The opposite: a loud echo (3 dB quieter than the sound) 800 ms
        // late, with a reverberant tail, on the very first answer. It
        // follows the voice at its delay, never quieter there than it is at
        // its loudest: echo, held back throughout and learnt.
        let mut g = EchoGate::new();
        let mut tail = -200.0f32;
        let playing = |i: usize| match (60..460).contains(&i).then(|| i - 60) {
            Some(0) => -48.0,
            Some(1) => -36.0,
            Some(2) => -26.0,
            Some(k) if k % 9 < 3 => -35.0,
            Some(_) => -20.0,
            None => -100.0,
        };
        for i in 0..470 {
            let direct = if i >= 40 { playing(i - 40) - 3.0 } else { -100.0 };
            tail = 10.0 * (10f32.powf(direct / 10.0) + 10f32.powf((tail - 3.0) / 10.0) + 1e-10).log10();
            let verdict = g.packet(tail, tail, playing(i), playing(i));
            assert!(i < 60 || verdict == Verdict::Hold, "packet {i}: {verdict:?}");
        }
        assert!((-6.0..3.0).contains(&g.coupling_db().0), "learnt {:?}", g.coupling_db());
    }

    #[test]
    fn someone_talking_over_the_first_echo_is_not_learnt() {
        // Loudspeakers (an echo at -18 dB, -4 dB as recorded, 200 ms late),
        // and the user talks over the first three seconds of the first
        // answer, no louder than an echo could be for all the gate knows
        // then (-13 dBFS, the voice at -20). The cancelled microphone shows
        // them far above its echo: not learnt, and heard again later.
        let mut g = EchoGate::new();
        let user =
            |i: usize| if (70..220).contains(&i) || (450..550).contains(&i) { syllables(i, -13.0) } else { -100.0 };
        let v = run_answers(&mut g, 700, &[(64, 664)], 10, (-18.0, -4.0), user);
        assert!(v[250..450].iter().all(|&x| x == Verdict::Hold), "the echo leaked: {:?}", &v[250..450]);
        let opened = v[450..].iter().position(|&x| x == Verdict::Open).expect("the gate never opened");
        assert!(opened < 10, "opened {opened} packets late; learnt {:?}", g.coupling_db());
        let (cancelled, recorded) = g.coupling_db();
        assert!(cancelled < -10.0 && recorded < 0.0, "learnt {:?}", g.coupling_db());
    }

    #[test]
    fn a_hole_in_the_recording_is_not_a_quiet_room() {
        // A loud echo (-3 dB, 200 ms late) on the first answer, and 100 ms
        // of nothing at all in what the microphone recorded (packets lost
        // on the way): no sign that the room is quiet, where the echo
        // would then be taken for someone talking.
        let mut g = EchoGate::new();
        let playing = |i: usize| {
            if i >= 290 {
                -100.0
            } else if i % 9 < 3 {
                -35.0
            } else {
                -20.0
            }
        };
        for i in 0..300 {
            let echo = if (40..45).contains(&i) || i < 10 { -100.0 } else { playing(i - 10) - 3.0 };
            assert_eq!(g.packet(echo, echo, playing(i), playing(i)), Verdict::Hold, "packet {i}");
        }
        assert!(g.coupling_db().0 > -6.0, "learnt {:?}", g.coupling_db());
    }
}
