// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A voice for the tests whose words a stand-in for a speech recogniser
//! can read: offline, free and the same every time.
//!
//! A test that talks to the agent needs sound that a voice detector takes
//! for speech and that the listener then makes the right words of. A real
//! recogniser needs a real voice, and both need their models. This voice
//! instead says its text in a code: a buzz rich in harmonics, as a voice
//! is, whose pitch changes 25 times a second, each pitch standing for
//! four bits ([`say`]). The stand-in for the listener reads the pitches
//! back as the sound comes ([`Reader`]): of a sentence half said it reads
//! the half, and of several one after another, each. The stand-in for the
//! agent's voice speaks so too, which is heard where it should not be.
//!
//! * **The sound**: 16 kHz, one channel. A pitch lasts 40 ms
//!   ([`SYMBOL`]); there are sixteen, between 103 and 200 Hz
//!   (`period`), each a whole number of samples long, so that the
//!   sound repeats exactly after one period and after no other of them.
//!   Every harmonic up to 3.5 kHz is as loud as the first, which makes
//!   the pitch unmistakable to a reader that only compares the sound with
//!   itself a period later, and their phases are spread so that the sound
//!   has no peaks a detector could take for clicks. Its loudness rises
//!   and falls a few times a second, as syllables do: a detector takes a
//!   sound that stays the same for a fan.
//! * **The frame**: four pitches that say where it begins (`LEAD`),
//!   then bytes, each as two pitches (the high four bits first): how many
//!   bytes of text follow, the text, and a sum to check them by.
//! * **Reading** finds the frame's beginning to within a few
//!   milliseconds, and reads on as far as the sound goes. It does not
//!   mind how loud the sound is, a quiet before it, or what a microphone's
//!   path does to it short of changing its pitch. A sentence the voice
//!   stops in the middle of is over where it stops, and is not whole.

use std::f32::consts::TAU;

/// The rate of the sound (Hz).
pub const RATE: u32 = 16_000;
/// How long one pitch lasts (samples): 40 ms.
pub const SYMBOL: usize = 640;
/// The most text one sentence holds (bytes).
pub const TEXT_BYTES: usize = 255;
/// The pitches a frame begins with.
const LEAD: [u8; 4] = [15, 0, 15, 0];
/// The highest harmonic (Hz).
const CEILING: f32 = 3500.0;
/// What of a pitch is read: the middle of it, clear of its neighbours.
const EDGE: usize = 80;
/// How alike the sound and itself a period later must be to be a pitch.
const ALIKE: f32 = 0.6;

/// The period of pitch `symbol` (samples): 80 to 155.
fn period(symbol: u8) -> usize {
    80 + 5 * usize::from(symbol & 15)
}

/// What was read of a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    /// The text as far as it was said.
    pub text: String,
    /// All of it was said, and its sum is right.
    pub whole: bool,
}

/// The pitches of a frame that says `text` (at most [`TEXT_BYTES`] of it,
/// cut at a character).
fn symbols(text: &str) -> Vec<u8> {
    let mut end = text.len().min(TEXT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let bytes = &text.as_bytes()[..end];
    let sum = sum(bytes);
    let mut out = LEAD.to_vec();
    for byte in core::iter::once(bytes.len() as u8).chain(bytes.iter().copied()).chain(core::iter::once(sum)) {
        out.push(byte >> 4);
        out.push(byte & 15);
    }
    out
}

/// How long saying `text` takes (samples).
pub fn length(text: &str) -> usize {
    symbols(text).len() * SYMBOL
}

/// Says `text`: samples at [`RATE`], the loudest near `peak`.
pub fn say(text: &str, peak: f32) -> Vec<i16> {
    let symbols = symbols(text);
    let mut out = Vec::with_capacity(symbols.len() * SYMBOL);
    for (at, symbol) in symbols.iter().enumerate() {
        let period = period(*symbol);
        let harmonics = (CEILING * period as f32 / RATE as f32) as usize;
        // The harmonics' phases are spread (Schroeder's), so that they do
        // not all peak at once; then the sound is brought to one loudness
        // whatever its pitch.
        let wave: Vec<f32> = (0..period)
            .map(|n| {
                (1..=harmonics)
                    .map(|k| {
                        let spread = (k * k) as f32 / (2.0 * harmonics as f32);
                        (TAU * ((k * n) as f32 / period as f32 + spread)).sin()
                    })
                    .sum()
            })
            .collect();
        let loudest = wave.iter().fold(0.0f32, |most, v| most.max(v.abs())).max(1.0);
        for n in 0..SYMBOL {
            // A syllable every five pitches: louder in its middle.
            let syllable = (TAU * ((at * SYMBOL + n) % (5 * SYMBOL)) as f32 / (10 * SYMBOL) as f32).sin();
            let level = 0.35 + 0.65 * syllable;
            // Each pitch fades in and out, so that two do not click
            // where they meet.
            let fade = (n.min(SYMBOL - 1 - n) as f32 / 40.0).min(1.0);
            out.push((wave[n % period] / loudest * level * fade * peak) as i16);
        }
    }
    out
}

/// How alike `sound` is to itself `lag` samples later (-1 to 1).
fn alike(sound: &[i16], lag: usize) -> f32 {
    let n = sound.len().saturating_sub(lag);
    let (mut both, mut first, mut second) = (0.0f32, 0.0f32, 0.0f32);
    for i in 0..n {
        let (a, b) = (f32::from(sound[i]), f32::from(sound[i + lag]));
        both += a * b;
        first += a * a;
        second += b * b;
    }
    // Nothing is like nothing: a silence is no pitch.
    if first < n as f32 * 100.0 || second < n as f32 * 100.0 {
        return 0.0;
    }
    both / (first * second).sqrt()
}

/// The pitch `sound` holds at `at`, if one lasts from there, and how
/// surely.
fn pitch(sound: &[i16], at: usize) -> Option<(u8, f32)> {
    let middle = sound.get(at + EDGE..at + SYMBOL - EDGE)?;
    let (symbol, most) = (0..16u8)
        .map(|symbol| (symbol, alike(middle, period(symbol))))
        .fold((0, -1.0f32), |best, found| if found.1 > best.1 { found } else { best });
    (most >= ALIKE).then_some((symbol, most))
}

/// How surely a frame begins at `at` in `sound`, if one does.
fn lead(sound: &[i16], at: usize) -> Option<f32> {
    let mut sure = 0.0;
    for (k, wanted) in LEAD.iter().enumerate() {
        let (symbol, how) = pitch(sound, at + k * SYMBOL)?;
        if symbol != *wanted {
            return None;
        }
        sure += how;
    }
    Some(sure)
}

/// How finely a frame's beginning is looked for at first (samples), and
/// how far past the first place found the surest is looked for.
const STEP: usize = SYMBOL / 8;
const PAST: usize = SYMBOL / 2;

/// The sum a frame ends with, of its text's bytes.
fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0x5a, |sum, b| sum.rotate_left(1) ^ b)
}

/// Reads what a test voice says, as the sound comes: a sentence half
/// said reads as the half, and every sentence said is read, each once.
#[derive(Debug, Clone, Default)]
pub struct Reader {
    sound: Vec<i16>,
    /// No sentence begins before this.
    searched: usize,
    /// The sentence being said: where the pitches after its lead begin,
    /// and its bytes so far (how many follow, the text, the sum).
    open: Option<(usize, Vec<u8>)>,
    /// The sentences that are over.
    read: Vec<Read>,
}

impl Reader {
    pub fn new() -> Reader {
        Reader::default()
    }

    /// Takes the next of the sound (samples at [`RATE`]).
    pub fn hear(&mut self, sound: &[i16]) {
        self.sound.extend_from_slice(sound);
        loop {
            let Some((start, bytes)) = &mut self.open else {
                if !self.begin() {
                    return;
                }
                continue;
            };
            // The next byte: two pitches, once what is read of both is
            // here.
            let at = *start + 2 * bytes.len() * SYMBOL;
            if self.sound.len() < at + 2 * SYMBOL - EDGE {
                return;
            }
            let byte = match (pitch(&self.sound, at), pitch(&self.sound, at + SYMBOL)) {
                (Some((high, _)), Some((low, _))) => Some(high << 4 | low),
                _ => None,
            };
            if let Some(byte) = byte {
                bytes.push(byte);
            }
            // Over: all of it is here, or the voice stopped in it.
            if byte.is_none() || bytes.len() == usize::from(bytes[0]) + 2 {
                self.searched = at + if byte.is_some() { 2 * SYMBOL } else { 0 };
                let said = said(bytes);
                self.read.push(said);
                self.open = None;
            }
        }
    }

    /// Looks for the next sentence's beginning in the sound not yet
    /// searched; `false` if none is there, as far as the sound goes.
    fn begin(&mut self) -> bool {
        let lead_len = LEAD.len() * SYMBOL;
        let mut at = self.searched;
        while at + lead_len <= self.sound.len() {
            if lead(&self.sound, at).is_none() {
                at += STEP;
                continue;
            }
            // Found coarsely: the surest place near it is the beginning,
            // once the sound reaches past every place to try.
            if self.sound.len() < at + PAST + lead_len - EDGE {
                break;
            }
            let from = at.saturating_sub(STEP).max(self.searched);
            let mut best = (at, -1.0f32);
            for near in (from..at + PAST).step_by(8) {
                // The first of the places that are as sure as each other.
                if let Some(sure) = lead(&self.sound, near).filter(|sure| *sure > best.1 + 0.001) {
                    best = (near, sure);
                }
            }
            self.open = Some((best.0 + lead_len, Vec::new()));
            return true;
        }
        self.searched = at;
        false
    }

    /// The sentences heard so far, the one being said as far as it was.
    pub fn sentences(&self) -> Vec<Read> {
        let mut all = self.read.clone();
        if let Some((_, bytes)) = &self.open {
            all.push(Read { whole: false, ..said(bytes) });
        }
        all
    }

    /// Their text, one after another.
    pub fn text(&self) -> String {
        let texts: Vec<String> = self.sentences().into_iter().map(|read| read.text).filter(|t| !t.is_empty()).collect();
        texts.join(" ")
    }

    /// A sentence is being said: its beginning was heard, and not its
    /// end.
    pub fn midway(&self) -> bool {
        self.open.is_some()
    }

    /// A test voice was heard at all.
    pub fn heard(&self) -> bool {
        self.open.is_some() || !self.read.is_empty()
    }
}

/// What `bytes` of a frame say: the text as far as they hold it, whole
/// if they hold all of it and its sum is right.
fn said(bytes: &[u8]) -> Read {
    let Some((&length, rest)) = bytes.split_first() else {
        return Read { text: String::new(), whole: false };
    };
    let length = usize::from(length);
    let text = &rest[..rest.len().min(length)];
    let whole = rest.len() == length + 1 && rest[length] == sum(text);
    // A character half said is not yet part of the text.
    let text = match core::str::from_utf8(text) {
        Ok(text) => text,
        Err(e) => core::str::from_utf8(&text[..e.valid_up_to()]).unwrap_or_default(),
    };
    Read { text: text.into(), whole }
}

/// Reads the first sentence a test voice says in `sound`, as far as it
/// says it. `None` if no sentence of such a voice begins there.
pub fn read(sound: &[i16]) -> Option<Read> {
    let mut reader = Reader::new();
    reader.hear(sound);
    reader.sentences().into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A noise that is the same every time (-1 to 1).
    fn noise(seed: &mut u32) -> f32 {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (*seed >> 8) as f32 / (1 << 23) as f32 - 1.0
    }

    #[test]
    fn what_is_said_is_read_back() {
        for text in ["Hey Veda, open the text editor.", "call get_status {}", "a", "", "Grüße, Welt: ça va?"] {
            let sound = say(text, 6000.0);
            assert_eq!(sound.len(), length(text));
            assert_eq!(read(&sound), Some(Read { text: text.into(), whole: true }), "{text}");
        }
    }

    #[test]
    fn a_sentence_half_said_reads_as_the_half() {
        let text = "Switch my wallpaper to the dunes.";
        let sound = say(text, 6000.0);
        // Nothing before the frame has begun.
        assert_eq!(read(&sound[..3 * SYMBOL]), None);
        let mut last = 0;
        for end in (5 * SYMBOL..sound.len()).step_by(1000) {
            let read = read(&sound[..end]).unwrap_or_else(|| panic!("nothing read of {end} samples"));
            assert!(text.starts_with(&read.text), "{:?} at {end}", read.text);
            assert!(read.text.len() >= last && !read.whole);
            last = read.text.len();
        }
        assert!(last >= text.len() - 7, "only {last} bytes were read before the end");
    }

    #[test]
    fn a_quiet_before_it_and_its_loudness_do_not_matter() {
        let text = "What time is it?";
        for (quiet, peak) in [(0, 20_000.0), (1, 6000.0), (333, 900.0), (16_000, 3000.0), (7919, 300.0)] {
            let mut sound = vec![0i16; quiet];
            sound.extend(say(text, peak));
            sound.extend(vec![0i16; 4000]);
            assert_eq!(read(&sound), Some(Read { text: text.into(), whole: true }), "after {quiet}, at {peak}");
        }
    }

    #[test]
    fn it_is_read_through_noise_and_a_microphones_path() {
        let text = "Please open the text editor, and then tell me the time.";
        let mut seed = 7;
        // A hiss a fifth as loud as the voice.
        let mut sound: Vec<i16> = (0..2000).map(|_| (noise(&mut seed) * 300.0) as i16).collect();
        sound.extend(say(text, 5000.0).iter().map(|s| s + (noise(&mut seed) * 1000.0) as i16));
        assert_eq!(read(&sound), Some(Read { text: text.into(), whole: true }));
        // A path that takes the lows away and smooths the highs.
        let (mut before, mut low, mut smooth) = (0.0f32, 0.0f32, 0.0f32);
        let through: Vec<i16> = sound
            .iter()
            .map(|s| {
                let s = f32::from(*s);
                low = 0.97 * (low + s - before);
                before = s;
                smooth += 0.5 * (low - smooth);
                smooth as i16
            })
            .collect();
        assert_eq!(read(&through), Some(Read { text: text.into(), whole: true }));
    }

    #[test]
    fn other_sound_is_no_sentence() {
        let mut seed = 3;
        let hiss: Vec<i16> = (0..32_000).map(|_| (noise(&mut seed) * 8000.0) as i16).collect();
        assert_eq!(read(&hiss), None);
        assert_eq!(read(&vec![0i16; 32_000]), None);
        // A steady tone, and one whose pitch wanders as a voice's does.
        let sine = |turns: f32| (TAU * turns).sin();
        let tone: Vec<i16> = (0..32_000).map(|n| (sine(n as f32 * 130.0 / 16_000.0) * 6000.0) as i16).collect();
        assert_eq!(read(&tone), None);
        let mut turns = 0.0f32;
        let wandering: Vec<i16> = (0..32_000)
            .map(|n| {
                turns += (130.0 + 25.0 * sine(n as f32 * 1.3 / 16_000.0)) / 16_000.0;
                ((sine(turns) + sine(2.0 * turns) / 2.0 + sine(3.0 * turns) / 3.0) * 4000.0) as i16
            })
            .collect();
        assert_eq!(read(&wandering), None);
    }

    #[test]
    fn a_sentence_cut_or_damaged_is_not_whole() {
        let text = "call end_conversation {}";
        let mut sound = say(text, 6000.0);
        // Two pitches of the text are another's.
        let other = say("zz", 6000.0);
        sound[10 * SYMBOL..12 * SYMBOL].copy_from_slice(&other[6 * SYMBOL..8 * SYMBOL]);
        let read = read(&sound).unwrap();
        assert!(!read.whole, "{read:?}");
        assert_ne!(read.text, text);
    }

    #[test]
    fn sentences_are_read_as_the_sound_comes_however_it_is_cut() {
        let texts = ["Remind me to", "stretch in twenty minutes.", "Thanks."];
        let mut sound = vec![0i16; 5000];
        for text in texts {
            sound.extend(say(text, 6000.0));
            sound.extend(vec![0i16; 12_000]);
        }
        let whole: Vec<Read> = texts.iter().map(|text| Read { text: (*text).into(), whole: true }).collect();
        for piece in [sound.len(), 16_000, 1600, 320, 317, 1] {
            let mut reader = Reader::new();
            let mut texts_so_far = Vec::new();
            for sound in sound.chunks(piece) {
                reader.hear(sound);
                if piece >= 317 {
                    texts_so_far.push(reader.text());
                }
            }
            assert_eq!(reader.sentences(), whole, "in pieces of {piece}");
            assert_eq!(reader.text(), "Remind me to stretch in twenty minutes. Thanks.");
            assert!(reader.heard() && !reader.midway());
            // What was read is never taken back.
            for pair in texts_so_far.windows(2) {
                assert!(pair[1].starts_with(&pair[0]), "{:?} then {:?}", pair[0], pair[1]);
            }
        }
        // Midway through the second, the first is whole and the second is not.
        let mut reader = Reader::new();
        reader.hear(&sound[..5000 + length(texts[0]) + 12_000 + length(texts[1]) / 2]);
        let read = reader.sentences();
        assert_eq!(read[0], whole[0]);
        assert!(reader.midway() && !read[1].whole && texts[1].starts_with(&read[1].text) && !read[1].text.is_empty());
        // A voice that stops in a sentence has said what it said of it.
        reader.hear(&vec![0i16; 8000]);
        assert!(!reader.midway() && !reader.sentences()[1].whole);
        assert!(!Reader::new().heard());
    }

    #[test]
    fn a_voice_detector_takes_it_for_speech() {
        use audio::vad::Vad;
        let text = "Switch my wallpaper to the dunes.";
        let said = say(text, 6000.0);
        let mut seed = 11;
        // A room's hiss throughout, as a microphone has it.
        let mut sound: Vec<i16> = vec![0; 32_000];
        sound.extend(&said);
        sound.extend(vec![0i16; 32_000]);
        for s in &mut sound {
            *s += (noise(&mut seed) * 40.0) as i16;
        }
        let mut vad = Vad::new(RATE);
        // As the agent sets it for a conversation, where a pause is
        // heard soonest.
        vad.set_timing(200, 300);
        let (mut first, mut last, mut gaps) = (None, 0, 0);
        let mut before = false;
        for (k, frame) in sound.chunks(320).enumerate() {
            vad.process(frame);
            let speaking = vad.speaking();
            if speaking {
                first.get_or_insert(k * 320);
                last = k * 320;
            }
            // It does not take a pause for the end in the middle.
            if before && !speaking && k * 320 < 32_000 + said.len() {
                gaps += 1;
            }
            before = speaking;
        }
        let first = first.expect("the detector heard no speech");
        assert!((32_000..32_000 + 6400).contains(&first), "speech was heard from {first}");
        assert_eq!(gaps, 0, "the detector heard the voice stop in the sentence");
        let end = 32_000 + said.len();
        assert!((end..end + 16_000).contains(&last), "speech was heard until {last}, and ended at {end}");
    }

    #[test]
    fn the_sound_has_no_peaks_and_is_never_steady() {
        let sound = say("The quick brown fox jumps over the lazy dog.", 6000.0);
        // Every 10 ms of it: its loudest sample is not far above its level.
        for piece in sound.chunks(160).filter(|p| p.len() == 160) {
            let peak = piece.iter().map(|s| f32::from(*s).abs()).fold(0.0, f32::max);
            let level = (piece.iter().map(|s| f32::from(*s) * f32::from(*s)).sum::<f32>() / 160.0).sqrt();
            assert!(peak <= 4.0 * level + 1.0, "a peak of {peak} over a level of {level}");
        }
        assert!(sound.iter().all(|s| s.unsigned_abs() <= 6000));
        assert!(sound.iter().any(|s| s.unsigned_abs() > 3000));
    }
}
