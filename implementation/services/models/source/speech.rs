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
//! They are fetched together, and speech is here when all of them are.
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
use proto::models::{NAME_BYTES, NAMES, Role, SPEAK_BYTES, VOICE_RATE};
use serde_json::{Value, json};

use crate::aloud::aloud;
use crate::catalogue::sha256;
use crate::fit::MIB;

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
/// (`voice_runs`, `ears_run`); and where the shelf keeps models in
/// memory (`resident`) the files are in memory already, running or not.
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
mod tests {
    use super::*;

    #[test]
    fn speech_is_one_voice_one_listener_and_one_judge() {
        let roles: Vec<Role> = PARTS.iter().map(|part| part.role).collect();
        assert_eq!(roles, [Role::Voice, Role::Ears, Role::Turn]);
        for part in PARTS {
            assert!(!part.name.is_empty() && !part.licence.is_empty(), "{}", part.name);
            assert!(part.source.starts_with("https://huggingface.co/"), "{}", part.name);
            assert!(!part.files.is_empty(), "{}", part.name);
            for file in part.files {
                // Fetched from its publisher's repository, under the name it is kept by.
                assert!(file.url.starts_with(part.source), "{}", file.name);
                assert!(file.url.ends_with(&format!("/resolve/main/{}", file.name)), "{}", file.name);
                assert!(file.name.ends_with(".gguf") && file.size > MIB, "{}", file.name);
                assert_ne!(file.sha256, [0; 32], "{}", file.name);
            }
        }
        // The voice is a model and what makes its answer sound; the others one file each.
        assert_eq!(of(PARTS, Role::Voice).len(), 2);
        assert_eq!((of(PARTS, Role::Ears).len(), of(PARTS, Role::Turn).len()), (1, 1));
        // No file of speech is a file of the catalogue's.
        for file in files(PARTS) {
            assert!(crate::catalogue::CATALOGUE.iter().all(|entry| entry.file != file.name), "{}", file.name);
        }
        assert_eq!(files(PARTS).len(), 4);
        assert_eq!(size(PARTS), 61_774_240 + 208_456_512 + 729_650_176 + 10_658_336);
    }

    #[test]
    fn a_language_model_is_left_what_speech_does_not_take() {
        let all = memory(PARTS);
        assert!((1800 * MIB..2048 * MIB).contains(&all), "{all}");
        // Nothing where speech is not here; all of it where it is and nothing runs.
        assert_eq!(set_aside(PARTS, false, false, false, false), 0);
        assert_eq!(set_aside(PARTS, true, false, false, false), all);
        // What runs has its memory already.
        assert_eq!(set_aside(PARTS, true, false, true, true), 0);
        let voice = VOICE_WORKING + 61_774_240 + 208_456_512;
        assert_eq!(set_aside(PARTS, true, false, false, true), voice);
        assert_eq!(set_aside(PARTS, true, false, true, false), all - voice);
        // Models kept in memory are in memory already.
        assert_eq!(set_aside(PARTS, true, true, false, false), VOICE_WORKING + EARS_WORKING);
        // A stand-in that is one file in every part is counted once.
        let file: &'static [File] =
            Box::leak(Box::new([File { name: "stand-in.gguf", url: "", size: 5 * MIB, sha256: [1; 32] }]));
        let stand_in: Vec<Part> = [Role::Voice, Role::Ears, Role::Turn]
            .map(|role| Part { role, name: "A stand-in", licence: "none", source: "", files: file })
            .to_vec();
        assert_eq!((files(&stand_in).len(), size(&stand_in)), (1, 5 * MIB));
    }

    #[test]
    fn the_engines_get_a_few_threads_each() {
        assert_eq!((voice_threads(1), voice_threads(4), voice_threads(8), voice_threads(20)), (1, 4, 4, 4));
        assert_eq!((ears_threads(0), ears_threads(1), ears_threads(2), ears_threads(20)), (1, 1, 2, 2));
    }

    #[test]
    fn the_voice_is_asked_for_a_sentence() {
        let body =
            speech_body("  Done.\tThe dunes look \"lovely\"\nin the morning light. ").unwrap_or_else(|e| panic!("{e}"));
        let value: Value = serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(value["input"], "Done. The dunes look \"lovely\" in the morning light.");
        assert_eq!((&value["voice"], &value["response_format"]), (&"af_heart".into(), &"pcm".into()));
        assert_eq!(value["speed"], 0.94);
        // One line of JSON, whatever the text holds.
        assert!(!body.contains('\n'));
        // Nothing to say, and more than is said at once.
        for nothing in ["", "   ", "\n\t", "...", "?!"] {
            assert!(speech_body(nothing).is_err(), "{nothing:?}");
        }
        assert!(speech_body(&"a".repeat(SPEAK_BYTES)).is_ok());
        assert!(speech_body(&"a".repeat(SPEAK_BYTES + 1)).is_err());
        assert!(speech_body("Twelve.").is_ok() && speech_body("12").is_ok());
        assert!(speech_body("No.").is_ok_and(|body| body.contains("No\u{200b}.")));
    }

    #[test]
    fn a_sentence_is_followed_by_the_pause_that_belongs_there() {
        let ms = |ms: usize| VOICE_RATE as usize * ms / 1000;
        // The voice's sound: noise of a few steps where it says nothing,
        // a word that begins softly, a gap, a word.
        let quiet = |ms_: usize| (0..ms(ms_)).map(|n| (n % 11) as i16 - 5).collect::<Vec<_>>();
        let word = |ms_: usize| (0..ms(ms_)).map(|n| if n % 2 == 0 { 4000 } else { -4000 }).collect::<Vec<_>>();
        let made = [quiet(374), vec![40, -40, 90], word(500), quiet(200), word(300), quiet(480)].concat();
        let bytes: Vec<u8> = made.iter().flat_map(|sample| sample.to_le_bytes()).collect();
        let played = |text: &str, piece: usize| {
            let mut pace = Pace::of(text);
            let mut out: Vec<u8> = bytes.chunks(piece).flat_map(|piece| pace.sound(piece)).collect();
            out.extend(pace.end());
            out.as_chunks::<2>().0.iter().map(|sample| i16::from_le_bytes(*sample)).collect::<Vec<i16>>()
        };
        let whole = played("Done.", bytes.len());
        // From just before the soft beginning, with the gap between the
        // words, to the pause after the last.
        let words = ms(500) + 3 + ms(200) + ms(300);
        assert_eq!(whole.len(), BEFORE + words + PAUSE);
        assert_eq!(whole[BEFORE..BEFORE + words], made[ms(374)..ms(374) + words]);
        assert!(whole[..BEFORE].iter().chain(&whole[BEFORE + words..]).all(|sample| sample.unsigned_abs() < SILENCE));
        // The same however the sound comes, half samples too.
        for piece in [1, 3, 777, 65_536] {
            assert_eq!(played("Done.", piece), whole, "{piece}");
        }
        // Two sentences are about as far apart as in one text; what goes
        // on is nearer.
        assert_eq!(PAUSE + BEFORE, ms(300));
        for (text, pause) in [
            ("Twelve.", PAUSE),
            ("Are you sure? ", PAUSE),
            ("Rain", PAUSE),
            ("I found three flights,", BREATH),
            ("Here:", BREATH),
        ] {
            assert_eq!(played(text, bytes.len()).len(), BEFORE + words + pause, "{text}");
        }
        // A sound shorter than the pause's silence before and after.
        let mut pace = Pace::of("Oh.");
        assert_eq!(pace.sound(&[0, 16]), [0, 16]);
        assert_eq!(pace.end().len(), 2 * PAUSE);
        // No sound, no pause.
        let mut pace = Pace::of("Hm.");
        assert_eq!(pace.sound(&[1, 0, 2, 0, 3]), [0; 0]);
        assert_eq!(pace.end(), [0; 0]);
    }

    #[test]
    fn the_listener_is_told_a_line_at_a_time() {
        assert_eq!(listen(3, &[]), "{\"id\":3,\"listen\":true,\"words\":\"\"}\n");
        let names =
            ["Veda".into(), "Hey Veda".into(), " José,\"\\\n\u{1} ".into(), "!".into(), "a".repeat(NAME_BYTES + 1)];
        assert_eq!(listen(4, &names), "{\"id\":4,\"listen\":true,\"words\":\"Veda,Hey Veda,José\"}\n");
        let names: Vec<String> = (0..99).map(|n| n.to_string()).collect();
        assert_eq!(listen(5, &names).matches(',').count(), 2 + NAMES - 1);
        assert_eq!(sound(3, &[0, 1, 2, 255]), "{\"id\":3,\"sound\":\"AAEC/w==\"}\n");
        assert_eq!(sound(3, &[]), "{\"id\":3,\"sound\":\"\"}\n");
        assert_eq!(pause(3), "{\"id\":3,\"pause\":true}\n");
        assert_eq!(end(3), "{\"id\":3,\"end\":true}\n");
        assert_eq!(cancel(3), "{\"id\":3,\"cancel\":true}\n");
        for line in [listen(1, &names), sound(1, &[7; 100]), pause(1), end(1), cancel(1)] {
            assert!(serde_json::from_str::<Value>(&line).is_ok(), "{line}");
            assert_eq!(line.matches('\n').count(), 1);
        }
    }

    #[test]
    fn the_listeners_lines_are_read() {
        assert_eq!(heard(r#"{"ready":true}"#), Heard::Ready);
        assert_eq!(
            heard(r#"{"id":1,"text":"Switch my wall","settled":9}"#),
            Heard::Words { id: 1, text: "Switch my wall".into(), settled: 9 }
        );
        // No further than the text, nor into the middle of a character.
        assert_eq!(
            heard(r#"{"id":1,"text":"café","settled":99}"#),
            Heard::Words { id: 1, text: "café".into(), settled: 5 }
        );
        assert_eq!(
            heard(r#"{"id":1,"text":"café","settled":4}"#),
            Heard::Words { id: 1, text: "café".into(), settled: 3 }
        );
        assert_eq!(heard(r#"{"id":1,"text":"hello"}"#), Heard::Words { id: 1, text: "hello".into(), settled: 0 });
        for (turn, likely) in [("0.9891", 989), ("1", 1000), ("7.5", 1000), ("-1", 0)] {
            let line = format!(r#"{{"id":2,"turn":{turn},"whole":"Stop."}}"#);
            assert_eq!(heard(&line), Heard::Turn { id: 2, likely, said: "Stop.".into() });
        }
        assert_eq!(heard(r#"{"id":2,"turn":0.9}"#), Heard::Other);
        assert_eq!(
            heard(r#"{"id":4,"final":"Switch my wallpaper to the dunes."}"#),
            Heard::Final { id: 4, text: "Switch my wallpaper to the dunes.".into() }
        );
        assert_eq!(heard(r#"{"id":4,"final":""}"#), Heard::Final { id: 4, text: String::new() });
        assert_eq!(
            heard(r#"{"id":5,"error":"the sound is not base64 of 16-bit samples"}"#),
            Heard::Failed { id: 5, why: "the sound is not base64 of 16-bit samples".into() }
        );
        let long = format!(r#"{{"id":5,"error":"{}"}}"#, "x".repeat(500));
        assert!(matches!(heard(&long), Heard::Failed { why, .. } if why.len() == 200));
        // What is not the protocol is nothing.
        for other in [
            "",
            "transcribe: loading",
            "[1]",
            r#"{"ready":false}"#,
            r#"{"text":"no id"}"#,
            r#"{"id":"one","text":"x"}"#,
            r#"{"id":1}"#,
            r#"{"id":1,"turn":"soon"}"#,
            r#"{"id":1,"final":7}"#,
        ] {
            assert_eq!(heard(other), Heard::Other, "{other}");
        }
    }
}
