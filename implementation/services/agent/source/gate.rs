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
mod tests {
    use core::f32::consts::TAU;

    use super::*;

    /// Noise as loud as `db` (dBFS), the same for the same `seed`.
    fn noise(packets: usize, db: f32, seed: u32) -> Vec<f32> {
        let mut state = seed.wrapping_mul(0x9E37_79B9) | 1;
        let peak = 10f32.powf(db / 20.0) * 3f32.sqrt();
        (0..packets * PACKET)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                peak * (state as f32 / u32::MAX as f32 * 2.0 - 1.0)
            })
            .collect()
    }

    /// A voice as loud as `db` where it sounds: syllables of 240 ms with 60 ms
    /// between them, each gliding from another note.
    fn voice(packets: usize, db: f32) -> Vec<f32> {
        let level = 10f32.powf(db / 20.0) * 1.1;
        let (syllable, gap) = (12 * PACKET, 3 * PACKET);
        let mut phase = 0.0f32;
        (0..packets * PACKET)
            .map(|i| {
                let (k, at) = (i / (syllable + gap), i % (syllable + gap));
                let hz = [128.0, 160.0, 142.0, 115.0][k % 4] * (1.0 + 0.2 * at as f32 / syllable as f32);
                phase = (phase + hz / RATE as f32).fract();
                let loud = (at as f32 / 200.0).min(syllable.saturating_sub(at) as f32 / 400.0).min(1.0);
                level * loud * (1..20).map(|h| (TAU * phase * h as f32).sin() / h as f32).sum::<f32>()
            })
            .collect()
    }

    /// Those sounds together, with the next one beginning at each packet given.
    fn mixed(room: Vec<f32>, sounds: &[(usize, &[f32])]) -> Vec<i16> {
        let mut all = room;
        for &(from, sound) in sounds {
            for (a, s) in all[from * PACKET..].iter_mut().zip(sound) {
                *a += s;
            }
        }
        all.iter().map(|&v| (v * 32_767.0) as i16).collect()
    }

    /// What the gate makes of a sound, of which as much may be echo as `echo`
    /// says of each packet (dBFS; the computer plays nothing where it is
    /// `None`).
    fn packets(gate: &mut EchoGate, sound: &[i16], echo: impl Fn(usize) -> Option<f32>) -> Vec<Packet> {
        let whole = sound.as_chunks::<PACKET>().0;
        whole
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let left = echo(i).map_or(0, |db| (10f32.powf(db / 20.0) * 32_767.0) as i16);
                gate.hear(p, &[left; PACKET]);
                gate.packet().expect("a whole packet")
            })
            .collect()
    }

    fn begins(packets: &[Packet]) -> Vec<usize> {
        packets.iter().enumerate().filter(|(_, p)| p.begins).map(|(i, _)| i).collect()
    }

    /// The packet in which someone begins who speaks from packet `from` on.
    fn begun(packets: &[Packet], from: usize) -> usize {
        let first = begins(packets).first().copied().expect("nobody was heard");
        assert!(first >= from, "someone was heard {} packets early", from - first);
        first - from
    }

    #[test]
    fn someone_in_the_room_is_heard_until_they_pause() {
        // At a quiet microphone, and at one turned up until it hisses.
        for (room, talk) in [(-60.0, -30.0), (-31.0, -18.0)] {
            let said = voice(100, talk);
            let sound = mixed(noise(300, room, 1), &[(100, &said)]);
            let v = packets(&mut EchoGate::default(), &sound, |_| None);
            let after = begun(&v, 100);
            assert!(after <= 12, "room at {room} dBFS: heard after {after} packets");
            assert!(v[100 + after..200].iter().all(|p| p.speaking), "they were taken to pause");
            let on = v[200..].iter().position(|p| !p.speaking).expect("they never paused");
            assert!((10..=16).contains(&on), "their pause was told after {on} packets");
            assert!(v[220..].iter().all(|p| !p.speaking && !p.begins));
        }
    }

    #[test]
    fn it_is_still_right_after_their_last_sound() {
        // Long before their pause is certain: in a room, and with the echo of
        // what the computer plays.
        for (room, echo) in [(-60.0, None), (-38.0, Some(-35.0))] {
            let said = voice(100, -20.0);
            let v = packets(&mut EchoGate::default(), &mixed(noise(300, room, 21), &[(100, &said)]), |_| echo);
            let after = begun(&v, 100);
            assert!(v[100 + after..200].iter().all(|p| !p.still), "room at {room} dBFS: still between two syllables");
            let still = v[200..].iter().position(|p| p.still).expect("it never was still");
            assert!((3..=7).contains(&still), "room at {room} dBFS: still after {still} packets");
            assert!(v[200 + still].speaking && v[200 + still..].iter().all(|p| p.still));
        }
    }

    #[test]
    fn a_long_sentence_is_heard_to_its_soft_end() {
        // Three seconds without a pause but for one breath (240 ms), and its
        // last words softer: longer than the detector takes to call such a
        // sound the room's noise.
        let (first, on, end) = (voice(50, -24.0), voice(100, -24.0), voice(50, -30.0));
        let sound = mixed(noise(400, -60.0, 12), &[(100, &first), (162, &on), (262, &end)]);
        let v = packets(&mut EchoGate::default(), &sound, |_| None);
        let after = begun(&v, 100);
        let paused = (100 + after..312).find(|&i| !v[i].speaking);
        assert_eq!(paused, None, "they were taken to pause");
        assert!(v[330..].iter().all(|p| !p.speaking));
    }

    #[test]
    fn a_noise_does_not_go_on_for_them() {
        // They speak for a second, and a tap runs from then on.
        let (said, tap) = (voice(50, -25.0), noise(300, -35.0, 13));
        let sound = mixed(noise(450, -60.0, 14), &[(100, &said), (150, &tap)]);
        let v = packets(&mut EchoGate::default(), &sound, |_| None);
        assert!(v[149].speaking);
        let on = v[150..].iter().position(|p| !p.speaking).expect("they never paused");
        assert!(on <= 50, "their pause was told after {on} packets");
    }

    #[test]
    fn a_microphone_that_hisses_is_nobody() {
        // Its noise at -31 dBFS, and in it faint sounds that a detector takes
        // for speech: a voice as loud as the noise, half a second at a time.
        let faint = voice(25, -31.0);
        let sound = mixed(noise(500, -31.0, 2), &[(150, &faint), (250, &faint), (350, &faint)]);
        let v = packets(&mut EchoGate::default(), &sound, |_| None);
        assert_eq!(begins(&v[80..]), [0usize; 0]);
    }

    #[test]
    fn a_knock_is_nobody() {
        let mut sound = noise(300, -60.0, 3);
        // Three knocks, 60 to 100 ms long and far louder than a voice.
        for (from, packets) in [(100, 3), (160, 4), (220, 5)] {
            for (s, k) in sound[from * PACKET..(from + packets) * PACKET].iter_mut().zip(voice(packets, -8.0)) {
                *s += k;
            }
        }
        let v = packets(&mut EchoGate::default(), &mixed(sound, &[]), |_| None);
        assert_eq!(begins(&v), [0usize; 0]);
    }

    #[test]
    fn the_echo_that_is_left_is_nobody() {
        // The computer's voice for ten seconds, a second at a time with a
        // pause after it. What is left of it is as loud as it may be, but for
        // the first 40 ms of each sentence, 10 dB louder; or 2 dB louder
        // throughout.
        let sentences: Vec<usize> = (0..6).map(|k| 50 + k * 80).collect();
        let left = |i: usize| sentences.iter().any(|&s| (s..s + 62).contains(&i)).then_some(-25.0);
        for (louder, burst) in [(0.0, voice(2, -15.0)), (2.0, Vec::new())] {
            let one = voice(50, -25.0 + louder);
            let mut sounds: Vec<(usize, &[f32])> = sentences.iter().map(|&s| (s, one.as_slice())).collect();
            sounds.extend(sentences.iter().map(|&s| (s, burst.as_slice())));
            let v = packets(&mut EchoGate::default(), &mixed(noise(560, -50.0, 4), &sounds), left);
            assert_eq!(begins(&v), [0usize; 0], "{louder} dB louder than it may be");
        }
    }

    #[test]
    fn a_knock_while_the_computer_speaks_is_nobody() {
        // It speaks softly, which passes for speech, and the knock (20 ms) is
        // far louder than all of that.
        let (own, knock) = (voice(150, -51.0), noise(1, -6.0, 15));
        let sound = mixed(noise(200, -70.0, 18), &[(50, &own), (108, &knock), (150, &knock)]);
        let v = packets(&mut EchoGate::default(), &sound, |i| (i >= 50).then_some(-50.0));
        assert_eq!(begins(&v), [0usize; 0]);
    }

    #[test]
    fn who_talks_over_the_computer_is_heard() {
        // Of its echo -25 dBFS may be left, and are, or far less; and they
        // speak from 3 s to 5 s.
        for (left, talk) in [(-27.0, -18.0), (-27.0, -12.0), (-45.0, -18.0)] {
            let (own, said) = (voice(400, left), voice(100, talk));
            let sound = mixed(noise(400, -50.0, 5), &[(0, &own), (150, &said)]);
            let v = packets(&mut EchoGate::default(), &sound, |_| Some(-25.0));
            let after = begun(&v, 150);
            assert!(after <= 7, "at {talk} dBFS over {left}: heard after {after} packets");
            // And they pause though the computer goes on.
            let on = v[250..].iter().position(|p| !p.speaking).expect("they never paused");
            assert!((10..=16).contains(&on), "at {talk} dBFS over {left}: paused after {on} packets");
            assert!(v[270..].iter().all(|p| !p.speaking && !p.begins));
        }
    }

    #[test]
    fn who_speaks_as_the_computer_begins_to_play_goes_on() {
        // They speak from 1 s to 4 s, and the computer plays from 2 s on.
        let (own, said) = (voice(200, -27.0), voice(150, -15.0));
        let sound = mixed(noise(300, -50.0, 6), &[(100, &own), (50, &said)]);
        let v = packets(&mut EchoGate::default(), &sound, |i| (i >= 100).then_some(-25.0));
        let after = begun(&v, 50);
        assert!(v[50 + after..200].iter().all(|p| p.speaking), "they were taken to pause");
        assert!(v[230..].iter().all(|p| !p.speaking && !p.begins));
    }

    #[test]
    fn a_mistake_makes_it_wary_for_a_while() {
        // 5 dB above the echo that may be left: someone.
        let said = voice(50, -20.0);
        let hears = |gate: &mut EchoGate| {
            let sound = mixed(noise(100, -50.0, 8), &[(20, &said)]);
            let heard = !begins(&packets(gate, &sound, |_| Some(-27.0))).is_empty();
            // (They fall silent.)
            packets(gate, &mixed(noise(50, -50.0, 9), &[]), |_| Some(-27.0));
            heard
        };
        let mut gate = EchoGate::default();
        assert!(hears(&mut gate));
        // It was not: that takes more now, and as much as before again a
        // minute later.
        gate.mistaken(0);
        gate.mistaken(0);
        assert!(!hears(&mut gate));
        packets(&mut gate, &mixed(noise(3000, -50.0, 10), &[]), |_| Some(-27.0));
        assert!(hears(&mut gate));
    }

    #[test]
    fn a_mistake_is_over_with_what_it_was() {
        // However loud it was, what comes after it is told by itself.
        let mut gate = EchoGate::default();
        let loud = voice(57, -10.0);
        let v = packets(&mut gate, &mixed(noise(117, -50.0, 16), &[(60, &loud)]), |_| Some(-40.0));
        assert!(v[116].begins && v[116].speaking);
        gate.mistaken(0);
        let v = packets(&mut gate, &mixed(noise(50, -50.0, 17), &[]), |_| Some(-40.0));
        assert!(v.iter().all(|p| !p.begins && !p.speaking));
    }

    #[test]
    fn the_moment_before_is_kept() {
        let mut gate = EchoGate::default();
        let sound: Vec<i16> = (0..60 * PACKET).map(|i| (i / PACKET) as i16).collect();
        for p in packets(&mut gate, &sound, |_| None) {
            gate.keep(&p);
        }
        // The last 0.6 s of it, once.
        let before = gate.before();
        assert_eq!((before.len(), before[0], before[BEFORE - 1]), (BEFORE, 30, 59));
        assert!(gate.before().is_empty());
    }

    /// Music: beats between -14 and -26 dBFS, a level each packet.
    fn music(i: usize) -> f32 {
        if i % 15 < 5 { -14.0 } else { -26.0 }
    }

    /// A background found over ten seconds of music.
    fn over_music() -> Background {
        Background { usual_db: quantile((0..500).map(music), 0.5).unwrap(), quiet: 0, over: 0 }
    }

    #[test]
    fn music_goes_on_through_quiet_passages_and_pauses() {
        let mut b = over_music();
        assert_eq!(b.usual_db, -26.0);
        // A quiet bridge (10 dB under the music) for half a minute, then the
        // pause between two songs, then the next song.
        let quiet = (0..1500).map(|i| if i % 50 == 0 { -30.0 } else { -36.0 });
        let pause = (0..100).map(|_| -96.0);
        assert!(quiet.chain(pause).chain((0..500).map(music)).all(|l| b.goes_on(l)), "the music went on");
    }

    #[test]
    fn a_background_stops_when_the_sound_does() {
        // The music is stopped: the room's quiet, which ends it after five
        // seconds, not before.
        let mut b = over_music();
        let stopped = (0..400).position(|_| !b.goes_on(-70.0)).expect("it stopped");
        assert_eq!(stopped as u32, GONE_PACKETS);
        // Turned down, it goes on; turned far down, it is as good as stopped
        // (a new background is found if it goes on without words).
        let mut b = over_music();
        assert!((0..300).all(|i| b.goes_on(music(i) - 20.0)));
        let mut b = over_music();
        assert!(!(0..300).all(|i| b.goes_on(music(i) - 35.0)));
    }

    /// Whether someone speaks over a background, level by level.
    fn over_levels(levels: &[f32]) -> Vec<bool> {
        let (mut b, mut kept) = (over_music(), VecDeque::new());
        levels
            .iter()
            .map(|&level| {
                if kept.len() == LEVELS {
                    kept.pop_front();
                }
                kept.push_back(level);
                b.spoken_over(&kept)
            })
            .collect()
    }

    #[test]
    fn who_speaks_over_music_pauses_though_the_music_goes_on() {
        // Music whose level wanders by a few decibels: nobody speaks.
        let music = |k: usize| -24.0 + (k % 7) as f32;
        let mut levels: Vec<f32> = (0..500).map(music).collect();
        assert!(over_levels(&levels).iter().all(|&speaking| !speaking));
        // Three seconds are said over it, with the quiet between syllables
        // that speech has; then the music alone again.
        levels.extend((0..150).map(|k| if k % 12 < 9 { -9.0 } else { music(k) }));
        levels.extend((0..100).map(music));
        let heard = over_levels(&levels);
        assert!(heard[500..650].iter().all(|&speaking| speaking));
        // The pause is told a fifth of a second after the last word.
        assert!(heard[650..659].iter().all(|&speaking| speaking));
        assert!(heard[660..].iter().all(|&speaking| !speaking));
        // Said for longer than half of what is kept, it ends in a pause too.
        let mut levels: Vec<f32> = (0..500).map(music).collect();
        levels.extend((0..400).map(|_| -9.0));
        levels.extend((0..100).map(music));
        let heard = over_levels(&levels);
        assert!(heard[500..700].iter().all(|&speaking| speaking));
        assert!(heard[911..].iter().all(|&speaking| !speaking));
    }

    #[test]
    fn a_call_stands_out_from_music() {
        let over = |newest: &[f32]| stands_out(&(0..500).map(music).chain(newest.iter().copied()).collect());
        // The music's own loud moments do not; someone calling over it does.
        assert!(!over(&[-14.0, -15.0]));
        assert!(!over(&[-5.0]));
        assert!(over(&[-20.0, -3.0]));
        // Over quiet, anything louder than the quiet's peaks by enough does.
        let quiet = |newest: f32| stands_out(&(0..500).map(|_| -80.0).chain([newest]).collect());
        assert!(quiet(-60.0) && !quiet(-75.0));
    }

    #[test]
    fn a_sound_without_words_is_nobody_until_it_stops() {
        // A television: a voice that never pauses, and someone louder than it
        // for a second; it is switched off, and they speak again.
        let (television, call) = (voice(1200, -30.0), voice(50, -12.0));
        let sound = mixed(noise(1700, -55.0, 11), &[(0, &television), (900, &call), (1600, &call)]);
        let mut gate = EchoGate::default();
        let (heard, later) = sound.split_at(400 * PACKET);
        let v = packets(&mut gate, heard, |_| None);
        assert!(v.last().is_some_and(|p| p.begins), "it passes for someone");
        assert!(!gate.wordless(8_000, 8_000) && !gate.over_background());
        assert!(gate.wordless(8_020, 8_000) && gate.over_background());
        let v = packets(&mut gate, later, |_| None);
        assert_eq!(begins(&v[..500]), [0usize; 0]);
        assert!(v[..500].iter().all(|p| !p.speaking));
        // The call over it, and its end.
        assert!(begins(&v[500..560]).first().is_some_and(|&i| i <= 15), "the call was not heard");
        assert!(v[570..].iter().take(200).all(|p| !p.speaking));
        // It is over: no louder than it was, someone is heard again.
        assert!(!gate.over_background());
        assert!(!begins(&v[1200..1260]).is_empty());
    }

    #[test]
    fn a_sound_with_pauses_is_told_piece_by_piece() {
        // Music in a quiet room, three seconds at a time: listened to in vain
        // each time.
        let (piece, call) = (voice(150, -30.0), voice(50, -8.0));
        let plays =
            |gate: &mut EchoGate, seed| packets(gate, &mixed(noise(200, -65.0, seed), &[(0, &piece)]), |_| None);
        let mut gate = EchoGate::default();
        for seed in 0..2 {
            assert!(!begins(&plays(&mut gate, seed)[..150]).is_empty());
            assert!(!gate.wordless(3_000, 8_000));
            gate.mistaken(3_000);
        }
        let v = plays(&mut gate, 3);
        assert!(!begins(&v[..150]).is_empty());
        assert!(gate.wordless(2_100, 8_000), "the pieces do not add up");
        // It is judged by its sound, not by the quiet between.
        assert!(begins(&plays(&mut gate, 4)).is_empty(), "the next piece is someone again");
        assert!(gate.over_background());
        let over = mixed(noise(200, -65.0, 5), &[(0, &piece), (60, &call)]);
        assert!((60..90).contains(&begins(&packets(&mut gate, &over, |_| None))[0]));

        // Words between two pieces, or half a minute: another sound.
        for words in [true, false] {
            let mut gate = EchoGate::default();
            plays(&mut gate, 6);
            gate.mistaken(7_900);
            if words {
                gate.worded();
            } else {
                packets(&mut gate, &mixed(noise(1500, -65.0, 7), &[]), |_| None);
            }
            assert!(!gate.wordless(7_900, 8_000));
        }
    }
}
