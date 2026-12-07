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

use std::io::{BufRead, Read, Write};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use serde_json::{Value, json};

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
            Some(_) => say(&json!({"id": id, "status": 404, "data": "{\"error\":{\"message\":\"File Not Found\"}}"})),
            None => {}
        }
    }
}
