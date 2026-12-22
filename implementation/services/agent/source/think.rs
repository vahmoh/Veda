// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The language model services the agent may think with beside a model on
//! this computer (`crate::local`): Anthropic's and OpenAI's, each asked
//! directly, with the user's own key for it. The part that decides
//! without I/O: what each is sent, and what its answer means.
//!
//! The agent keeps the conversation itself whichever model answers
//! ([`History`]), so the user may change the model in the middle of one.
//!
//! * **OpenAI** is sent the conversation as a model on this computer is
//!   (`messages` with roles, `tools`), with the model's name, and answers
//!   in the same pieces ([`Reply::push`]).
//! * **Anthropic** is sent it in its own form ([`Service::request`]): the
//!   instructions apart, each turn as blocks, what came of a call as a
//!   block of the user's next turn. Its answer comes as events
//!   ([`Service::heard`]). What a model thought before it answered comes
//!   as blocks only the service can read, and it must be given them back
//!   as they came, in the conversation they were thought in: so a turn of
//!   the agent's is kept block by block ([`Reply::blocks`]), a function's
//!   arguments character for character as the model wrote them, and the
//!   thoughts are forgotten once turns before them are left out
//!   ([`History::forget_thinking`]).
//! * **The key** for a service goes to that service's own address, over
//!   TLS, and nowhere else ([`Service::own`]): a test's stand-in is sent
//!   the word "test".
//! * **Arguments** arrive as they are written, unchecked by the service
//!   (so that a long one does not hold the answer up). A call whose
//!   arguments are not what the function takes is not run: the model is
//!   told, and calls again ([`flaw`]).

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde_json::{Value, json};

use crate::local::{self, Call, End, History, Reply, Turn};
use crate::prompt::Instructions;

/// The language-model providers that are services
/// ([`crate::config::Config::think_provider`]).
pub const ANTHROPIC: &str = "anthropic";
pub const OPENAI: &str = "openai";

/// The version of Anthropic's API that is spoken here.
const ANTHROPIC_VERSION: &str = "2026-10-21";
/// The most tokens one answer of an Anthropic model may take, what it
/// thinks included.
const ROOM: u32 = 16_000;
/// The Anthropic models whose service may decline a request the model
/// would have answered, and which are asked to have another model answer
/// then instead ([`FALLBACK`]): those that have one, as its documentation
/// lists them (Claude Haiku has none).
const WITH_FALLBACK: [&str; 10] = [
    "claude-fable-5-2",
    "claude-mythos-5-2",
    "claude-fable-5-1",
    "claude-mythos-5-1",
    "claude-fable-5",
    "claude-opus-5-6",
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-6",
    "claude-sonnet-5-5",
];
const FALLBACK: &str = "server-side-fallback-2026-07-01";

/// The most characters of conversation a service's model is given, beside
/// the instructions and the functions: some 50 000 tokens. Such models
/// have room for far more; this bounds what one answer costs.
pub const HISTORY_CHARS: usize = 200_000;
/// For how long after it was last asked a service has kept what a model
/// read: five minutes at Anthropic, less some time to ask again.
pub const KEPT_NS: u64 = 270_000_000_000;
/// The most of one event of an answer.
const EVENT_BYTES: usize = 1 << 20;
/// The most models of a service that are listed.
const MODELS: usize = 200;

/// A service the agent may think with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Anthropic,
    OpenAi,
}

/// What a service is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

/// What one event of an answer meant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    More,
    /// The answer is whole.
    Done,
    /// The service gave up on the answer, in its words.
    Failed(String),
}

/// Why a service refused a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// It does not accept the key.
    Key,
    /// It has no such model, or the key may not use it.
    Model,
    /// It is asked too often.
    Limit,
    /// The account has nothing left to pay with.
    Credit,
    /// It cannot answer now.
    Busy,
    /// It was given back thoughts of a model that it does not take as
    /// those of this conversation: without them, it may answer
    /// ([`History::forget_thinking`]).
    Thinking,
    Other,
}

impl Service {
    pub const ALL: [Service; 2] = [Service::Anthropic, Service::OpenAi];

    /// The service a provider's name stands for.
    pub fn of(provider: &str) -> Option<Service> {
        Service::ALL.into_iter().find(|s| s.id() == provider)
    }

    pub fn id(self) -> &'static str {
        match self {
            Service::Anthropic => ANTHROPIC,
            Service::OpenAi => OPENAI,
        }
    }

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Service::Anthropic => "Anthropic",
            Service::OpenAi => "OpenAI",
        }
    }

    /// The model asked until the user chooses another: a fast one of the
    /// lower prices, as a conversation wants.
    pub fn model(self) -> &'static str {
        match self {
            Service::Anthropic => "claude-haiku-5-5",
            Service::OpenAi => "gpt-4.1-mini",
        }
    }

    /// Where the service is.
    pub fn address(self) -> &'static str {
        match self {
            Service::Anthropic => "https://api.anthropic.com",
            Service::OpenAi => "https://api.openai.com",
        }
    }

    /// Whether `endpoint` is the service's own: the only place the user's
    /// key for it goes.
    pub fn own(self, endpoint: &str) -> bool {
        endpoint == self.address()
    }

    /// A plausible key: 20 to 256 visible ASCII characters.
    pub fn valid_key(self, key: &str) -> bool {
        (20..=256).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic())
    }

    fn headers(self, key: &str) -> Vec<(&'static str, String)> {
        match self {
            Service::Anthropic => {
                alloc::vec![("x-api-key", key.to_string()), ("anthropic-version", ANTHROPIC_VERSION.to_string())]
            }
            Service::OpenAi => alloc::vec![("Authorization", format!("Bearer {key}"))],
        }
    }

    /// The request for the next turn of `model`: the conversation, the
    /// instructions it is held with, and the functions (`definitions`, as
    /// `crate::tools` has them).
    pub fn request(
        self,
        endpoint: &str,
        key: &str,
        model: &str,
        history: &History,
        instructions: &Instructions,
        definitions: &[Value],
    ) -> Request {
        let endpoint = endpoint.trim_end_matches('/');
        let mut headers = self.headers(key);
        headers.push(("Content-Type", String::from("application/json")));
        headers.push(("Accept", String::from("text/event-stream")));
        match self {
            Service::Anthropic => {
                if WITH_FALLBACK.contains(&model) {
                    headers.push(("anthropic-beta", FALLBACK.to_string()));
                }
                Request {
                    url: format!("{endpoint}/v1/messages"),
                    headers,
                    body: anthropic(model, history, instructions, definitions).into_bytes(),
                }
            }
            Service::OpenAi => {
                // Its models see: the pictures go with the conversation.
                let mut body = history.body(&instructions.whole(), &local::tools(definitions), true);
                body["model"] = json!(model);
                body["stream"] = json!(true);
                // With the last piece, how many tokens the answer took.
                body["stream_options"] = json!({ "include_usage": true });
                Request { url: format!("{endpoint}/v1/chat/completions"), headers, body: body.to_string().into_bytes() }
            }
        }
    }

    /// The request that has the service read, before a conversation
    /// begins, what every one with `model` begins with: the functions and
    /// what lasts of the `instructions`. There is nothing of the user's in
    /// it. No answer comes of it (it has room for none), but the service
    /// keeps what it read for [`KEPT_NS`], and the first answer then comes
    /// as soon as the later ones. `None` for a service with no such
    /// request.
    pub fn ahead(
        self,
        endpoint: &str,
        key: &str,
        model: &str,
        instructions: &Instructions,
        definitions: &[Value],
    ) -> Option<Request> {
        if self != Service::Anthropic {
            return None;
        }
        let endpoint = endpoint.trim_end_matches('/');
        let mut headers = self.headers(key);
        headers.push(("Content-Type", String::from("application/json")));
        let mut body = anthropic_head(model, instructions, definitions);
        body["max_tokens"] = json!(0);
        // (Something has to be there: it is read, and not kept.)
        body["messages"] = json!([{ "role": "user", "content": [{ "type": "text", "text": "warmup" }] }]);
        Some(Request { url: format!("{endpoint}/v1/messages"), headers, body: body.to_string().into_bytes() })
    }

    /// The request for the models the key may use.
    pub fn models(self, endpoint: &str, key: &str) -> Request {
        let endpoint = endpoint.trim_end_matches('/');
        let url = match self {
            Service::Anthropic => format!("{endpoint}/v1/models?limit=1000"),
            Service::OpenAi => format!("{endpoint}/v1/models"),
        };
        Request { url, headers: self.headers(key), body: Vec::new() }
    }

    /// The models a service listed ([`Service::models`]) that the agent
    /// can think with, each with what people call it: at most [`MODELS`].
    /// OpenAI lists every model it has, whatever it is for, by its id
    /// alone: those that converse are told by their names.
    pub fn listed(self, text: &str) -> Vec<(String, String)> {
        let Ok(v) = serde_json::from_str::<Value>(text) else { return Vec::new() };
        let mut models: Vec<(String, String)> = v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let id = m["id"].as_str().filter(|id| crate::config::valid_id(id))?;
                let name = match self {
                    Service::Anthropic => m["display_name"].as_str().filter(|n| !n.is_empty()).unwrap_or(id),
                    Service::OpenAi if converses(id) => id,
                    Service::OpenAi => return None,
                };
                Some((id.to_string(), name.chars().filter(|c| !c.is_control()).take(80).collect()))
            })
            .take(MODELS)
            .collect();
        if self == Service::OpenAi {
            models.sort();
        }
        models
    }

    /// Takes one event of an answer (its data, [`Events`]) into `reply`.
    pub fn heard(self, reply: &mut Reply, data: &str) -> Heard {
        match self {
            Service::OpenAi => {
                if data.trim() == "[DONE]" {
                    return Heard::Done;
                }
                if let Some(failure) = failure(data) {
                    return Heard::Failed(failure);
                }
                reply.push(data);
                Heard::More
            }
            Service::Anthropic => event(reply, data),
        }
    }

    /// Why a request was refused, by the status and the body of what the
    /// service answered, with the service's own words (a line of them).
    pub fn refused(self, status: u16, body: &str) -> (Why, String) {
        let said = failure(body).unwrap_or_else(|| line(body));
        let lower = said.to_ascii_lowercase();
        let why = match status {
            401 | 403 => Why::Key,
            404 => Why::Model,
            402 => Why::Credit,
            _ if lower.contains("credit balance") || lower.contains("quota") || lower.contains("billing") => {
                Why::Credit
            }
            429 => Why::Limit,
            400 if lower.contains("thinking") => Why::Thinking,
            400 if lower.contains("model") && (lower.contains("not found") || lower.contains("does not exist")) => {
                Why::Model
            }
            500..=599 => Why::Busy,
            _ => Why::Other,
        };
        (why, said)
    }
}

/// Whether an OpenAI model's name is that of one that converses: its GPT
/// and reasoning models, without those that are for sound, pictures,
/// search or something else.
fn converses(id: &str) -> bool {
    let family = ["gpt-", "chatgpt-", "o1", "o3", "o4"].iter().any(|f| id.starts_with(f));
    let other = [
        "audio",
        "realtime",
        "transcribe",
        "tts",
        "image",
        "embedding",
        "moderation",
        "search",
        "instruct",
        "codex",
        "computer-use",
        "deep-research",
    ];
    family && !other.iter().any(|o| id.contains(o))
}

/// One line of `text`, of at most 200 characters.
fn line(text: &str) -> String {
    text.trim().chars().map(|c| if c.is_control() { ' ' } else { c }).take(200).collect()
}

/// What a service says went wrong, where `text` is its way of saying so
/// (`{"error": {"message": …}}`).
fn failure(text: &str) -> Option<String> {
    let v = serde_json::from_str::<Value>(text).ok()?;
    let error = v.get("error")?;
    let said = error["message"].as_str().or(error.as_str()).unwrap_or("it failed");
    Some(line(said))
}

/// What is wrong with a call's arguments, if anything, for the model to
/// call again: they are to be an object, as the function takes them
/// (`definitions`), with all it requires. The arguments arrive unchecked,
/// and may be cut off where the answer was.
pub fn flaw(call: &Call, definitions: &[Value]) -> Option<String> {
    let invalid = || Some(json!({ "INVALID_JSON": call.arguments }).to_string());
    let Ok(args) = serde_json::from_str::<Value>(&call.arguments) else { return invalid() };
    let Some(args) = args.as_object() else { return invalid() };
    let Some(function) = definitions.iter().find(|d| d["name"] == call.name.as_str()) else {
        return Some(json!({ "error": format!("there is no function called {}", call.name) }).to_string());
    };
    let required = function["parameters"]["required"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let missing: Vec<&str> = required.filter(|name| !args.contains_key(*name)).collect();
    if missing.is_empty() {
        return None;
    }
    Some(json!({ "error": format!("{} needs: {}", call.name, missing.join(", ")) }).to_string())
}

/// What every conversation with one of Anthropic's models begins with: the
/// functions, and what lasts of the instructions, marked to be kept by the
/// service. The next conversation is given them from there, and so is one
/// they were read ahead for ([`Service::ahead`]).
fn anthropic_head(model: &str, instructions: &Instructions, definitions: &[Value]) -> Value {
    let tools: Vec<Value> = definitions
        .iter()
        .map(|d| {
            json!({
                "name": d["name"],
                "description": d["description"],
                "input_schema": d["parameters"],
                // Arguments come as they are written: a long one (a file's
                // text) does not hold the answer up. They are checked here
                // (`flaw`).
                "eager_input_streaming": true,
            })
        })
        .collect();
    let lasting = json!({ "type": "text", "text": instructions.lasting, "cache_control": { "type": "ephemeral" } });
    json!({ "model": model, "system": [lasting], "tools": tools })
}

/// The body Anthropic is sent. It is put together as text, so that what
/// the model wrote as a function's arguments goes back character for
/// character: a value read and written again would have its members in
/// another order.
fn anthropic(model: &str, history: &History, instructions: &Instructions, definitions: &[Value]) -> String {
    let mut head = anthropic_head(model, instructions, definitions);
    // (The service refuses text with nothing in it.)
    if !instructions.now.trim().is_empty()
        && let Some(system) = head["system"].as_array_mut()
    {
        system.push(json!({ "type": "text", "text": instructions.now }));
    }
    head["max_tokens"] = json!(ROOM);
    head["stream"] = json!(true);
    // What was read before is kept by the service for the next turn too,
    // which then costs less.
    head["cache_control"] = json!({ "type": "ephemeral" });
    if WITH_FALLBACK.contains(&model) {
        head["fallbacks"] = json!("default");
    }
    let mut body = head.to_string();
    body.pop();
    body.push_str(",\"messages\":[");
    // Turns of one side that follow each other are one message: what came
    // of the calls first, then what the user wrote.
    let mut messages: Vec<(&str, Vec<String>)> = Vec::new();
    let mut put = |role: &'static str, block: String| match messages.last_mut() {
        Some((last, blocks)) if *last == role => blocks.push(block),
        _ => messages.push((role, alloc::vec![block])),
    };
    for turn in history.turns() {
        match turn {
            Turn::User(text) if text.trim().is_empty() => {}
            Turn::User(text) => put("user", json!({ "type": "text", "text": text }).to_string()),
            Turn::Result { id, content, failed, pictures } => {
                let content = if content.is_empty() { "(nothing)" } else { content };
                let mut block = json!({ "type": "tool_result", "tool_use_id": id, "content": content });
                if !pictures.is_empty() {
                    // What the call showed comes with what it said: each
                    // picture after its name.
                    let mut parts = alloc::vec![json!({ "type": "text", "text": content })];
                    for picture in pictures {
                        let source = json!({ "type": "base64", "media_type": "image/jpeg", "data": picture.jpeg });
                        parts.push(json!({ "type": "text", "text": format!("{}:", picture.name) }));
                        parts.push(json!({ "type": "image", "source": source }));
                    }
                    block["content"] = Value::Array(parts);
                }
                if failed {
                    block["is_error"] = json!(true);
                }
                put("user", block.to_string());
            }
            Turn::Agent { text, calls, blocks } => {
                for block in said(text, &calls, blocks) {
                    put("assistant", block);
                }
            }
        }
    }
    let messages: Vec<String> = messages
        .into_iter()
        .map(|(role, blocks)| format!("{{\"role\":\"{role}\",\"content\":[{}]}}", blocks.join(",")))
        .collect();
    body.push_str(&messages.join(","));
    body.push_str("]}");
    body
}

/// A call as Anthropic is given it back: its arguments as the model wrote
/// them, where they are an object.
fn tool_use(call: &Call) -> String {
    let object = serde_json::from_str::<Value>(&call.arguments).is_ok_and(|v| v.is_object());
    let input = if object { call.arguments.trim() } else { "{}" };
    format!(
        "{{\"type\":\"tool_use\",\"id\":{},\"name\":{},\"input\":{input}}}",
        Value::from(call.id.as_str()),
        Value::from(call.name.as_str())
    )
}

/// A turn of the agent's as Anthropic is given it back: block by block as
/// its service gave it, or, for a turn another model answered, its words
/// and its calls.
fn said(text: &str, calls: &[Call], blocks: &[Value]) -> Vec<String> {
    let words = |text: &str| json!({ "type": "text", "text": text }).to_string();
    if blocks.is_empty() {
        let mut out: Vec<String> = Vec::new();
        if !text.trim().is_empty() {
            out.push(words(text));
        }
        out.extend(calls.iter().map(tool_use));
        return out;
    }
    // Where another model took the answer over, only the words from
    // before that are given back; the mark of it stays where it was.
    let over = blocks.iter().rposition(|b| b["type"] == "fallback").unwrap_or(0);
    let mut out = Vec::new();
    for (at, block) in blocks.iter().enumerate() {
        match block["type"].as_str() {
            Some("text") => {
                let text = block["text"].as_str().unwrap_or_default();
                if !text.trim().is_empty() {
                    out.push(words(text));
                }
            }
            Some("tool_use") if at >= over => {
                out.extend(calls.iter().find(|c| block["id"] == c.id.as_str()).map(tool_use));
            }
            Some(_) if at >= over => out.push(block.to_string()),
            _ => {}
        }
    }
    out
}

/// Adds `more` to what a block holds as `field`.
fn add(block: &mut Value, field: &str, more: &str) {
    match block.get_mut(field) {
        Some(Value::String(text)) => text.push_str(more),
        _ => block[field] = json!(more),
    }
}

/// Takes one event of an Anthropic model's answer.
fn event(reply: &mut Reply, data: &str) -> Heard {
    let Ok(v) = serde_json::from_str::<Value>(data) else { return Heard::More };
    let index = v["index"].as_u64().map_or(usize::MAX, |i| i as usize);
    match v["type"].as_str().unwrap_or_default() {
        "message_start" => {
            let usage = &v["message"]["usage"];
            let tokens = |name: &str| usage[name].as_u64().unwrap_or(0);
            let kept = tokens("cache_read_input_tokens");
            reply.read = Some(tokens("input_tokens") + tokens("cache_creation_input_tokens") + kept);
            reply.kept = Some(kept);
        }
        "content_block_start" if index < 64 => {
            let mut block = v["content_block"].clone();
            match block["type"].as_str() {
                Some("text") => {
                    let text = block["text"].as_str().unwrap_or_default();
                    if !reply.text.is_empty() && !reply.text.ends_with(char::is_whitespace) {
                        reply.text.push('\n');
                    }
                    reply.text.push_str(text);
                }
                Some("tool_use") => {
                    let field = |name: &str| block[name].as_str().unwrap_or_default().to_string();
                    reply.calls.push(Call { id: field("id"), name: field("name"), arguments: String::new() });
                    // Its arguments are the call's.
                    block = json!({ "type": "tool_use", "id": block["id"] });
                }
                // Another model answers from here on: what the first one
                // called is not run.
                Some("fallback") => reply.calls.clear(),
                _ => {}
            }
            while reply.blocks.len() <= index {
                reply.blocks.push(Value::Null);
            }
            reply.blocks[index] = block;
        }
        "content_block_delta" => {
            let Some(block) = reply.blocks.get_mut(index) else { return Heard::More };
            let delta = &v["delta"];
            let more = |name: &str| delta[name].as_str().unwrap_or_default();
            match delta["type"].as_str() {
                Some("text_delta") => {
                    add(block, "text", more("text"));
                    reply.text.push_str(more("text"));
                }
                Some("input_json_delta") => {
                    if let Some(call) = reply.calls.iter_mut().find(|c| block["id"] == c.id.as_str()) {
                        call.arguments.push_str(more("partial_json"));
                    }
                }
                Some("thinking_delta") => add(block, "thinking", more("thinking")),
                Some("signature_delta") => add(block, "signature", more("signature")),
                _ => {}
            }
        }
        "message_delta" => {
            reply.tokens = v["usage"]["output_tokens"].as_u64().or(reply.tokens);
            match v["delta"]["stop_reason"].as_str() {
                Some("refusal") => reply.end = End::Refused,
                Some("max_tokens" | "model_context_window_exceeded") => reply.end = End::Cut,
                _ => {}
            }
        }
        "message_stop" => return Heard::Done,
        "error" => return Heard::Failed(failure(data).unwrap_or_else(|| String::from("it failed"))),
        _ => {}
    }
    Heard::More
}

/// A stream of events as a service sends an answer (`text/event-stream`),
/// taken apart into each event's data.
#[derive(Debug, Default)]
pub struct Events {
    line: Vec<u8>,
    data: String,
    /// The event under way has data.
    any: bool,
}

impl Events {
    /// Takes more of the stream, and adds the data of each event that is
    /// whole to `out`. `false` once an event is larger than one may be:
    /// the stream is then not read on.
    pub fn push(&mut self, bytes: &[u8], out: &mut Vec<String>) -> bool {
        for &byte in bytes {
            if byte != b'\n' {
                self.line.push(byte);
                if self.line.len() > EVENT_BYTES {
                    return false;
                }
                continue;
            }
            let line = core::mem::take(&mut self.line);
            let line = line.strip_suffix(b"\r").unwrap_or(&line);
            if line.is_empty() {
                // An empty line ends an event.
                if self.any {
                    out.push(core::mem::take(&mut self.data));
                    self.any = false;
                }
            } else if let Some(data) = line.strip_prefix(b"data:") {
                if self.any {
                    self.data.push('\n');
                }
                self.data.push_str(&String::from_utf8_lossy(data.strip_prefix(b" ").unwrap_or(data)));
                self.any = true;
                if self.data.len() > EVENT_BYTES {
                    return false;
                }
            }
            // What an event is called is in its data too; comments and
            // the rest are passed over.
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brief() -> Instructions {
        Instructions { lasting: "Be brief.".into(), now: "\nThe user is Alex.".into() }
    }

    fn definitions() -> Vec<Value> {
        alloc::vec![
            json!({ "name": "get_status", "description": "The time.", "parameters": {
                "type": "object", "properties": {}, "required": [] } }),
            json!({ "name": "open_app", "description": "Opens one.", "parameters": {
                "type": "object", "properties": { "app": { "type": "string" } }, "required": ["app"] } }),
        ]
    }

    /// An Anthropic model's answer from its events.
    fn answer(events: &[Value]) -> (Reply, Heard) {
        let mut reply = Reply::default();
        let mut last = Heard::More;
        for e in events {
            last = Service::Anthropic.heard(&mut reply, &e.to_string());
        }
        (reply, last)
    }

    /// An answer that thinks, says a word and calls a function.
    fn calling() -> Vec<Value> {
        alloc::vec![
            json!({ "type": "message_start", "message": { "usage": {
                "input_tokens": 12, "cache_read_input_tokens": 3000, "cache_creation_input_tokens": 40 } } }),
            json!({ "type": "content_block_start", "index": 0,
                "content_block": { "type": "thinking", "thinking": "", "signature": "" } }),
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "signature_delta", "signature": "SIG" } }),
            json!({ "type": "content_block_stop", "index": 0 }),
            json!({ "type": "ping" }),
            json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "text", "text": "" } }),
            json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": "One " } }),
            json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": "moment." } }),
            json!({ "type": "content_block_start", "index": 2,
                "content_block": { "type": "tool_use", "id": "toolu_1", "name": "open_app", "input": {} } }),
            json!({ "type": "content_block_delta", "index": 2,
                "delta": { "type": "input_json_delta", "partial_json": "{\"z\": 1, \"app\"" } }),
            json!({ "type": "content_block_delta", "index": 2,
                "delta": { "type": "input_json_delta", "partial_json": ": \"editor\"}" } }),
            json!({ "type": "content_block_stop", "index": 2 }),
            json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use" }, "usage": { "output_tokens": 31 } }),
            json!({ "type": "message_stop" }),
        ]
    }

    #[test]
    fn a_service_is_known_by_its_providers_name() {
        assert_eq!(Service::of("anthropic"), Some(Service::Anthropic));
        assert_eq!(Service::of("openai"), Some(Service::OpenAi));
        assert_eq!(Service::of("local"), None);
        assert_eq!(Service::of("open_ai"), None);
        assert_eq!((Service::Anthropic.name(), Service::Anthropic.model()), ("Anthropic", "claude-haiku-5-5"));
        for service in Service::ALL {
            assert_eq!(Service::of(service.id()), Some(service));
            assert!(crate::config::valid_id(service.model()));
            assert!(service.valid_key("sk-0123456789abcdef0123"));
            assert!(!service.valid_key("short") && !service.valid_key("has a space in it 0123456789"));
        }
    }

    #[test]
    fn a_key_goes_to_its_own_service_alone() {
        assert!(Service::Anthropic.own("https://api.anthropic.com"));
        for other in [
            "http://api.anthropic.com",
            "https://api.anthropic.com.example.org",
            "https://api.openai.com",
            "http://10.0.2.2:8000",
        ] {
            assert!(!Service::Anthropic.own(other));
        }
        assert!(Service::OpenAi.own("https://api.openai.com"));
    }

    #[test]
    fn anthropic_is_sent_the_conversation_in_its_own_form() {
        let mut history = History::default();
        history.written("Open the editor.", "Sunday 20 December 2026, 18:02", "", "");
        let (reply, end) = answer(&calling());
        assert_eq!(end, Heard::Done);
        history.assistant(&reply.finish(1));
        history.result("toolu_1", "{\"opened\":true}");
        history.user("[System] A timer is due.");
        let sent = Service::Anthropic.request(
            "https://api.anthropic.com/",
            "sk-ant-key",
            "claude-haiku-5-5",
            &history,
            &brief(),
            &definitions(),
        );
        assert_eq!(sent.url, "https://api.anthropic.com/v1/messages");
        assert!(sent.headers.contains(&("x-api-key", String::from("sk-ant-key"))));
        assert!(sent.headers.contains(&("anthropic-version", String::from("2026-10-21"))));
        assert!(!sent.headers.iter().any(|(name, _)| *name == "anthropic-beta"));
        let text = String::from_utf8(sent.body).unwrap();
        // The arguments go back as the model wrote them, character for
        // character.
        assert!(text.contains(r#""input":{"z": 1, "app": "editor"}"#), "{text}");
        let body: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(body["model"], "claude-haiku-5-5");
        assert_eq!((&body["stream"], &body["max_tokens"]), (&json!(true), &json!(16_000)));
        // What lasts of the instructions is kept for other conversations
        // too, and what is of this one comes after it, if there is any.
        let kept = json!({ "type": "ephemeral" });
        let lasting = json!({ "type": "text", "text": "Be brief.", "cache_control": kept });
        assert_eq!(body["system"], json!([lasting, { "type": "text", "text": "\nThe user is Alex." }]));
        assert_eq!(body["cache_control"], kept);
        let nothing = Instructions { now: String::from("\n"), ..brief() };
        let bare = anthropic("claude-haiku-5-5", &history, &nothing, &definitions());
        assert_eq!(serde_json::from_str::<Value>(&bare).unwrap()["system"], json!([lasting]));
        // No way of choosing words is asked for, nor a way of thinking:
        // each model has its own.
        for absent in ["temperature", "top_p", "top_k", "thinking", "fallbacks"] {
            assert!(body.get(absent).is_none(), "{absent}");
        }
        assert_eq!(body["tools"][1]["name"], "open_app");
        assert_eq!(body["tools"][1]["input_schema"]["required"][0], "app");
        assert_eq!(body["tools"][1]["eager_input_streaming"], true);
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0]["role"], "user");
        assert_eq!(messages[0]["content"][0]["text"], "[Sunday 20 December 2026, 18:02]\nOpen the editor.");
        // The agent's turn, block by block as it came: what the model
        // thought is given back as it was, empty as it is.
        assert_eq!(messages[1]["role"], "assistant");
        assert_eq!(messages[1]["content"][0], json!({ "type": "thinking", "thinking": "", "signature": "SIG" }));
        assert_eq!(messages[1]["content"][1], json!({ "type": "text", "text": "One moment." }));
        assert_eq!(messages[1]["content"][2]["id"], "toolu_1");
        assert_eq!(messages[1]["content"][2]["input"]["app"], "editor");
        // What came of the call, and what follows it, are one turn of the
        // user's.
        assert_eq!(messages[2]["role"], "user");
        assert_eq!(
            messages[2]["content"][0],
            json!({ "type": "tool_result", "tool_use_id": "toolu_1", "content": "{\"opened\":true}" })
        );
        assert_eq!(messages[2]["content"][1]["text"], "[System] A timer is due.");
    }

    #[test]
    fn anthropic_reads_ahead_what_a_conversation_begins_with() {
        let (at, key, model) = ("https://api.anthropic.com", "sk-ant-key", "claude-haiku-5-5");
        let ahead = Service::Anthropic.ahead(at, key, model, &brief(), &definitions()).unwrap();
        assert_eq!(ahead.url, "https://api.anthropic.com/v1/messages");
        assert!(ahead.headers.contains(&("x-api-key", String::from(key))));
        let ahead: Value = serde_json::from_slice(&ahead.body).unwrap();
        // It asks for no answer, in the one way in which the service takes
        // that, and what is kept is marked: not the word that stands for the
        // conversation.
        assert_eq!(ahead["max_tokens"], 0);
        assert!(ahead.get("stream").is_none() && ahead.get("cache_control").is_none());
        // The conversation then begins with the very same.
        let mut history = History::default();
        history.written("Hello.", "Sunday 20 December 2026, 18:02", "", "");
        let first = anthropic(model, &history, &brief(), &definitions());
        let first: Value = serde_json::from_str(&first).unwrap();
        for same in ["model", "tools"] {
            assert_eq!(ahead[same], first[same], "{same}");
        }
        assert_eq!(ahead["system"], json!([first["system"][0]]));
        // Nothing of the user's is in it.
        assert!(!ahead.to_string().contains("Alex"));
        assert!(
            Service::OpenAi.ahead("https://api.openai.com", key, "gpt-4.1-mini", &brief(), &definitions()).is_none()
        );
    }

    #[test]
    fn a_turn_another_model_answered_is_given_as_words_and_calls() {
        let mut history = History::default();
        history.user("Open it.");
        let turn = Reply {
            text: String::from("Opening."),
            calls: alloc::vec![
                Call { id: "call-1-0".into(), name: "open_app".into(), arguments: "{\"app\":\"paint\"}".into() },
                Call { id: "call-1-1".into(), name: "get_status".into(), arguments: "not json".into() },
            ],
            ..Reply::default()
        };
        history.assistant(&turn);
        history.result("call-1-0", "done");
        history.failed("call-1-1", "{\"INVALID_JSON\":\"not json\"}");
        let sent = Service::Anthropic.request(
            "http://10.0.2.2:1",
            "test",
            "claude-opus-5-5",
            &history,
            &brief(),
            &definitions(),
        );
        // A model whose service may decline is asked to have another
        // answer then.
        assert!(sent.headers.contains(&("anthropic-beta", String::from("server-side-fallback-2026-07-01"))));
        let body: Value = serde_json::from_slice(&sent.body).unwrap();
        assert_eq!(body["fallbacks"], "default");
        let said = &body["messages"][1]["content"];
        assert_eq!(said[0], json!({ "type": "text", "text": "Opening." }));
        assert_eq!(
            said[1],
            json!({ "type": "tool_use", "id": "call-1-0", "name": "open_app", "input": { "app": "paint" } })
        );
        // Arguments that are no object are given back as an empty one.
        assert_eq!(said[2]["input"], json!({}));
        let results = &body["messages"][2]["content"];
        assert!(results[0].get("is_error").is_none());
        assert_eq!(results[1]["is_error"], true);
    }

    #[test]
    fn another_model_is_asked_for_where_one_may_answer_instead() {
        let asked = |model: &str| {
            let sent = Service::Anthropic.request("", "", model, &History::default(), &brief(), &[]);
            let body: Value = serde_json::from_slice(&sent.body).unwrap();
            (sent.headers.iter().any(|(name, _)| *name == "anthropic-beta"), body.get("fallbacks").is_some())
        };
        // The newest of each name that has one, and the one that has none.
        for model in ["claude-fable-5-2", "claude-opus-5-6", "claude-sonnet-5-6"] {
            assert_eq!(asked(model), (true, true), "{model}");
        }
        assert_eq!(asked("claude-haiku-5-5"), (false, false));
    }

    #[test]
    fn what_a_model_thought_is_forgotten_with_the_turns_before_it() {
        let mut history = History::default();
        history.user(&"long ".repeat(40));
        history.assistant(&Reply { text: "Yes.".into(), ..Reply::default() });
        history.user("Open the editor.");
        history.assistant(&answer(&calling()).0.finish(2));
        history.result("toolu_1", "done");
        let thoughts = |history: &History| {
            let sent = Service::Anthropic.request("", "", "m", history, &brief(), &[]);
            String::from_utf8(sent.body).unwrap().matches("\"thinking\"").count()
        };
        // Its type and its text, once.
        assert_eq!(thoughts(&history), 2);
        // The first turn is left out: the thoughts were thought with it.
        history.trim(150);
        assert_eq!(history.turns().len(), 3);
        assert_eq!(thoughts(&history), 0);
        // The words and the call are still the turn.
        let sent = Service::Anthropic.request("", "", "m", &history, &brief(), &[]);
        let body: Value = serde_json::from_slice(&sent.body).unwrap();
        assert_eq!(body["messages"][1]["content"][0]["text"], "One moment.");
        assert_eq!(body["messages"][1]["content"][1]["type"], "tool_use");
    }

    #[test]
    fn an_answer_another_model_took_over_keeps_its_words_alone_from_before() {
        let (reply, _) = answer(&[
            json!({ "type": "content_block_start", "index": 0,
                "content_block": { "type": "thinking", "thinking": "", "signature": "A" } }),
            json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "text", "text": "First," } }),
            json!({ "type": "content_block_start", "index": 2,
                "content_block": { "type": "tool_use", "id": "toolu_a", "name": "get_status", "input": {} } }),
            json!({ "type": "content_block_start", "index": 3, "content_block": {
                "type": "fallback", "from": { "model": "claude-opus-5-5" }, "to": { "model": "claude-opus-4-8" } } }),
            json!({ "type": "content_block_start", "index": 4,
                "content_block": { "type": "thinking", "thinking": "", "signature": "B" } }),
            json!({ "type": "content_block_start", "index": 5, "content_block": { "type": "text", "text": "second." } }),
            json!({ "type": "content_block_start", "index": 6,
                "content_block": { "type": "tool_use", "id": "toolu_b", "name": "get_status", "input": {} } }),
        ]);
        // What the first model called is not run.
        assert_eq!(reply.calls.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["toolu_b"]);
        assert_eq!(reply.text, "First,\nsecond.");
        let mut history = History::default();
        history.user("Hello");
        history.assistant(&reply.finish(1));
        let sent = Service::Anthropic.request("", "", "claude-opus-5-5", &history, &brief(), &[]);
        let body: Value = serde_json::from_slice(&sent.body).unwrap();
        let kinds: Vec<&str> = body["messages"][1]["content"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["type"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(kinds, ["text", "fallback", "thinking", "text", "tool_use"]);
        assert_eq!(body["messages"][1]["content"][2]["signature"], "B");
    }

    #[test]
    fn an_anthropic_answer_is_put_together_from_its_events() {
        let (reply, end) = answer(&calling());
        assert_eq!(end, Heard::Done);
        assert_eq!(reply.text, "One moment.");
        assert_eq!(reply.calls.len(), 1);
        assert_eq!((reply.calls[0].name.as_str(), reply.calls[0].id.as_str()), ("open_app", "toolu_1"));
        assert_eq!(reply.calls[0].arguments, "{\"z\": 1, \"app\": \"editor\"}");
        assert_eq!((reply.tokens, reply.read, reply.kept), (Some(31), Some(3052), Some(3000)));
        assert_eq!(reply.end, End::Whole);
        assert_eq!(reply.blocks.len(), 3);
        // How it ended is said before its end.
        for (reason, end) in [("refusal", End::Refused), ("max_tokens", End::Cut), ("end_turn", End::Whole)] {
            let (reply, _) = answer(&[json!({ "type": "message_delta", "delta": { "stop_reason": reason } })]);
            assert_eq!(reply.end, end, "{reason}");
        }
        // The service giving up is no end of the answer.
        let (_, failed) =
            answer(&[json!({ "type": "error", "error": { "type": "overloaded_error", "message": "Overloaded" } })]);
        assert_eq!(failed, Heard::Failed(String::from("Overloaded")));
        // What is no event is passed over, as are blocks out of all order.
        let mut reply = Reply::default();
        assert_eq!(Service::Anthropic.heard(&mut reply, "not json"), Heard::More);
        let far = json!({ "type": "content_block_start", "index": 9000, "content_block": { "type": "text" } });
        assert_eq!(Service::Anthropic.heard(&mut reply, &far.to_string()), Heard::More);
        assert_eq!(reply, Reply::default());
    }

    #[test]
    fn openai_is_sent_the_conversation_with_the_models_name() {
        let mut history = History::default();
        history.written("What time is it?", "Sunday 20 December 2026, 18:02", "", "");
        let (reply, _) = answer(&calling());
        history.assistant(&reply.finish(1));
        history.failed("toolu_1", "no");
        let sent =
            Service::OpenAi.request("https://api.openai.com", "sk-key", "gpt-5", &history, &brief(), &definitions());
        assert_eq!(sent.url, "https://api.openai.com/v1/chat/completions");
        assert!(sent.headers.contains(&("Authorization", String::from("Bearer sk-key"))));
        let body: Value = serde_json::from_slice(&sent.body).unwrap();
        assert_eq!((&body["model"], &body["stream"]), (&json!("gpt-5"), &json!(true)));
        assert_eq!(body["stream_options"]["include_usage"], true);
        assert_eq!(body["messages"][0], json!({ "role": "system", "content": "Be brief.\nThe user is Alex." }));
        assert_eq!(body["tools"][0]["function"]["name"], "get_status");
        // Only what a conversation is made of: nothing of how another
        // service gave the turn.
        assert_eq!(body["messages"][2].as_object().unwrap().len(), 3);
        assert_eq!(body["messages"][2]["tool_calls"][0]["function"]["arguments"], "{\"z\": 1, \"app\": \"editor\"}");
        assert_eq!(body["messages"][3], json!({ "role": "tool", "tool_call_id": "toolu_1", "content": "no" }));
        for absent in ["temperature", "top_p", "max_tokens"] {
            assert!(body.get(absent).is_none());
        }
    }

    #[test]
    fn pictures_a_call_showed_go_with_what_it_said() {
        let mut history = History::default();
        history.user("What is in it?");
        let look = Call { id: "toolu_1".into(), name: "open_app".into(), arguments: "{\"app\":\"x\"}".into() };
        history.assistant(&Reply { calls: alloc::vec![look], ..Reply::default() });
        let picture = crate::sight::Picture { name: "~/a.png".into(), width: 4, height: 2, jpeg: "QUJD".into() };
        history.result_shown("toolu_1", "{\"ok\":true}", &[picture]);
        // Anthropic: in what came of the call, after its words.
        let sent = Service::Anthropic.request(
            "http://10.0.2.2:1",
            "test",
            "claude-haiku-5-5",
            &history,
            &brief(),
            &definitions(),
        );
        let body: Value = serde_json::from_slice(&sent.body).unwrap();
        assert_eq!(
            body["messages"][2]["content"],
            json!([{ "type": "tool_result", "tool_use_id": "toolu_1", "content": [
                { "type": "text", "text": "{\"ok\":true}" },
                { "type": "text", "text": "~/a.png:" },
                { "type": "image", "source": { "type": "base64", "media_type": "image/jpeg", "data": "QUJD" } },
            ] }])
        );
        // OpenAI: what came of a call is text; the pictures follow it.
        let sent = Service::OpenAi.request(
            "https://api.openai.com",
            "sk-key",
            "gpt-4.1-mini",
            &history,
            &brief(),
            &definitions(),
        );
        let body: Value = serde_json::from_slice(&sent.body).unwrap();
        assert_eq!(
            body["messages"][3],
            json!({ "role": "tool", "tool_call_id": "toolu_1", "content": "{\"ok\":true}" })
        );
        assert_eq!(body["messages"][4]["role"], "user");
        assert_eq!(
            body["messages"][4]["content"][2],
            json!({ "type": "image_url", "image_url": { "url": "data:image/jpeg;base64,QUJD" } })
        );
    }

    #[test]
    fn an_openai_answer_ends_where_it_says() {
        let mut reply = Reply::default();
        let piece = json!({ "choices": [{ "delta": { "content": "Hi" }, "finish_reason": null }] });
        assert_eq!(Service::OpenAi.heard(&mut reply, &piece.to_string()), Heard::More);
        let cut = json!({ "choices": [{ "delta": {}, "finish_reason": "length" }] });
        assert_eq!(Service::OpenAi.heard(&mut reply, &cut.to_string()), Heard::More);
        let usage = json!({ "choices": [], "usage": {
            "prompt_tokens": 900, "completion_tokens": 7, "prompt_tokens_details": { "cached_tokens": 800 } } });
        assert_eq!(Service::OpenAi.heard(&mut reply, &usage.to_string()), Heard::More);
        assert_eq!(Service::OpenAi.heard(&mut reply, " [DONE]"), Heard::Done);
        assert_eq!((reply.text.as_str(), reply.end), ("Hi", End::Cut));
        assert_eq!((reply.tokens, reply.read, reply.kept), (Some(7), Some(900), Some(800)));
        let failed = json!({ "error": { "message": "The server had an error", "type": "server_error" } });
        assert_eq!(
            Service::OpenAi.heard(&mut reply, &failed.to_string()),
            Heard::Failed(String::from("The server had an error"))
        );
    }

    #[test]
    fn a_refusal_is_told_by_its_status_and_its_words() {
        let error = |message: &str| json!({ "type": "error", "error": { "message": message } }).to_string();
        let a = Service::Anthropic;
        assert_eq!(a.refused(401, &error("invalid x-api-key")), (Why::Key, String::from("invalid x-api-key")));
        assert_eq!(a.refused(404, &error("model: claude-nine")).0, Why::Model);
        assert_eq!(a.refused(429, &error("rate limited")).0, Why::Limit);
        assert_eq!(a.refused(400, &error("Your credit balance is too low to access the API.")).0, Why::Credit);
        assert_eq!(a.refused(529, &error("Overloaded")).0, Why::Busy);
        let bound = "messages.5.content.0: Invalid `signature` in `thinking` block. The block is bound to a \
                     different conversation.";
        assert_eq!(a.refused(400, &error(bound)).0, Why::Thinking);
        assert_eq!(a.refused(400, &error("max_tokens: too large")).0, Why::Other);
        let o = Service::OpenAi;
        assert_eq!(o.refused(429, &error("You exceeded your current quota, please check your plan")).0, Why::Credit);
        assert_eq!(o.refused(400, &error("The model `gpt-9` does not exist")).0, Why::Model);
        // What is no such answer is said as it is, on a line, and no more
        // of it than a line.
        let (why, said) = o.refused(502, &"<html>\nBad gateway</html>".repeat(40));
        assert_eq!((why, said.chars().count()), (Why::Busy, 200));
        assert!(!said.contains('\n'));
    }

    #[test]
    fn the_models_a_key_may_use_are_listed() {
        let anthropic = json!({ "data": [
            { "id": "claude-haiku-5-5", "display_name": "Claude Haiku 5.5", "type": "model" },
            { "id": "claude-opus-5-5", "display_name": "", "type": "model" },
            { "id": "bad id", "display_name": "Bad" },
        ], "has_more": false });
        assert_eq!(
            Service::Anthropic.listed(&anthropic.to_string()),
            [
                (String::from("claude-haiku-5-5"), String::from("Claude Haiku 5.5")),
                (String::from("claude-opus-5-5"), String::from("claude-opus-5-5")),
            ]
        );
        let openai = json!({ "object": "list", "data": [
            { "id": "whisper-1" }, { "id": "o3-mini" }, { "id": "gpt-5-mini" }, { "id": "gpt-4o-audio-preview" },
            { "id": "text-embedding-3-small" }, { "id": "gpt-image-1" }, { "id": "gpt-4.1-mini" }, { "id": "tts-1" },
            { "id": "gpt-4o-realtime-preview" }, { "id": "omni-moderation-latest" }, { "id": "dall-e-3" },
        ] });
        let ids: Vec<String> = Service::OpenAi.listed(&openai.to_string()).into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, ["gpt-4.1-mini", "gpt-5-mini", "o3-mini"]);
        assert!(Service::OpenAi.listed("garbage").is_empty());
        assert_eq!(Service::Anthropic.models("http://10.0.2.2:9/", "k").url, "http://10.0.2.2:9/v1/models?limit=1000");
    }

    #[test]
    fn arguments_are_checked_before_a_function_runs() {
        let call =
            |name: &str, arguments: &str| Call { id: "c".into(), name: name.into(), arguments: arguments.into() };
        let definitions = definitions();
        assert_eq!(flaw(&call("open_app", "{\"app\":\"editor\"}"), &definitions), None);
        assert_eq!(flaw(&call("get_status", "{}"), &definitions), None);
        // Cut off where the answer was, or no object: the model is given
        // back what it wrote.
        let cut = flaw(&call("open_app", "{\"app\":\"edi"), &definitions).unwrap();
        assert_eq!(cut, "{\"INVALID_JSON\":\"{\\\"app\\\":\\\"edi\"}");
        assert!(flaw(&call("open_app", "[1]"), &definitions).unwrap().contains("INVALID_JSON"));
        assert!(flaw(&call("open_app", "{}"), &definitions).unwrap().contains("open_app needs: app"));
        assert!(flaw(&call("fly", "{}"), &definitions).unwrap().contains("no function called fly"));
    }

    #[test]
    fn a_stream_of_events_is_taken_apart() {
        let stream = "event: message_start\r\ndata: {\"a\":1}\r\n\r\n: a comment\n\ndata: one\ndata: two\n\n\
                      event: ping\ndata:{\"b\":2}\n\ndata: unfinished";
        for size in [1, 2, 7, 1000] {
            let (mut events, mut out) = (Events::default(), Vec::new());
            for piece in stream.as_bytes().chunks(size) {
                assert!(events.push(piece, &mut out));
            }
            assert_eq!(out, ["{\"a\":1}", "one\ntwo", "{\"b\":2}"], "{size}");
        }
        // An event larger than one may be ends the reading.
        let (mut events, mut out) = (Events::default(), Vec::new());
        assert!(!events.push(&alloc::vec![b'x'; EVENT_BYTES + 1], &mut out));
        let (mut events, mut out) = (Events::default(), Vec::new());
        let lines = "data: 0123456789abcdef\n".repeat(EVENT_BYTES / 16);
        assert!(!events.push(lines.as_bytes(), &mut out));
        assert!(out.is_empty());
    }
}
