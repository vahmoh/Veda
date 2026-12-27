// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Speech on this computer: the models it is made of, what they take, and
//! what the service says to the programs that run them.
//!
//! **The models are Veda's choice** ([`PARTS`]), not a person's: one
//! voice, one listener and one judge of a turn's end, tried against the
//! others that run in Veda's engines and chosen for how they sound, how
//! soon they answer and what they cost (documentation/MODELS.md has the
//! measurements). Each is pinned as a catalogue's model is: where it is
//! fetched from, its size and its SHA-256, as its publisher lists them.
//! They come with the system, in [`FOLDER`] of its image, where the image
//! was built with them, as an ISO is unless its builder says otherwise
//! (`cargo automation iso`). Where it was not they are fetched together,
//! as other models are. Speech is here when all of them are.
//!
//! **The voice** runs in the engine that runs language models (llama.cpp's
//! server), started with the voice in place of one: it is asked for a
//! sentence at OpenAI's speech path ([`speech_body`]) and answers with
//! the sentence's sound, whole, whose silence is made a person's pause
//! ([`Pace`]). **The listener** runs in a program of its
//! own (transcribe.cpp, `/system/models/transcribe-stdio`), which is sent
//! sound a line at a time and says the words as they are spoken
//! ([`listen`], [`sound`], [`pause`], [`end`], [`heard`]); the judge of a
//! turn's end is in that program too.
//!
//! Whatever either program says is read as untrusted, like anything a
//! model had a hand in.

use base64ct::{Base64, Encoding};
pub use proto::models::Role;
use proto::models::{NAME_BYTES, NAMES, SPEAK_BYTES, VOICE_RATE};
use serde_json::{Value, json};

use crate::aloud::aloud;
use crate::catalogue::sha256;
use crate::fit::MIB;

/// Where the system's image has the files of [`PARTS`], each under its
/// name, where it was built with them.
pub const FOLDER: &str = "/system/models/speech";

/// One file of a model of speech, pinned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct File {
    /// The file's name where it is published, and where models are kept.
    pub name: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: [u8; 32],
}

/// One of the models speech is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub role: Role,
    /// What people call it.
    pub name: &'static str,
    /// Its licence: an SPDX expression where it has one, else the name
    /// its maker gives it.
    pub licence: &'static str,
    /// Where it is published, for people.
    pub source: &'static str,
    /// Its files: the model, and for the voice what turns the model's
    /// answer into sound, where that is a file of its own.
    pub files: &'static [File],
}

/// The models of speech.
///
/// * **Kokoro** speaks: 82 million parameters, a second of speech in
///   under half a second on four of a laptop's processors, and the voice
///   people preferred of those tried.
/// * **Nemotron Speech Streaming** hears: English, the words as they are
///   spoken, with the fewest mistakes of those tried. NVIDIA publishes it
///   under its Open Model License, which is not one of the open-source
///   licences: it allows use and redistribution, commercial too, on
///   NVIDIA's terms, which [`Part::source`] leads to.
/// * **Smart Turn** judges, from the sound of the last seconds, whether
///   a speaker who paused has finished.
pub const PARTS: &[Part] = &[
    Part {
        role: Role::Voice,
        name: "Kokoro 82M",
        licence: "Apache-2.0",
        source: "https://huggingface.co/ggml-org/Kokoro-82M-GGUF",
        files: &[
            File {
                name: "Kokoro-82M-F32.gguf",
                url: "https://huggingface.co/ggml-org/Kokoro-82M-GGUF/resolve/main/Kokoro-82M-F32.gguf",
                size: 61_774_240,
                sha256: sha256("be19298184f1a2577eb20e4689f1e2b315cbf474c39e113f192991fef3c85c6e"),
            },
            File {
                name: "mmproj-Kokoro-82M-F16.gguf",
                url: "https://huggingface.co/ggml-org/Kokoro-82M-GGUF/resolve/main/mmproj-Kokoro-82M-F16.gguf",
                size: 208_456_512,
                sha256: sha256("071d20f53b7c5d64b08a24bff5dfb77c2ea0df843a7c6c2356998a735ec6929d"),
            },
        ],
    },
    Part {
        role: Role::Ears,
        name: "Nemotron Speech Streaming 0.6B (English)",
        licence: "NVIDIA Open Model License",
        source: "https://huggingface.co/handy-computer/nemotron-speech-streaming-en-0.6b-gguf",
        files: &[File {
            name: "nemotron-speech-streaming-en-0.6b-Q8_0.gguf",
            url: "https://huggingface.co/handy-computer/nemotron-speech-streaming-en-0.6b-gguf/resolve/main/nemotron-speech-streaming-en-0.6b-Q8_0.gguf",
            size: 729_650_176,
            sha256: sha256("90d8c89714cd31efc88be62a40c6b2bea57e0cc2063af1ffe2c28f1a228ca110"),
        }],
    },
    Part {
        role: Role::Turn,
        name: "Smart Turn v3.2",
        licence: "BSD-2-Clause",
        source: "https://huggingface.co/handy-computer/smart-turn-v3.2-gguf",
        files: &[File {
            name: "smart-turn-v3.2-Q8_0.gguf",
            url: "https://huggingface.co/handy-computer/smart-turn-v3.2-gguf/resolve/main/smart-turn-v3.2-Q8_0.gguf",
            size: 10_658_336,
            sha256: sha256("23ff4cde7f41b2466cfe39ef273ef67d84c00fe203a732b808eafceecdb25982"),
        }],
    },
];

/// The voice Kokoro speaks with, of the 54 it has, and how fast: a
/// little slower than it was made, which is easier to follow.
pub const VOICE: &str = "af_heart";
pub const SPEED: f64 = 0.94;

/// How far ahead of a word the listener hears before it writes the word,
/// as transcribe.cpp counts it (`att_context_right`; 1 is 80 ms): the
/// words come soonest, at the cost of a few more mistakes in a thousand
/// (1.83 % of words wrong against 1.66 % with a second of sound ahead,
/// by its publisher's measure).
pub const RIGHT: u32 = 1;

/// The path the voice's engine is asked for a sentence at.
pub const SPEECH: &str = "/v1/audio/speech";

/// What the voice's engine works in beside its files, and the
/// listener's beside its own (the judge of a turn's end with it).
/// Measured on a Core i9-12900H with Veda's engines as Linux builds
/// them: the voice's engine peaked at 720 MiB with both files mapped
/// (258 MiB), the listener's at 1.08 GiB with its two (706 MiB).
pub const VOICE_WORKING: u64 = 480 * MIB;
pub const EARS_WORKING: u64 = 400 * MIB;

/// The files of `parts`, each once: a test's stand-in is one file in
/// every part.
pub fn files(parts: &[Part]) -> Vec<File> {
    let mut all: Vec<File> = Vec::new();
    for file in parts.iter().flat_map(|part| part.files) {
        if !all.iter().any(|seen| seen.name == file.name) {
            all.push(*file);
        }
    }
    all
}

/// The bytes the files of `parts` take where models are kept.
pub fn size(parts: &[Part]) -> u64 {
    files(parts).iter().map(|file| file.size).sum()
}

/// The files of the part of `parts` that is `role`'s; none if there is
/// no such part.
pub fn of(parts: &[Part], role: Role) -> &'static [File] {
    parts.iter().find(|part| part.role == role).map_or(&[], |part| part.files)
}

/// The memory speech takes while the computer listens and speaks: its
/// files, which the programs map, and what the programs work in.
pub fn memory(parts: &[Part]) -> u64 {
    size(parts) + VOICE_WORKING + EARS_WORKING
}

/// The memory speech will still take when it is used, of what is free
/// now: what a language model is not to count on. Nothing where speech
/// is not here (`here`). A program that runs has its memory already
/// (`voice_runs`, `ears_run`); and where models are kept in memory, or
/// these came with the system, whose image is in memory (`resident`), the
/// files are in memory already, running or not.
pub fn set_aside(parts: &[Part], here: bool, resident: bool, voice_runs: bool, ears_run: bool) -> u64 {
    if !here {
        return 0;
    }
    let bytes = |role| of(parts, role).iter().map(|file| file.size).sum::<u64>();
    let files = |role| if resident { 0 } else { bytes(role) };
    let voice = if voice_runs { 0 } else { VOICE_WORKING + files(Role::Voice) };
    let ears = if ears_run { 0 } else { EARS_WORKING + files(Role::Ears) + files(Role::Turn) };
    voice + ears
}

/// The threads the voice computes with on `processors` processors: four
/// make a second of speech in under half a second, and more gain little
/// while a language model wants the others.
pub fn voice_threads(processors: u32) -> u32 {
    crate::fit::threads(processors).min(4)
}

/// The threads the listener computes with: two keep up with speech three
/// times over, and it computes all the while someone speaks.
pub fn ears_threads(processors: u32) -> u32 {
    processors.clamp(1, 2)
}

/// The body the voice's engine is sent to say `text`: the sentence as it is
/// read aloud ([`aloud`]), the voice and its pace, and that the sound comes
/// as samples. What is no speech in a text (a line's end, a tab, any other
/// control character) is a space to the voice. `Err` in words for a text
/// that says nothing or is longer than the voice is given at once.
pub fn speech_body(text: &str) -> Result<String, String> {
    if text.len() > SPEAK_BYTES {
        return Err(format!("more than the {SPEAK_BYTES} bytes the voice is given at once"));
    }
    let spoken: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if !spoken.chars().any(char::is_alphanumeric) {
        return Err("nothing to say".into());
    }
    Ok(json!({"input": aloud(&spoken), "voice": VOICE, "speed": SPEED, "response_format": "pcm"}).to_string())
}

/// What is silence in the voice's sound: less than a thousandth of the
/// loudest there is. Where the voice says nothing it makes a few steps of
/// noise; the softest beginning of a word is ten times that.
const SILENCE: u16 = 32;
/// The silence left before a sentence's first sound (samples; 20 ms).
const BEFORE: usize = VOICE_RATE as usize / 50;
/// The pause after a sentence, and after what goes on: what the voice
/// itself makes between two sentences of one text, and at a comma (about;
/// samples, 280 and 130 ms, to which the next sentence's [`BEFORE`] comes).
const PAUSE: usize = VOICE_RATE as usize * 28 / 100;
const BREATH: usize = VOICE_RATE as usize * 13 / 100;

/// A sentence's sound on its way to whoever plays it, one sentence after
/// the other. The voice makes a third of a second of silence before each
/// and half a second after it, whatever it says: nearly a second between
/// two sentences, and a third of one before the first word of an answer.
/// So the silence before the first sound is left out, and after the last
/// comes the pause that belongs there.
#[derive(Debug)]
pub struct Pace {
    /// Something has sounded.
    begun: bool,
    /// What came since the last sound: silence, until more sounds.
    held: Vec<i16>,
    /// The first byte of a sample whose second has not come.
    half: Option<u8>,
    pause: usize,
}

impl Pace {
    /// The pace of the sentence `text`.
    pub fn of(text: &str) -> Pace {
        let goes_on = text.trim_end().ends_with([',', ';', ':']);
        Pace { begun: false, held: Vec::new(), half: None, pause: if goes_on { BREATH } else { PAUSE } }
    }

    /// The next of the sentence's sound, as the voice makes it (16-bit
    /// samples, little-endian): what of it is to be played now.
    pub fn sound(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut whole = Vec::with_capacity(bytes.len() + 1);
        whole.extend(self.half.take());
        whole.extend_from_slice(bytes);
        let (samples, rest) = whole.as_chunks::<2>();
        self.held.extend(samples.iter().map(|sample| i16::from_le_bytes(*sample)));
        self.half = rest.first().copied();
        let sounds = |sample: &i16| sample.unsigned_abs() >= SILENCE;
        let first = if self.begun { Some(0) } else { self.held.iter().position(sounds) };
        let from = first.unwrap_or(self.held.len()).saturating_sub(if self.begun { 0 } else { BEFORE });
        self.held.drain(..from);
        let Some(last) = self.held.iter().rposition(sounds) else { return Vec::new() };
        self.begun = true;
        self.held.drain(..=last).flat_map(i16::to_le_bytes).collect()
    }

    /// The sentence is complete: what is played after its last sound.
    /// Nothing where nothing sounded.
    pub fn end(mut self) -> Vec<u8> {
        self.held.resize(if self.begun { self.pause } else { 0 }, 0);
        self.held.into_iter().flat_map(i16::to_le_bytes).collect()
    }
}

/// The line that has the listener begin on a speaker, as stream `id`, who
/// may say one of `names` (proto's `listen`). Of a name only what belongs to
/// words is given on: a comma is between two names, and the line is JSON.
pub fn listen(id: u64, names: &[String]) -> String {
    let word = |c: &char| c.is_alphanumeric() || matches!(c, ' ' | '\'' | '-' | '.');
    let names = names.iter().filter(|name| name.len() <= NAME_BYTES).take(NAMES);
    let words: Vec<String> = names.map(|name| name.chars().filter(word).collect::<String>().trim().into()).collect();
    let words = words.iter().filter(|name| !name.is_empty()).map(String::as_str).collect::<Vec<_>>().join(",");
    format!("{{\"id\":{id},\"listen\":true,\"words\":\"{words}\"}}\n")
}

/// The line that gives the listener the next of stream `id`'s sound:
/// 16-bit samples, 16 000 a second.
pub fn sound(id: u64, samples: &[u8]) -> String {
    format!("{{\"id\":{id},\"sound\":\"{}\"}}\n", Base64::encode_string(samples))
}

/// The line that asks whether stream `id`'s speaker has finished.
pub fn pause(id: u64) -> String {
    format!("{{\"id\":{id},\"pause\":true}}\n")
}

/// The line that ends stream `id`: the listener says all it heard.
pub fn end(id: u64) -> String {
    format!("{{\"id\":{id},\"end\":true}}\n")
}

/// The line that drops stream `id`: nothing more is said of it.
pub fn cancel(id: u64) -> String {
    format!("{{\"id\":{id},\"cancel\":true}}\n")
}

/// What the listener said in one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    /// Its models are loaded: it hears from now on.
    Ready,
    /// What stream `id`'s speaker has said so far; the first `settled`
    /// bytes of it will not change, unless a name takes their place.
    Words { id: u64, text: String, settled: u32 },
    /// How likely stream `id`'s speaker has finished, in thousandths, and all
    /// they said if they have.
    Turn { id: u64, likely: u32, said: String },
    /// All that stream `id`'s speaker said: the stream is over.
    Final { id: u64, text: String },
    /// Stream `id` is over, because of `why`.
    Failed { id: u64, why: String },
    /// Not the protocol: something a library printed.
    Other,
}

/// Reads a line the listener said.
pub fn heard(line: &str) -> Heard {
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(line) else { return Heard::Other };
    if object.get("ready").and_then(Value::as_bool) == Some(true) {
        return Heard::Ready;
    }
    let Some(id) = object.get("id").and_then(Value::as_u64) else { return Heard::Other };
    let text = |key: &str| object.get(key).and_then(Value::as_str).map(String::from);
    if let Some(text) = text("text") {
        // As far as the listener says, and no further than a character's
        // end: what a caller cuts there is text.
        let said = object.get("settled").and_then(Value::as_u64).unwrap_or(0);
        let mut settled = usize::try_from(said).unwrap_or(usize::MAX).min(text.len());
        while !text.is_char_boundary(settled) {
            settled -= 1;
        }
        return Heard::Words { id, text, settled: settled as u32 };
    }
    if let (Some(likely), Some(said)) = (object.get("turn").and_then(Value::as_f64), text("whole")) {
        let likely = if likely.is_finite() { (likely.clamp(0.0, 1.0) * 1000.0).round() as u32 } else { 0 };
        return Heard::Turn { id, likely, said };
    }
    if let Some(text) = text("final") {
        return Heard::Final { id, text };
    }
    if let Some(why) = text("error") {
        return Heard::Failed { id, why: why.chars().take(200).collect() };
    }
    Heard::Other
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/models/speech/tests.rs"]
mod tests;
