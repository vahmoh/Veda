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
#[path = "../../../../verification/unit/services/agent/think/tests.rs"]
mod tests;
