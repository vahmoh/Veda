// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `modelstand` — a stand-in for the engine that runs language models,
//! for the scripts that check the models service, the `model` command and
//! the agent's conversations with a model on this computer without a
//! model (`models.engine=/system/bin/modelstand`; documentation/MODELS.md).
//!
//! It is started as the engine is and speaks as the engine does (Veda's
//! patch of llama.cpp: one JSON object a line on its standard input and
//! output; `models::wire`), and answers by rule, so that what a script
//! sees is the same every time:
//!
//! - It reads the model it is given (`--model`, the memory the service
//!   hands it) and says in every answer how many bytes it read and their
//!   sum: a script sees that the model the engine got is the one that was
//!   fetched.
//! - `/health` is answered `ok`; any other path but a conversation's is
//!   not found.
//! - A conversation is answered, a few words at a time, with what its
//!   last message said. Where that message is the person's and begins
//!   with a line in square brackets, the line is the computer's (the
//!   agent puts the time and what is on the screen before what the
//!   person wrote): what follows it is what they said, and the answer
//!   says what the line was. One whose last message is the person's and begins
//!   `call NAME ARGUMENTS` (where the request offers tools) is answered
//!   with a call of the tool `NAME`; one that begins `think` thinks
//!   first; `slowly` takes a second between words, for a script to stop
//!   it in; `refuse` is refused as a request the engine cannot read; and
//!   `leave` ends the engine in the middle of its answer.
//! - A request is stopped when it is cancelled, and the engine ends when
//!   its input does.
//! - It is the voice too, as the engine is: asked for speech
//!   (`/v1/audio/speech`), it answers with sound that is no speech, a
//!   tenth of a second for each byte of the text, as the engine sends
//!   sound (base64). A text that begins `refuse` is refused, one that
//!   begins `slowly` takes three seconds (for a script to stop it in),
//!   and one that begins `leave` ends the engine.
//!
//! Started as the listener is (`models.listener=/system/bin/modelstand`:
//! without `--host`), it speaks as the listener does (Veda's patch of
//! transcribe.cpp; `models::speech`) and hears by rule: a word for every
//! whole second of sound it is sent (`one`, `one two`, ...), all but the
//! last of them settled; a speaker is judged to have finished once two
//! seconds were heard; and the end says the words with a full stop.
//! Sound that is none is an error, as the listener's. Where the sound is
//! a test's voice (`verification/testvoice`: text said in a code of
//! pitches), it hears what that voice says instead, as it is said, all of
//! it settled; such a speaker has finished once a sentence is over that
//! ends in a full stop, a question mark or an exclamation mark; and the
//! end says the text as it was said.

use std::io::{BufRead, Read, Write};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use base64ct::{Base64, Encoding};
use serde_json::{Value, json};

/// The type the engine gives the voice's sound, and its rate.
const VOICE_SOUND: &str = "audio/pcm;rate=24000;encoding=signed-int;bits=16";
const VOICE_RATE: usize = 24_000;
/// The rate of the sound the listener is sent.
const HEARING_RATE: usize = 16_000;
/// The words the listener hears, one for each second of sound.
const WORDS: [&str; 10] = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"];

/// Says one line of the protocol.
fn say(line: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// One object of a streamed answer, as server-sent events carry it.
fn event(id: u64, object: &Value) {
    say(&json!({"id": id, "status": 200, "chunk": format!("data: {object}\n\n")}));
}

fn delta(id: u64, delta: Value, finish: Option<&str>) {
    event(
        id,
        &json!({
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
        }),
    );
}

/// The text of a message: what it says, or the text parts of it.
fn text(message: &Value) -> String {
    match message.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => {
            parts.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join(" ")
        }
        _ => String::new(),
    }
}

/// Whether request `id` was cancelled, or the input ended, since the last
/// look. Other requests that came meanwhile are answered as busy: the
/// stand-in, like the engine as the service starts it, answers one at a
/// time.
fn stopped(id: u64, lines: &Receiver<String>) -> bool {
    loop {
        match lines.try_recv() {
            Ok(line) => {
                let Ok(asked) = serde_json::from_str::<Value>(&line) else { continue };
                let of = asked.get("id").and_then(Value::as_u64);
                if of == Some(id) && asked.get("cancel").and_then(Value::as_bool) == Some(true) {
                    return true;
                }
                if let (Some(other), true) = (of, asked.get("path").is_some()) {
                    say(&json!({"id": other, "status": 503, "data": "{\"error\":{\"message\":\"busy\"}}"}));
                }
            }
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => std::process::exit(0),
        }
    }
}

fn converse(id: u64, body: &Value, model: &str, lines: &Receiver<String>) {
    let messages = body.get("messages").and_then(Value::as_array).cloned().unwrap_or_default();
    let Some(last) = messages.last() else {
        say(&json!({"id": id, "status": 400, "data": "{\"error\":{\"message\":\"no messages\"}}"}));
        return;
    };
    let role = last.get("role").and_then(Value::as_str).unwrap_or_default();
    let whole = text(last);
    // The computer's line before what the person wrote, and what they wrote.
    let (moment, said) = match whole.strip_prefix('[').and_then(|rest| rest.split_once("]\n")) {
        Some((moment, said)) if role == "user" => (Some(moment), said),
        _ => (None, whole.as_str()),
    };
    let tools = body.get("tools").and_then(Value::as_array).is_some_and(|t| !t.is_empty());
    if said.starts_with("refuse") {
        say(&json!({"id": id, "status": 400, "data": "{\"error\":{\"message\":\"the stand-in refuses this\"}}"}));
        return;
    }
    delta(id, json!({"role": "assistant", "content": null}), None);
    if let (true, "user", Some(call)) = (tools, role, said.strip_prefix("call ")) {
        let (name, arguments) = call.split_once(' ').unwrap_or((call, "{}"));
        let call = json!({
            "index": 0, "id": format!("call_{id}"), "type": "function",
            "function": {"name": name, "arguments": arguments},
        });
        delta(id, json!({"tool_calls": [call]}), None);
        delta(id, json!({}), Some("tool_calls"));
    } else {
        if said.starts_with("think") {
            delta(id, json!({"reasoning_content": "The stand-in thinks. "}), None);
        }
        let answer = match role {
            "tool" => format!("The tool said: {said}"),
            _ => {
                let moment = moment.map(|moment| format!("; it was {moment}")).unwrap_or_default();
                format!("You said: {said} [{} messages; {model}{moment}]", messages.len())
            }
        };
        let slowly = said.starts_with("slowly");
        for (i, word) in answer.split_inclusive(' ').enumerate() {
            // A request that is stopped ends as one that is answered
            // does, as the engine's.
            if stopped(id, lines) {
                say(&json!({"id": id, "done": true}));
                return;
            }
            if said.starts_with("leave") && i == 2 {
                std::process::exit(3);
            }
            delta(id, json!({"content": word}), None);
            if slowly {
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        delta(id, json!({}), Some("stop"));
    }
    event(
        id,
        &json!({
            "object": "chat.completion.chunk", "choices": [],
            "usage": {"prompt_tokens": messages.len(), "completion_tokens": 7, "total_tokens": messages.len() + 7},
            "timings": {"predicted_n": 7, "predicted_per_second": 70.0},
        }),
    );
    say(&json!({"id": id, "status": 200, "chunk": "data: [DONE]\n\n"}));
    say(&json!({"id": id, "done": true}));
}

/// The voice: sound for the text `body` asks for, a tenth of a second a
/// byte, each sample the byte it stands for.
fn speak(id: u64, body: &Value, lines: &Receiver<String>) {
    let text = body.get("input").and_then(Value::as_str).unwrap_or_default();
    if text.is_empty() || text.starts_with("refuse") {
        say(
            &json!({"id": id, "status": 400, "data": "{\"error\":{\"message\":\"the stand-in says nothing of this\"}}"}),
        );
        return;
    }
    if text.starts_with("leave") {
        std::process::exit(3);
    }
    if text.starts_with("slowly") {
        for _ in 0..30 {
            if stopped(id, lines) {
                say(&json!({"id": id, "status": 499, "data": "{\"error\":{\"message\":\"stopped\"}}"}));
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let mut sound = Vec::with_capacity(text.len() * VOICE_RATE / 10 * 2);
    for byte in text.bytes() {
        for _ in 0..VOICE_RATE / 10 {
            sound.extend_from_slice(&(i16::from(byte) * 64).to_le_bytes());
        }
    }
    say(&json!({"id": id, "status": 200, "type": VOICE_SOUND, "data64": Base64::encode_string(&sound)}));
}

/// The words for `samples` samples of sound, and how many of their bytes
/// are settled: all but the last word.
fn words(samples: usize) -> (String, usize) {
    let heard: Vec<&str> = WORDS.iter().copied().take(samples / HEARING_RATE).collect();
    let settled = heard.len().checked_sub(1).map_or(0, |all_but_one| heard[..all_but_one].join(" ").len());
    (heard.join(" "), settled)
}

/// A speaker the listener hears: the samples it was sent, and what a
/// test's voice says in them.
struct Speaker {
    id: u64,
    samples: usize,
    voice: testvoice::Reader,
    /// What it last said the voice says.
    told: String,
}

/// The listener: hears by rule what it is sent, until its input ends.
fn listen() {
    say(&json!({"ready": true}));
    let mut open: Option<Speaker> = None;
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(asked) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = asked.get("id").and_then(Value::as_u64) else { continue };
        let flag = |name: &str| asked.get(name).and_then(Value::as_bool) == Some(true);
        if flag("listen") {
            open = Some(Speaker { id, samples: 0, voice: testvoice::Reader::new(), told: String::new() });
            continue;
        }
        let Some(speaker) = open.as_mut().filter(|speaker| speaker.id == id) else { continue };
        if let Some(sound) = asked.get("sound").and_then(Value::as_str) {
            match Base64::decode_vec(sound) {
                Ok(bytes) if bytes.len() % 2 == 0 => {
                    let before = speaker.samples;
                    speaker.samples += bytes.len() / 2;
                    let sound: Vec<i16> = bytes.as_chunks::<2>().0.iter().map(|s| i16::from_le_bytes(*s)).collect();
                    speaker.voice.hear(&sound);
                    if speaker.voice.heard() {
                        // A test's voice: what it says, as it says it.
                        let text = speaker.voice.text();
                        if text != speaker.told {
                            say(&json!({"id": id, "text": text, "settled": text.len()}));
                            speaker.told = text;
                        }
                    } else if speaker.samples / HEARING_RATE > before / HEARING_RATE {
                        let (text, settled) = words(speaker.samples);
                        say(&json!({"id": id, "text": text, "settled": settled}));
                    }
                }
                _ => {
                    say(&json!({"id": id, "error": "the sound is not base64 of 16-bit samples"}));
                    open = None;
                }
            }
        } else if flag("pause") {
            let finished = if speaker.voice.heard() {
                !speaker.voice.midway() && speaker.voice.text().ends_with(['.', '?', '!'])
            } else {
                speaker.samples >= 2 * HEARING_RATE
            };
            say(&json!({"id": id, "turn": if finished { 0.9 } else { 0.1 }}));
        } else if flag("end") {
            let text = if speaker.voice.heard() {
                speaker.voice.text()
            } else {
                let (text, _) = words(speaker.samples);
                if text.is_empty() { text } else { format!("{text}.") }
            };
            say(&json!({"id": id, "final": text}));
            open = None;
        } else if flag("cancel") {
            open = None;
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let after = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    // The model it is given: all of it is read, as the engine maps all of
    // it.
    let model = match after("--model") {
        Some(path) => {
            let mut bytes = Vec::new();
            match std::fs::File::open(&path).and_then(|mut file| file.read_to_end(&mut bytes)) {
                Ok(_) => {
                    let sum = bytes.iter().fold(0u32, |sum, &b| sum.wrapping_mul(31).wrapping_add(u32::from(b)));
                    format!("model of {} bytes, sum {sum:08x}", bytes.len())
                }
                Err(e) => {
                    eprintln!("modelstand: {path} cannot be read: {e}");
                    std::process::exit(1);
                }
            }
        }
        None => {
            eprintln!("modelstand: no --model");
            std::process::exit(1);
        }
    };
    // Started without the engine's way of being talked to, it is the
    // listener.
    if after("--host").is_none() {
        eprintln!("modelstand: the listener, with a {model}");
        return listen();
    }
    eprintln!("modelstand: {model}; room for {} tokens", after("--ctx-size").unwrap_or_default());
    let (heard, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if heard.send(line).is_err() {
                return;
            }
        }
    });
    // The end of the input ends the engine.
    while let Ok(line) = lines.recv() {
        let Ok(asked) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = asked.get("id").and_then(Value::as_u64) else { continue };
        match asked.get("path").and_then(Value::as_str) {
            Some("/health") => say(&json!({"id": id, "status": 200, "data": "{\"status\":\"ok\"}"})),
            Some("/v1/chat/completions") => converse(id, asked.get("body").unwrap_or(&Value::Null), &model, &lines),
            Some("/v1/audio/speech") => speak(id, asked.get("body").unwrap_or(&Value::Null), &lines),
            Some(_) => say(&json!({"id": id, "status": 404, "data": "{\"error\":{\"message\":\"File Not Found\"}}"})),
            None => {}
        }
    }
}
