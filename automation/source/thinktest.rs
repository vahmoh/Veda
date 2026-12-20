// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Stand-ins for the language model services the agent may think with
//! (Anthropic's and OpenAI's; `agent::think`): offline, free and
//! deterministic.
//!
//! The host web server answers for them under `/v1/` ([`answer`]); the
//! agent in Veda is pointed at it with `agent.anthropic=http://{web}` or
//! `agent.openai=http://{web}`, and sends the word "test" in place of a
//! key (a real key never goes anywhere but to its service). Each speaks
//! its service's protocol, an answer as a stream of events, and is as
//! strict about what it is sent as the service is, so that a request the
//! service would refuse fails a test here:
//!
//! * **Anthropic** (`POST /v1/messages`): the key and the version of the
//!   API in the headers; no way of choosing words (`temperature` and its
//!   like); turns that alternate, beginning and ending with the user's;
//!   what came of every call in the turn right after it; and what a model
//!   thought given back only in the conversation it was thought in. Every
//!   answer here begins with such a thought, whose signature is made of
//!   the instructions, the functions and the turns before it ([`bound`]):
//!   one given back after any of those changed is refused, in the
//!   service's words.
//! * **OpenAI** (`POST /v1/chat/completions`): the key; `messages` with
//!   roles and nothing else in them; what came of a call after the turn
//!   that called.
//! * **The models** (`GET /v1/models`), in the form of whichever service
//!   the key's header is of.
//!
//! What they answer goes by what the user wrote last:
//!
//! * `call NAME ARGUMENTS` is answered with a call of that function, the
//!   arguments as written (cut off or not);
//! * after what came of a call, with `The tool said: …` (`The tool
//!   failed: …` for one that was not run);
//! * `slowly …` with a word a second, for a script to stop it in;
//! * `refuse …` with a refusal of the model's, `long …` with an answer cut
//!   short, `status N …` with that status in place of an answer;
//! * `mistrust …` (Anthropic) refuses a conversation that gives thoughts
//!   back, as the service does one it does not take for the same;
//! * anything else with `You said: … [N messages; MODEL; it was MOMENT]`,
//!   the moment being the computer's line before what the user wrote (the
//!   time, and what was on the screen), where there is one.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use serde_json::{Value, json};

/// The paths the stand-ins answer for.
pub const PREFIX: &[u8] = b"/v1/";
/// The key a stand-in is sent.
const KEY: &str = "test";
/// The version of Anthropic's API the stand-in speaks.
const VERSION: &str = "2026-10-21";
/// The most of a request that is read.
const REQUEST_BYTES: usize = 8 << 20;

/// What a stand-in answers: a status, the kind of its body, and the body
/// in parts, each after a wait.
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub kind: &'static str,
    pub parts: Vec<(Duration, String)>,
}

impl Answer {
    /// A refusal, as both services word one.
    fn refusal(status: u16, kind: &str, message: &str) -> Answer {
        let body = json!({ "type": "error", "error": { "type": kind, "message": message } });
        Answer { status, kind: "application/json", parts: vec![(Duration::ZERO, body.to_string())] }
    }

    fn json(body: &Value) -> Answer {
        Answer { status: 200, kind: "application/json", parts: vec![(Duration::ZERO, body.to_string())] }
    }

    /// The whole body, for a test.
    #[cfg(test)]
    fn text(&self) -> String {
        self.parts.iter().map(|(_, part)| part.as_str()).collect()
    }
}

/// The value of header `name` in a request's head.
fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim().eq_ignore_ascii_case(name).then_some(value.trim())
    })
}

/// Answers the request whose head (and perhaps some of its body) is in
/// `read`, on `stream`.
pub fn answer(read: &[u8], stream: &mut TcpStream) {
    let Some(end) = read.windows(4).position(|w| w == b"\r\n\r\n") else { return };
    let head = String::from_utf8_lossy(&read[..end]).into_owned();
    let mut body = read[end + 4..].to_vec();
    let length = header(&head, "content-length").and_then(|l| l.parse::<usize>().ok()).unwrap_or(0);
    if length > REQUEST_BYTES {
        return;
    }
    let mut buf = [0u8; 8192];
    while body.len() < length {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => body.extend_from_slice(&buf[..n]),
        }
    }
    let answer = respond(&head, &body);
    let reason = if answer.status == 200 { "OK" } else { "Refused" };
    let head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        answer.status, answer.kind
    );
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    for (wait, part) in &answer.parts {
        std::thread::sleep(*wait);
        // Whoever asked may have stopped listening: the answer ends there.
        if write!(stream, "{:x}\r\n{part}\r\n", part.len()).and_then(|()| stream.flush()).is_err() {
            return;
        }
    }
    let _ = stream.write_all(b"0\r\n\r\n");
}

/// What a stand-in answers to a request.
pub fn respond(head: &str, body: &[u8]) -> Answer {
    let mut line = head.lines().next().unwrap_or_default().split(' ');
    let (method, path) = (line.next().unwrap_or_default(), line.next().unwrap_or_default());
    let path = path.split('?').next().unwrap_or_default();
    match (method, path) {
        ("POST", "/v1/messages") => anthropic(head, body),
        ("POST", "/v1/chat/completions") => openai(head, body),
        ("GET", "/v1/models") => models(head),
        _ => Answer::refusal(404, "not_found_error", "there is nothing at this address"),
    }
}

fn models(head: &str) -> Answer {
    if let Some(key) = header(head, "x-api-key") {
        if key != KEY {
            return Answer::refusal(401, "authentication_error", "invalid x-api-key");
        }
        return Answer::json(&json!({ "data": [
            { "type": "model", "id": "claude-haiku-5-5", "display_name": "Claude Haiku 5.5" },
            { "type": "model", "id": "claude-sonnet-5-5", "display_name": "Claude Sonnet 5.5" },
            { "type": "model", "id": "claude-opus-5-5", "display_name": "Claude Opus 5.5" },
        ], "has_more": false }));
    }
    if header(head, "authorization") != Some("Bearer test") {
        return Answer::refusal(401, "invalid_request_error", "Incorrect API key provided");
    }
    Answer::json(&json!({ "object": "list", "data": [
        { "id": "gpt-5-mini", "object": "model" }, { "id": "whisper-1", "object": "model" },
        { "id": "gpt-4.1-mini", "object": "model" }, { "id": "text-embedding-3-small", "object": "model" },
    ] }))
}

/// What the stand-ins do with what the user wrote last.
#[derive(Debug, PartialEq)]
enum Rule {
    /// A call of this function, with these arguments as written.
    Call(String, String),
    /// These words; a word a second if `slowly`.
    Say {
        words: String,
        slowly: bool,
    },
    Refuse,
    /// These words, and then no room for more.
    Cut(String),
    Status(u16),
}

/// The rule for a turn: `text` is what the user's last turn reads,
/// `result` what came of a call if that is what the turn ends with, and
/// whether the function was not run.
fn rule(text: &str, result: Option<(&str, bool)>, tools: bool, messages: usize, model: &str) -> Rule {
    let (moment, said) = words(text);
    if let Some((content, failed)) = result {
        let how = if failed { "The tool failed" } else { "The tool said" };
        return Rule::Say { words: format!("{how}: {content}"), slowly: false };
    }
    if let (true, Some(call)) = (tools, said.strip_prefix("call ")) {
        let (name, arguments) = call.split_once(' ').unwrap_or((call, "{}"));
        return Rule::Call(name.to_string(), arguments.to_string());
    }
    if said.starts_with("refuse") {
        return Rule::Refuse;
    }
    if said.starts_with("long") {
        return Rule::Cut(String::from("This answer goes on and"));
    }
    if let Some(status) = said.strip_prefix("status ").and_then(|s| s.split(' ').next()?.parse().ok()) {
        return Rule::Status(status);
    }
    let moment = moment.map(|moment| format!("; it was {moment}")).unwrap_or_default();
    Rule::Say {
        words: format!("You said: {said} [{messages} messages; {model}{moment}]"),
        slowly: said.starts_with("slowly"),
    }
}

/// The computer's line before what the user wrote (`[the time. what is
/// on the screen]`), if there is one, and what they wrote, without that
/// line and any other of the computer's after it.
fn words(text: &str) -> (Option<&str>, &str) {
    let (mut moment, mut text) = (None, text);
    while let Some((line, rest)) = text.split_once('\n') {
        let Some(inner) = line.strip_prefix('[').and_then(|line| line.strip_suffix(']')) else { break };
        moment = moment.or(Some(inner));
        text = rest;
    }
    (moment, text)
}

/// A status in place of an answer, as a service words it.
fn status(status: u16) -> Answer {
    let (kind, message) = match status {
        401 => ("authentication_error", "invalid x-api-key"),
        404 => ("not_found_error", "model: the stand-in has no such model"),
        429 => ("rate_limit_error", "This request would exceed your rate limit."),
        400 => ("invalid_request_error", "Your credit balance is too low to access the API."),
        _ => ("overloaded_error", "Overloaded"),
    };
    Answer::refusal(status, kind, message)
}

/// The words of an answer in the pieces they are sent in, each with the
/// wait before it.
fn pieces(words: &str, slowly: bool) -> Vec<(Duration, String)> {
    let wait = if slowly { Duration::from_secs(1) } else { Duration::ZERO };
    words.split_inclusive(' ').map(|word| (wait, word.to_string())).collect()
}

/// Hashes text (FNV-1a).
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// A turn without what a model thought in it: thoughts given back are
/// not part of what later thoughts are bound to, so that all of them may
/// be left out.
fn without_thoughts(message: &Value) -> Value {
    let mut message = message.clone();
    if let Some(blocks) = message.get_mut("content").and_then(Value::as_array_mut) {
        blocks.retain(|b| !matches!(b["type"].as_str(), Some("thinking" | "redacted_thinking")));
    }
    message
}

/// The signature of a thought thought after `before`, with these
/// instructions and functions: what the conversation was then.
fn bound(request: &Value, before: &[Value]) -> String {
    let mut names: Vec<&str> =
        request["tools"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str()).collect();
    names.sort_unstable();
    let turns: Vec<Value> = before.iter().map(without_thoughts).collect();
    let conversation = json!({ "system": request["system"], "tools": names, "messages": turns });
    format!("stand-in-{:016x}", hash(&conversation.to_string()))
}

/// What is wrong with a request to Anthropic's stand-in, in the service's
/// words, if anything.
fn anthropic_flaw(head: &str, request: &Value) -> Option<String> {
    let wrong = |what: &str| Some(what.to_string());
    if header(head, "anthropic-version") != Some(VERSION) {
        return wrong("anthropic-version: the stand-in speaks 2026-10-21");
    }
    if request["model"].as_str().is_none_or(str::is_empty) || !request["max_tokens"].is_u64() {
        return wrong("model and max_tokens: required");
    }
    if request["stream"] != true {
        return wrong("stream: the stand-in answers as a stream");
    }
    for sampling in ["temperature", "top_p", "top_k"] {
        if request.get(sampling).is_some() {
            return Some(format!("{sampling}: Extra inputs are not permitted"));
        }
    }
    if request.get("fallbacks").is_some() && header(head, "anthropic-beta").is_none() {
        return wrong("fallbacks: Extra inputs are not permitted");
    }
    if request.get("system").is_some_and(|s| !s.is_string()) {
        return wrong("system: the stand-in takes text");
    }
    for tool in request["tools"].as_array().into_iter().flatten() {
        if tool["name"].as_str().is_none() || !tool["input_schema"].is_object() {
            return wrong("tools: each needs a name and an input_schema");
        }
    }
    let Some(messages) = request["messages"].as_array().filter(|m| !m.is_empty()) else {
        return wrong("messages: at least one message is required");
    };
    let mut called: Vec<&str> = Vec::new();
    for (at, message) in messages.iter().enumerate() {
        let role = if at % 2 == 0 { "user" } else { "assistant" };
        if message["role"] != role {
            return Some(format!("messages.{at}: roles must alternate between \"user\" and \"assistant\""));
        }
        let Some(blocks) = message["content"].as_array().filter(|b| !b.is_empty()) else {
            return Some(format!("messages.{at}: content must be blocks, and at least one"));
        };
        // What came of the calls of the turn before leads this one.
        let results: Vec<&str> = blocks
            .iter()
            .take_while(|b| b["type"] == "tool_result")
            .filter_map(|b| b["tool_use_id"].as_str())
            .collect();
        if called.iter().any(|id| !results.contains(id)) || results.iter().any(|id| !called.contains(id)) {
            return Some(format!(
                "messages.{at}: `tool_use` ids were found without `tool_result` blocks immediately after"
            ));
        }
        called.clear();
        for (index, block) in blocks.iter().enumerate() {
            let place = format!("messages.{at}.content.{index}");
            match (role, block["type"].as_str().unwrap_or_default()) {
                (_, "text") if block["text"].as_str().is_some_and(|t| !t.trim().is_empty()) => {}
                (_, "text") => return Some(format!("{place}: text content blocks must be non-empty")),
                ("user", "tool_result") if index < results.len() => {}
                ("assistant", "tool_use") => match (block["id"].as_str(), block["name"].as_str()) {
                    (Some(id), Some(_)) if block["input"].is_object() => called.push(id),
                    _ => return Some(format!("{place}: a `tool_use` block needs an id, a name and an input")),
                },
                ("assistant", "thinking") => {
                    if block["signature"] != bound(request, &messages[..at]).as_str() {
                        return Some(format!(
                            "{place}: Invalid `signature` in `thinking` block. The block is bound to a different \
                             conversation. Remove the block."
                        ));
                    }
                }
                ("assistant", "redacted_thinking" | "fallback") => {}
                (_, kind) => return Some(format!("{place}: a block of type `{kind}` does not belong here")),
            }
        }
    }
    if messages.len() % 2 == 0 {
        return wrong("messages: the conversation must end with a turn of the user's");
    }
    None
}

/// One event of Anthropic's, as it is sent.
fn event(data: &Value) -> String {
    format!("event: {}\ndata: {data}\n\n", data["type"].as_str().unwrap_or_default())
}

fn anthropic(head: &str, body: &[u8]) -> Answer {
    if header(head, "x-api-key") != Some(KEY) {
        return Answer::refusal(401, "authentication_error", "invalid x-api-key");
    }
    let Ok(request) = serde_json::from_slice::<Value>(body) else {
        return Answer::refusal(400, "invalid_request_error", "the request is not JSON");
    };
    if let Some(flaw) = anthropic_flaw(head, &request) {
        return Answer::refusal(400, "invalid_request_error", &flaw);
    }
    let messages = request["messages"].as_array().map_or(&[][..], Vec::as_slice);
    let last = messages.last().and_then(|m| m["content"].as_array()).map_or(&[][..], Vec::as_slice);
    let text = last.iter().rev().find_map(|b| b["text"].as_str()).unwrap_or_default();
    let said = words(text).1;
    let result = last
        .last()
        .filter(|b| b["type"] == "tool_result")
        .map(|b| (b["content"].as_str().unwrap_or_default(), b["is_error"] == true));
    let thoughts = messages.iter().flat_map(|m| m["content"].as_array().into_iter().flatten());
    if said.starts_with("mistrust") && thoughts.filter(|b| b["type"] == "thinking").count() > 0 {
        let flaw = "messages.1.content.0: Invalid `signature` in `thinking` block. The block is bound to a \
                    different conversation. Remove the block.";
        return Answer::refusal(400, "invalid_request_error", flaw);
    }
    let model = request["model"].as_str().unwrap_or_default();
    let tools = request["tools"].as_array().is_some_and(|t| !t.is_empty());
    let rule = rule(text, result, tools, messages.len(), model);
    if let Rule::Status(code) = rule {
        return status(code);
    }
    let now = |data: Value| (Duration::ZERO, event(&data));
    let usage =
        json!({ "input_tokens": body.len() / 4, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0 });
    let mut parts = vec![now(json!({ "type": "message_start", "message": {
        "id": "msg_stand_in", "type": "message", "role": "assistant", "model": model, "content": [], "usage": usage } }))];
    // Every answer begins with a thought, of which only its signature
    // comes: bound to the conversation as it was sent.
    parts.push(now(json!({ "type": "content_block_start", "index": 0,
        "content_block": { "type": "thinking", "thinking": "", "signature": "" } })));
    parts.push(now(json!({ "type": "content_block_delta", "index": 0,
        "delta": { "type": "signature_delta", "signature": bound(&request, messages) } })));
    parts.push(now(json!({ "type": "content_block_stop", "index": 0 })));
    parts.push(now(json!({ "type": "ping" })));
    let text = |parts: &mut Vec<(Duration, String)>, words: &str, slowly: bool| {
        parts.push(now(
            json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "text", "text": "" } }),
        ));
        for (wait, piece) in pieces(words, slowly) {
            let delta =
                json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": piece } });
            parts.push((wait, event(&delta)));
        }
        parts.push(now(json!({ "type": "content_block_stop", "index": 1 })));
    };
    let reason = match &rule {
        Rule::Say { words, slowly } => {
            text(&mut parts, words, *slowly);
            "end_turn"
        }
        Rule::Cut(words) => {
            text(&mut parts, words, false);
            "max_tokens"
        }
        Rule::Refuse => "refusal",
        Rule::Call(name, arguments) => {
            text(&mut parts, "One moment.", false);
            let id = format!("toolu_stand_in_{}", messages.len());
            parts.push(now(json!({ "type": "content_block_start", "index": 2,
                "content_block": { "type": "tool_use", "id": id, "name": name, "input": {} } })));
            // The arguments as they were written, in two pieces.
            let half = (0..=arguments.len() / 2).rev().find(|at| arguments.is_char_boundary(*at)).unwrap_or(0);
            for piece in [&arguments[..half], &arguments[half..]] {
                parts.push(now(json!({ "type": "content_block_delta", "index": 2,
                    "delta": { "type": "input_json_delta", "partial_json": piece } })));
            }
            parts.push(now(json!({ "type": "content_block_stop", "index": 2 })));
            "tool_use"
        }
        Rule::Status(_) => "end_turn",
    };
    parts.push(now(
        json!({ "type": "message_delta", "delta": { "stop_reason": reason }, "usage": { "output_tokens": 9 } }),
    ));
    parts.push(now(json!({ "type": "message_stop" })));
    Answer { status: 200, kind: "text/event-stream", parts }
}

/// What is wrong with a request to OpenAI's stand-in, if anything.
fn openai_flaw(request: &Value) -> Option<String> {
    let wrong = |what: &str| Some(what.to_string());
    if request["model"].as_str().is_none_or(str::is_empty) {
        return wrong("you must provide a model parameter");
    }
    if request["stream"] != true {
        return wrong("stream: the stand-in answers as a stream");
    }
    for sampling in ["temperature", "top_p", "max_tokens"] {
        if request.get(sampling).is_some() {
            return Some(format!("Unsupported parameter: '{sampling}'"));
        }
    }
    let Some(messages) = request["messages"].as_array().filter(|m| !m.is_empty()) else {
        return wrong("'messages' must contain at least one message");
    };
    let mut called: Vec<&str> = Vec::new();
    for (at, message) in messages.iter().enumerate() {
        let role = message["role"].as_str().unwrap_or_default();
        let known: &[&str] = match role {
            "system" | "user" => &["role", "content"],
            "assistant" => &["role", "content", "tool_calls"],
            "tool" => &["role", "content", "tool_call_id"],
            _ => return Some(format!("messages[{at}].role: '{role}' is not one of the roles")),
        };
        if let Some(extra) = message.as_object().and_then(|m| m.keys().find(|k| !known.contains(&k.as_str()))) {
            return Some(format!("Unrecognized request argument supplied: messages[{at}].{extra}"));
        }
        match role {
            "tool" => {
                let id = message["tool_call_id"].as_str().unwrap_or_default();
                let Some(found) = called.iter().position(|c| *c == id) else {
                    return Some(format!(
                        "messages[{at}]: messages with role 'tool' must be a response to a preceding message with \
                         'tool_calls'"
                    ));
                };
                called.remove(found);
            }
            _ if !called.is_empty() => {
                return Some(format!(
                    "messages[{at}]: an assistant message with 'tool_calls' must be followed by tool messages \
                     responding to each 'tool_call_id'"
                ));
            }
            "assistant" => {
                called.extend(message["tool_calls"].as_array().into_iter().flatten().filter_map(|c| c["id"].as_str()))
            }
            _ => {}
        }
    }
    None
}

fn openai(head: &str, body: &[u8]) -> Answer {
    if header(head, "authorization") != Some("Bearer test") {
        return Answer::refusal(401, "invalid_request_error", "Incorrect API key provided");
    }
    let Ok(request) = serde_json::from_slice::<Value>(body) else {
        return Answer::refusal(400, "invalid_request_error", "the request is not JSON");
    };
    if let Some(flaw) = openai_flaw(&request) {
        return Answer::refusal(400, "invalid_request_error", &flaw);
    }
    let messages = request["messages"].as_array().map_or(&[][..], Vec::as_slice);
    let last = messages.last().unwrap_or(&Value::Null);
    let text = last["content"].as_str().unwrap_or_default();
    let result = (last["role"] == "tool").then(|| (text, text.contains("INVALID_JSON")));
    let model = request["model"].as_str().unwrap_or_default();
    let tools = request["tools"].as_array().is_some_and(|t| !t.is_empty());
    let rule = rule(text, result, tools, messages.len(), model);
    if let Rule::Status(code) = rule {
        return status(code);
    }
    let piece = |delta: Value, finish: Value| {
        let chunk = json!({ "id": "chatcmpl-stand-in", "object": "chat.completion.chunk", "model": model,
            "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }] });
        format!("data: {chunk}\n\n")
    };
    let mut parts = vec![(Duration::ZERO, piece(json!({ "role": "assistant", "content": "" }), Value::Null))];
    let finish = match &rule {
        Rule::Say { words, slowly } => {
            parts.extend(
                pieces(words, *slowly).into_iter().map(|(w, p)| (w, piece(json!({ "content": p }), Value::Null))),
            );
            "stop"
        }
        Rule::Cut(words) => {
            parts.push((Duration::ZERO, piece(json!({ "content": words }), Value::Null)));
            "length"
        }
        Rule::Refuse => "content_filter",
        Rule::Call(name, arguments) => {
            let id = format!("call_stand_in_{}", messages.len());
            let first = json!({ "tool_calls": [{ "index": 0, "id": id, "type": "function",
                "function": { "name": name, "arguments": "" } }] });
            parts.push((Duration::ZERO, piece(first, Value::Null)));
            let half = (0..=arguments.len() / 2).rev().find(|at| arguments.is_char_boundary(*at)).unwrap_or(0);
            for written in [&arguments[..half], &arguments[half..]] {
                let more = json!({ "tool_calls": [{ "index": 0, "function": { "arguments": written } }] });
                parts.push((Duration::ZERO, piece(more, Value::Null)));
            }
            "tool_calls"
        }
        Rule::Status(_) => "stop",
    };
    parts.push((Duration::ZERO, piece(json!({}), json!(finish))));
    let usage = json!({ "id": "chatcmpl-stand-in", "object": "chat.completion.chunk", "model": model, "choices": [],
        "usage": { "prompt_tokens": body.len() / 4, "completion_tokens": 9, "prompt_tokens_details": { "cached_tokens": 0 } } });
    parts.push((Duration::ZERO, format!("data: {usage}\n\n")));
    parts.push((Duration::ZERO, String::from("data: [DONE]\n\n")));
    Answer { status: 200, kind: "text/event-stream", parts }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANTHROPIC: &str = "POST /v1/messages HTTP/1.1\r\nx-api-key: test\r\nanthropic-version: 2026-10-21";
    const OPENAI: &str = "POST /v1/chat/completions HTTP/1.1\r\nAuthorization: Bearer test";

    fn tools() -> Value {
        json!([{ "name": "get_status", "description": "d", "input_schema": { "type": "object" } }])
    }

    fn asked(messages: Value) -> Value {
        json!({ "model": "claude-haiku-5-5", "max_tokens": 16000, "stream": true, "system": "Be brief.",
            "tools": tools(), "messages": messages })
    }

    /// The events of an answer, as values.
    fn events(answer: &Answer) -> Vec<Value> {
        assert_eq!((answer.status, answer.kind), (200, "text/event-stream"), "{}", answer.text());
        let text = answer.text();
        text.split("\n\n")
            .filter_map(|event| event.lines().find_map(|line| line.strip_prefix("data: ")))
            .filter_map(|data| serde_json::from_str(data).ok())
            .collect()
    }

    fn user(text: &str) -> Value {
        json!({ "role": "user", "content": [{ "type": "text", "text": text }] })
    }

    /// The signature of the thought an answer begins with.
    fn signature(answer: &Answer) -> String {
        let events = events(answer);
        let delta = events.iter().find(|e| e["delta"]["type"] == "signature_delta").unwrap();
        delta["delta"]["signature"].as_str().unwrap().to_string()
    }

    #[test]
    fn anthropics_stand_in_answers_by_what_was_written() {
        let request = asked(json!([user("[Sunday 20 December 2026, 18:02. Open windows: none.]\nHello there")]));
        let answer = respond(ANTHROPIC, request.to_string().as_bytes());
        let events = events(&answer);
        assert_eq!(events[0]["type"], "message_start");
        assert_eq!(events.last().unwrap()["type"], "message_stop");
        let said: String = events.iter().filter_map(|e| e["delta"]["text"].as_str()).collect();
        assert_eq!(
            said,
            "You said: Hello there [1 messages; claude-haiku-5-5; it was Sunday 20 December 2026, 18:02. Open \
             windows: none.]"
        );
        assert!(events.iter().any(|e| e["delta"]["stop_reason"] == "end_turn"));
        // A call, its arguments as they were written, in pieces.
        let request = asked(json!([user("call get_status {\"a\": 1, \"b\"")]));
        let events = self::events(&respond(ANTHROPIC, request.to_string().as_bytes()));
        let start = events.iter().find(|e| e["content_block"]["type"] == "tool_use").unwrap();
        assert_eq!(start["content_block"]["name"], "get_status");
        let written: String = events.iter().filter_map(|e| e["delta"]["partial_json"].as_str()).collect();
        assert_eq!(written, "{\"a\": 1, \"b\"");
        assert!(events.iter().any(|e| e["delta"]["stop_reason"] == "tool_use"));
        for (written, reason) in [("refuse this", "refusal"), ("long story", "max_tokens")] {
            let events = self::events(&respond(ANTHROPIC, asked(json!([user(written)])).to_string().as_bytes()));
            assert!(events.iter().any(|e| e["delta"]["stop_reason"] == reason), "{written}");
        }
        let refused = respond(ANTHROPIC, asked(json!([user("status 429 now")])).to_string().as_bytes());
        assert_eq!(refused.status, 429);
        assert!(refused.text().contains("rate_limit_error"));
        // A word a second.
        let slow = respond(ANTHROPIC, asked(json!([user("slowly now")])).to_string().as_bytes());
        assert!(slow.parts.iter().filter(|(wait, _)| *wait == Duration::from_secs(1)).count() >= 4);
    }

    #[test]
    fn a_thought_is_taken_back_in_its_own_conversation_alone() {
        let first = asked(json!([user("Hello")]));
        let thought = signature(&respond(ANTHROPIC, first.to_string().as_bytes()));
        let turn = |signature: &str| {
            json!({ "role": "assistant", "content": [
                { "type": "thinking", "thinking": "", "signature": signature },
                { "type": "text", "text": "You said: Hello" },
            ] })
        };
        // Given back with a turn after it: taken.
        let second = asked(json!([user("Hello"), turn(&thought), user("And again")]));
        assert_eq!(respond(ANTHROPIC, second.to_string().as_bytes()).status, 200);
        // The turn before it changed, or the instructions: refused, in the
        // service's words.
        let edited = asked(json!([user("Hello!"), turn(&thought), user("And again")]));
        let mut other = second.clone();
        other["system"] = json!("Be long.");
        for request in [edited, other] {
            let refused = respond(ANTHROPIC, request.to_string().as_bytes());
            assert_eq!(refused.status, 400);
            assert!(refused.text().contains("Invalid `signature` in `thinking` block"), "{}", refused.text());
        }
        // Without the thought, the changed conversation is taken.
        let mut bare = second.clone();
        bare["messages"][0] = user("Hello!");
        bare["messages"][1]["content"].as_array_mut().unwrap().remove(0);
        assert_eq!(respond(ANTHROPIC, bare.to_string().as_bytes()).status, 200);
        // A later thought is not bound to the earlier ones: all of them
        // may be left out.
        let third = asked(json!([user("Hello"), turn(&thought), user("And again")]));
        let later = signature(&respond(ANTHROPIC, third.to_string().as_bytes()));
        let mut kept = json!([user("Hello"), turn(&thought), user("And again"), turn(&later), user("More")]);
        assert_eq!(respond(ANTHROPIC, asked(kept.clone()).to_string().as_bytes()).status, 200);
        kept[1]["content"].as_array_mut().unwrap().remove(0);
        assert_eq!(respond(ANTHROPIC, asked(kept).to_string().as_bytes()).status, 200);
        // One that mistrusts a conversation refuses the thoughts in it.
        let mistrusted = asked(json!([user("Hello"), turn(&thought), user("mistrust this")]));
        assert_eq!(respond(ANTHROPIC, mistrusted.to_string().as_bytes()).status, 400);
    }

    #[test]
    fn anthropics_stand_in_is_as_strict_as_the_service() {
        let good = asked(json!([user("Hello")]));
        let refused = |head: &str, request: &Value| {
            let answer = respond(head, request.to_string().as_bytes());
            (answer.status, answer.text())
        };
        assert_eq!(refused("POST /v1/messages HTTP/1.1\r\nx-api-key: sk-ant-real", &good).0, 401);
        assert_eq!(refused("POST /v1/messages HTTP/1.1\r\nx-api-key: test", &good).0, 400);
        let with = |name: &str, value: Value| {
            let mut request = good.clone();
            request[name] = value;
            request
        };
        for (request, said) in [
            (with("temperature", json!(1)), "temperature: Extra inputs"),
            (with("stream", json!(false)), "stream"),
            (with("fallbacks", json!("default")), "fallbacks"),
            (with("messages", json!([])), "at least one message"),
            (with("messages", json!([user("a"), user("b")])), "roles must alternate"),
            (with("messages", json!([{ "role": "user", "content": "text" }])), "content must be blocks"),
            (with("messages", json!([user(" ")])), "must be non-empty"),
            (
                with(
                    "messages",
                    json!([user("a"), { "role": "assistant", "content": [{ "type": "text", "text": "b" }] }]),
                ),
                "end with a turn of the user's",
            ),
            // What came of a call is to follow the call at once.
            (
                with(
                    "messages",
                    json!([
                        user("a"),
                        { "role": "assistant", "content": [{ "type": "tool_use", "id": "t1", "name": "get_status", "input": {} }] },
                        user("b"),
                    ]),
                ),
                "without `tool_result` blocks immediately after",
            ),
        ] {
            let (status, text) = refused(ANTHROPIC, &request);
            assert_eq!(status, 400, "{said}");
            assert!(text.contains(said), "{said}: {text}");
        }
        // With what came of it first, and words after, it is a turn.
        let answered = with(
            "messages",
            json!([
                user("a"),
                { "role": "assistant", "content": [{ "type": "tool_use", "id": "t1", "name": "get_status", "input": {} }] },
                { "role": "user", "content": [
                    { "type": "tool_result", "tool_use_id": "t1", "content": "fine", "is_error": true },
                    { "type": "text", "text": "And?" },
                ] },
            ]),
        );
        let answer = respond(ANTHROPIC, answered.to_string().as_bytes());
        let said: String = events(&answer).iter().filter_map(|e| e["delta"]["text"].as_str()).collect();
        assert_eq!(said, "You said: And? [3 messages; claude-haiku-5-5]");
        // Asked to have another model answer, with the header that allows it.
        let head = format!("{ANTHROPIC}\r\nanthropic-beta: server-side-fallback-2026-07-01");
        assert_eq!(refused(&head, &with("fallbacks", json!("default"))).0, 200);
    }

    #[test]
    fn openais_stand_in_answers_and_is_strict() {
        let asked = |messages: Value| {
            json!({ "model": "gpt-5-mini", "stream": true, "messages": messages,
                "tools": [{ "type": "function", "function": { "name": "get_status" } }] })
        };
        let system = json!({ "role": "system", "content": "Be brief." });
        let hello = json!({ "role": "user", "content": "[Sunday 20 December 2026, 18:02]\nHello there" });
        let answer = respond(OPENAI, asked(json!([system, hello])).to_string().as_bytes());
        let text = answer.text();
        assert!(text.ends_with("data: [DONE]\n\n"));
        let said: String =
            events(&answer).iter().filter_map(|e| e["choices"][0]["delta"]["content"].as_str()).collect();
        assert_eq!(said, "You said: Hello there [2 messages; gpt-5-mini; it was Sunday 20 December 2026, 18:02]");
        // A call, and what follows what came of it.
        let call = json!({ "role": "user", "content": "call get_status {}" });
        let answer = respond(OPENAI, asked(json!([system, call])).to_string().as_bytes());
        let events = events(&answer);
        let first = events.iter().find(|e| e["choices"][0]["delta"]["tool_calls"][0]["id"].is_string()).unwrap();
        assert_eq!(first["choices"][0]["delta"]["tool_calls"][0]["function"]["name"], "get_status");
        assert!(events.iter().any(|e| e["choices"][0]["finish_reason"] == "tool_calls"));
        assert!(events.iter().any(|e| e["usage"]["completion_tokens"] == 9));
        let turn = json!({ "role": "assistant", "content": "", "tool_calls": [
            { "id": "c1", "type": "function", "function": { "name": "get_status", "arguments": "{}" } }] });
        let result = json!({ "role": "tool", "tool_call_id": "c1", "content": "fine" });
        let answer = respond(OPENAI, asked(json!([system, call, turn, result])).to_string().as_bytes());
        let said: String =
            self::events(&answer).iter().filter_map(|e| e["choices"][0]["delta"]["content"].as_str()).collect();
        assert_eq!(said, "The tool said: fine");
        // What it refuses.
        let mut marked = turn.clone();
        marked["blocks"] = json!([]);
        for (messages, said) in [
            (json!([system, call, turn, hello]), "must be followed by tool messages"),
            (json!([system, call, result]), "must be a response to a preceding message"),
            (json!([system, call, marked, result]), "Unrecognized request argument supplied: messages[2].blocks"),
            (json!([]), "at least one message"),
        ] {
            let answer = respond(OPENAI, asked(messages).to_string().as_bytes());
            assert_eq!(answer.status, 400, "{said}");
            assert!(answer.text().contains(said), "{said}: {}", answer.text());
        }
        assert_eq!(respond("POST /v1/chat/completions HTTP/1.1\r\nAuthorization: Bearer sk-real", b"{}").status, 401);
    }

    #[test]
    fn the_models_are_listed_in_the_form_of_the_keys_service() {
        let anthropic = respond("GET /v1/models?limit=1000 HTTP/1.1\r\nX-Api-Key: test", b"");
        assert!(anthropic.text().contains("\"display_name\":\"Claude Haiku 5.5\""));
        let openai = respond("GET /v1/models HTTP/1.1\r\nAuthorization: Bearer test", b"");
        assert!(openai.text().contains("\"id\":\"gpt-4.1-mini\""));
        assert_eq!(respond("GET /v1/models HTTP/1.1\r\nx-api-key: other", b"").status, 401);
        assert_eq!(respond("GET /v1/models HTTP/1.1\r\nHost: h", b"").status, 401);
        assert_eq!(respond("GET /v1/other HTTP/1.1\r\nx-api-key: test", b"").status, 404);
    }

    #[test]
    fn the_stand_ins_answer_over_a_connection() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // As the host web server does: the head, and what came with it.
            let (mut read, mut buf) = (Vec::new(), [0u8; 512]);
            while !read.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut buf).unwrap();
                read.extend_from_slice(&buf[..n]);
            }
            answer(&read, &mut stream);
        });
        let body = asked(json!([user("Hello")])).to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(stream, "{ANTHROPIC}\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
        // The body comes after the head, in pieces.
        for piece in body.as_bytes().chunks(100) {
            stream.write_all(piece).unwrap();
            stream.flush().unwrap();
        }
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        server.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n"), "{response}");
        assert!(response.contains("Transfer-Encoding: chunked"));
        assert!(response.contains("event: message_stop"));
        assert!(response.ends_with("0\r\n\r\n"));
    }
}
