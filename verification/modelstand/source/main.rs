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
//!   hands it), maps it as the engine does, and says in every answer how
//!   many bytes it has and their sum: a script sees that the model the
//!   engine got is the one that was fetched, or that came with the system.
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
//!   (`/v1/audio/speech`), it says the text in the tests' voice
//!   (`verification/testvoice`: text said in a code of pitches), and
//!   sends the sound as the engine does (base64). A text that begins
//!   `refuse` is refused, one that begins `slowly` takes three seconds
//!   (for a script to stop it in), and one that begins `leave` ends the
//!   engine.
//!
//! Started as the listener is (`models.listener=/system/bin/modelstand`:
//! without `--host`), it speaks as the listener does (Veda's patch of
//! transcribe.cpp; `models::speech`) and hears what the tests' voice
//! says, as it is said, all of it settled. A speaker has finished once a
//! sentence is over that ends in a full stop, a question mark or an
//! exclamation mark, and has surely not before. Any other sound has no
//! words, and sound that is none is an error, as the listener's.

use std::io::{BufRead, Read, Write};
use std::os::fd::AsRawFd;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use audio::resample::Resampler;
use base64ct::{Base64, Encoding};
use serde_json::{Value, json};

/// The type the engine gives the voice's sound, its rate, and about its
/// loudest sample.
const VOICE_SOUND: &str = "audio/pcm;rate=24000;encoding=signed-int;bits=16";
const VOICE_RATE: u32 = 24_000;
const VOICE_PEAK: f32 = 8000.0;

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

/// The voice: says the text `body` asks for.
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
    let (mut said, mut rest) = (Vec::new(), text);
    while !rest.is_empty() {
        let (part, after) = rest.split_at(rest.floor_char_boundary(testvoice::TEXT_BYTES));
        said.extend(testvoice::say(part, VOICE_PEAK));
        rest = after;
    }
    let sound = Resampler::process_all(testvoice::RATE, VOICE_RATE, 1, &said);
    let bytes: Vec<u8> = sound.iter().flat_map(|s| s.to_le_bytes()).collect();
    say(&json!({"id": id, "status": 200, "type": VOICE_SOUND, "data64": Base64::encode_string(&bytes)}));
}

/// A speaker the listener hears.
struct Speaker {
    id: u64,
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
            open = Some(Speaker { id, voice: testvoice::Reader::new(), told: String::new() });
            continue;
        }
        let Some(speaker) = open.as_mut().filter(|speaker| speaker.id == id) else { continue };
        if let Some(sound) = asked.get("sound").and_then(Value::as_str) {
            match Base64::decode_vec(sound) {
                Ok(bytes) if bytes.len() % 2 == 0 => {
                    let sound: Vec<i16> = bytes.as_chunks::<2>().0.iter().map(|s| i16::from_le_bytes(*s)).collect();
                    speaker.voice.hear(&sound);
                    let text = speaker.voice.text();
                    if text != speaker.told {
                        say(&json!({"id": id, "text": text, "settled": text.len()}));
                        speaker.told = text;
                    }
                }
                _ => {
                    say(&json!({"id": id, "error": "the sound is not base64 of 16-bit samples"}));
                    open = None;
                }
            }
        } else if flag("pause") {
            let finished = !speaker.voice.midway() && speaker.voice.text().ends_with(['.', '?', '!']);
            say(&json!({"id": id, "turn": if finished { 0.9 } else { 0.01 }, "whole": speaker.voice.text()}));
        } else if flag("end") {
            say(&json!({"id": id, "final": speaker.voice.text()}));
            open = None;
        } else if flag("cancel") {
            open = None;
        }
    }
}

/// All of the file at `path`, taken as the engine takes a model: read, as
/// it does what the file says of itself, and mapped, as it does the rest,
/// which is then the very memory the service handed over. They are to be
/// the same.
fn taken(path: &str) -> std::io::Result<&'static [u8]> {
    let mut file = std::fs::File::open(path)?;
    let mut read = Vec::new();
    file.read_to_end(&mut read)?;
    // SAFETY: a new mapping, where the system has room for it, which is
    // never unmapped.
    let at =
        unsafe { libc::mmap(std::ptr::null_mut(), read.len(), libc::PROT_READ, libc::MAP_SHARED, file.as_raw_fd(), 0) };
    if at == libc::MAP_FAILED {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the mapping has as many bytes, and nobody writes a model that
    // is whole.
    let mapped: &'static [u8] = unsafe { std::slice::from_raw_parts(at.cast(), read.len()) };
    if mapped != read {
        return Err(std::io::Error::other("what is mapped is not what is read"));
    }
    Ok(mapped)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let after = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let take = |path: String| {
        taken(&path).unwrap_or_else(|e| {
            eprintln!("modelstand: {path} cannot be read: {e}");
            std::process::exit(1);
        })
    };
    // The model it is given: all of it is taken, as the engine has all of
    // it.
    let Some(model) = after("--model").map(take) else {
        eprintln!("modelstand: no --model");
        std::process::exit(1);
    };
    let sum = model.iter().fold(0u32, |sum, &b| sum.wrapping_mul(31).wrapping_add(u32::from(b)));
    let model = format!("model of {} bytes, sum {sum:08x}", model.len());
    // And what goes with it: the listener's judge of a turn's end.
    after("--turn").map(take);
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
