// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the service and the engine say to each other, over the engine's
//! standard input and output: one JSON object a line, each way (Veda's
//! patch of llama.cpp, `tools/server/server-stdio.h`).
//!
//! The service asks ([`request`]) by a number of its own and a path of
//! llama.cpp's server, with the body the path takes; the engine answers
//! with that number, whole ([`Said::Whole`]) or, for an answer that is
//! made as it goes, in pieces and then their end ([`Said::Piece`],
//! [`Said::Done`]). An answer that is not text, which a voice's sound is
//! not, comes as base64 ([`Said::Sound`]). [`cancel`] stops a request
//! that is being answered.
//!
//! A conversation is a request to OpenAI's chat completions. What a
//! caller sent of one is not handed to the engine as it came
//! ([`chat_body`]): it is read as JSON, must be a conversation, and keeps
//! only what a conversation is made of; the service sets what is its own
//! to decide. The engine's answer comes as server-sent events, which
//! [`Events`] takes apart into the JSON objects a caller is sent.
//!
//! Whatever the engine says is read as untrusted, like anything a model
//! had a hand in: a line that is not the protocol is no answer, and none
//! of it is believed beyond what it is.

use base64ct::{Base64, Encoding};
use serde_json::{Map, Value};

/// The paths asked of the engine: whether it is ready, and a
/// conversation.
pub const HEALTH: &str = "/health";
pub const CHAT: &str = "/v1/chat/completions";

/// The most bytes of a line the engine says that are read as one: more
/// than any piece of an answer or any error it sends.
pub const MAX_LINE: usize = 4 << 20;

/// The line that asks the engine for `path` as request `id`; `body` is
/// the request's body, JSON already.
pub fn request(id: u64, path: &str, body: Option<&str>) -> String {
    let path = Value::String(path.into());
    match body {
        Some(body) => format!("{{\"id\":{id},\"path\":{path},\"body\":{body}}}\n"),
        None => format!("{{\"id\":{id},\"path\":{path}}}\n"),
    }
}

/// The line that stops request `id`.
pub fn cancel(id: u64) -> String {
    format!("{{\"id\":{id},\"cancel\":true}}\n")
}

/// What the engine said in one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// The whole answer to request `id`, with HTTP's status for it.
    Whole { id: u64, status: u16, data: String },
    /// A piece of the answer to request `id`.
    Piece { id: u64, status: u16, text: String },
    /// An answer to request `id` that is not text, or a piece of one
    /// (`whole` says which): its bytes, and the type the engine says they
    /// are of (`audio/pcm;rate=24000;...`).
    Sound { id: u64, status: u16, kind: String, bytes: Vec<u8>, whole: bool },
    /// The answer to request `id` has ended.
    Done { id: u64 },
    /// Not the protocol: something a library printed.
    Other,
}

/// Reads a line the engine said.
pub fn said(line: &str) -> Said {
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(line) else { return Said::Other };
    let Some(id) = object.get("id").and_then(Value::as_u64) else { return Said::Other };
    if object.get("done").and_then(Value::as_bool) == Some(true) {
        return Said::Done { id };
    }
    let status = object.get("status").and_then(Value::as_u64).and_then(|s| u16::try_from(s).ok());
    let text = |key: &str| object.get(key).and_then(Value::as_str).map(String::from);
    let sound = |encoded: String, whole| {
        let (Some(status), Some(kind)) = (status, text("type")) else { return Said::Other };
        match Base64::decode_vec(&encoded) {
            Ok(bytes) => Said::Sound { id, status, kind, bytes, whole },
            Err(_) => Said::Other,
        }
    };
    match (status, text("data"), text("chunk"), text("data64"), text("chunk64")) {
        (Some(status), Some(data), None, None, None) => Said::Whole { id, status, data },
        (Some(status), None, Some(text), None, None) => Said::Piece { id, status, text },
        (_, None, None, Some(encoded), None) => sound(encoded, true),
        (_, None, None, None, Some(encoded)) => sound(encoded, false),
        _ => Said::Other,
    }
}

/// The rate of the sound an engine says it sends (`rate=` in the type of
/// a [`Said::Sound`]), if it is one channel of 16-bit samples as the
/// voice's is; `None` for anything else, which is not played.
pub fn sample_rate(kind: &str) -> Option<u32> {
    let mut parts = kind.split(';').map(str::trim);
    if parts.next() != Some("audio/pcm") {
        return None;
    }
    let (mut rate, mut bits, mut signed) = (None, false, false);
    for part in parts {
        match part.split_once('=') {
            Some(("rate", value)) => rate = value.parse::<u32>().ok(),
            Some(("bits", "16")) => bits = true,
            Some(("encoding", "signed-int")) => signed = true,
            _ => {}
        }
    }
    rate.filter(|&rate| bits && signed && (8000..=192_000).contains(&rate))
}

/// What the engine says went wrong, from the body of an answer that is
/// an error (`{"error": {"message": ...}}`); the body's start where it is
/// none.
pub fn error_of(data: &str) -> String {
    let message = serde_json::from_str::<Value>(data)
        .ok()
        .and_then(|v| v.get("error")?.get("message")?.as_str().map(String::from));
    message.unwrap_or_else(|| data.chars().take(200).collect())
}

/// What a caller's conversation may carry to the engine: what a
/// conversation is made of, and how the model is to answer it. Nothing
/// that names a file, a program or a place for the engine to reach.
const KEPT: [&str; 23] = [
    "messages",
    "tools",
    "tool_choice",
    "parallel_tool_calls",
    "temperature",
    "top_p",
    "top_k",
    "min_p",
    "presence_penalty",
    "frequency_penalty",
    "repeat_penalty",
    "max_tokens",
    "max_completion_tokens",
    "stop",
    "seed",
    "response_format",
    "chat_template_kwargs",
    "reasoning_format",
    "reasoning_effort",
    "reasoning_budget_tokens",
    "cache_prompt",
    "logit_bias",
    "n_predict",
];

/// How the catalogue's models are sampled where a caller does not say:
/// their makers' recommendations for the Qwen family (Qwen3's model
/// card), for an answer and for thought before one. The engine's own
/// defaults are a looser fit, and the small models wander with them.
const ANSWERING: [(&str, f64); 3] = [("temperature", 0.7), ("top_p", 0.8), ("top_k", 20.0)];
const THINKING: [(&str, f64); 3] = [("temperature", 0.6), ("top_p", 0.95), ("top_k", 20.0)];

/// The most tokens of thought before an answer, where a caller asks for
/// thought and sets no bound: a small model can think in circles.
const THOUGHT_TOKENS: u64 = 2048;

/// The body the engine is sent for the conversation a caller sent
/// (`request`, JSON): its messages and what else a conversation is made
/// of ([`KEPT`]), answered as it is made, with the count of tokens at the
/// end. `Err` in words for what is no conversation.
///
/// What the caller left open, the service decides:
///
/// - **Thought.** A model thinks before it answers only where the
///   caller asks it to (`chat_template_kwargs.enable_thinking`): an
///   answer that starts at once is what a conversation wants, and the
///   small models answer no better for thinking. Thought that is asked
///   for is bounded ([`THOUGHT_TOKENS`]).
/// - **Sampling**, as the family's makers recommend ([`ANSWERING`],
///   [`THINKING`]).
/// - **The answer's length**: at most `most` tokens, so that a model
///   that repeats itself ends.
pub fn chat_body(request: &[u8], most: u32) -> Result<String, String> {
    let text = core::str::from_utf8(request).map_err(|_| String::from("the request is not text"))?;
    let Ok(Value::Object(asked)) = serde_json::from_str::<Value>(text) else {
        return Err("the request is not a JSON object".into());
    };
    if !asked.get("messages").and_then(Value::as_array).is_some_and(|m| !m.is_empty()) {
        return Err("the request has no messages".into());
    }
    let mut body = Map::new();
    for (key, value) in asked {
        if KEPT.contains(&key.as_str()) {
            body.insert(key, value);
        }
    }
    let kwargs = body.entry("chat_template_kwargs").or_insert_with(|| Value::Object(Map::new()));
    if !kwargs.is_object() {
        *kwargs = Value::Object(Map::new());
    }
    let thinks = kwargs.get("enable_thinking").and_then(Value::as_bool).unwrap_or(false);
    if let Value::Object(kwargs) = kwargs {
        kwargs.insert("enable_thinking".into(), Value::Bool(thinks));
    }
    if thinks {
        body.entry("reasoning_budget_tokens").or_insert_with(|| Value::from(THOUGHT_TOKENS));
    }
    for (name, value) in if thinks { THINKING } else { ANSWERING } {
        body.entry(name).or_insert_with(|| Value::from(value));
    }
    if !["max_tokens", "max_completion_tokens", "n_predict"].iter().any(|name| body.contains_key(*name)) {
        body.insert("max_tokens".into(), Value::from(most));
    }
    body.insert("stream".into(), Value::Bool(true));
    let mut usage = Map::new();
    usage.insert("include_usage".into(), Value::Bool(true));
    body.insert("stream_options".into(), Value::Object(usage));
    serde_json::to_string(&Value::Object(body)).map_err(|e| e.to_string())
}

/// The engine's answer to a conversation, taken apart: it comes as
/// server-sent events (`data: {...}`, a blank line after each), in pieces
/// that end anywhere.
#[derive(Default)]
pub struct Events {
    pending: String,
}

impl Events {
    /// Takes `text`, the next of the answer: the data of the events it
    /// completes, in order, each one JSON object of the answer. The
    /// event that says the answer is over (`[DONE]`) is none of them.
    pub fn push(&mut self, text: &str) -> Vec<String> {
        self.pending.push_str(text);
        let mut out = Vec::new();
        while let Some(end) = self.pending.find("\n\n") {
            let event: String = self.pending.drain(..end + 2).collect();
            for line in event.lines() {
                if let Some(data) = line.strip_prefix("data:").map(str::trim)
                    && !data.is_empty()
                    && data != "[DONE]"
                {
                    out.push(data.to_string());
                }
            }
        }
        // An engine that sends no end of an event is not sending events.
        if self.pending.len() > MAX_LINE {
            self.pending.clear();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_one_line_of_json() {
        let line = request(7, CHAT, Some(r#"{"messages":[]}"#));
        assert_eq!(line, "{\"id\":7,\"path\":\"/v1/chat/completions\",\"body\":{\"messages\":[]}}\n");
        assert!(serde_json::from_str::<Value>(&line).is_ok());
        assert_eq!(request(1, HEALTH, None), "{\"id\":1,\"path\":\"/health\"}\n");
        assert_eq!(cancel(7), "{\"id\":7,\"cancel\":true}\n");
    }

    #[test]
    fn the_engines_lines_are_read() {
        assert_eq!(
            said(r#"{"id":1,"status":200,"data":"{\"status\":\"ok\"}"}"#),
            Said::Whole { id: 1, status: 200, data: r#"{"status":"ok"}"#.into() }
        );
        assert_eq!(
            said(r#"{"id":2,"status":200,"chunk":"data: {}\n\n"}"#),
            Said::Piece { id: 2, status: 200, text: "data: {}\n\n".into() }
        );
        assert_eq!(said(r#"{"id":2,"done":true}"#), Said::Done { id: 2 });
        // What is not the protocol is nothing.
        for other in [
            "",
            "llama_model_load: loading",
            "[1,2]",
            r#"{"status":200,"data":"x"}"#,
            r#"{"id":"one","status":200,"data":"x"}"#,
            r#"{"id":1,"status":200}"#,
            r#"{"id":1,"status":200,"data":"x","chunk":"y"}"#,
            r#"{"id":1,"status":99999,"data":"x"}"#,
            r#"{"id":1,"data":"x"}"#,
            r#"{"id":1,"status":200,"data64":"AAEC"}"#,
            r#"{"id":1,"status":200,"type":"audio/pcm","data64":"not base64"}"#,
            r#"{"id":1,"status":200,"type":"audio/pcm","data64":"AAEC","data":"x"}"#,
            r#"{"id":1,"type":"audio/pcm","data64":"AAEC"}"#,
        ] {
            assert_eq!(said(other), Said::Other, "{other}");
        }
    }

    #[test]
    fn what_is_not_text_comes_as_base64() {
        let kind = "audio/pcm;rate=24000;encoding=signed-int;bits=16";
        assert_eq!(
            said(&format!(r#"{{"id":4,"status":200,"type":"{kind}","data64":"AAEC/w=="}}"#)),
            Said::Sound { id: 4, status: 200, kind: kind.into(), bytes: vec![0, 1, 2, 255], whole: true }
        );
        assert_eq!(
            said(&format!(r#"{{"id":4,"status":200,"type":"{kind}","chunk64":""}}"#)),
            Said::Sound { id: 4, status: 200, kind: kind.into(), bytes: Vec::new(), whole: false }
        );
        assert_eq!(sample_rate(kind), Some(24_000));
        assert_eq!(sample_rate("audio/pcm; bits=16; encoding=signed-int; rate=16000"), Some(16_000));
        // Anything else is not the voice's sound.
        for other in [
            "audio/wav",
            "audio/pcm",
            "audio/pcm;rate=24000",
            "audio/pcm;rate=24000;encoding=float;bits=32",
            "audio/pcm;rate=0;encoding=signed-int;bits=16",
            "audio/pcm;rate=fast;encoding=signed-int;bits=16",
            "application/json",
            "",
        ] {
            assert_eq!(sample_rate(other), None, "{other}");
        }
    }

    #[test]
    fn an_error_is_told_in_the_engines_words() {
        let body = r#"{"error":{"message":"Loading model","type":"unavailable_error","code":503}}"#;
        assert_eq!(error_of(body), "Loading model");
        assert_eq!(error_of("no JSON"), "no JSON");
        assert_eq!(error_of(&"x".repeat(500)).len(), 200);
    }

    #[test]
    fn a_conversation_keeps_what_a_conversation_is_made_of() {
        let asked = br#"{"model":"other","messages":[{"role":"user","content":"hi"}],"tools":[],"stream":false,
            "temperature":0.5,"slot_save_path":"/x","lora":[{"path":"/y"}],"max_tokens":64}"#;
        let body = chat_body(asked, 8192).unwrap_or_else(|e| panic!("{e}"));
        let value: Value = serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(value["messages"][0]["content"], "hi");
        assert_eq!(value["stream"], true);
        assert_eq!(value["stream_options"]["include_usage"], true);
        assert_eq!(value["max_tokens"], 64);
        assert_eq!(value["temperature"], 0.5);
        assert!(value["tools"].is_array());
        for dropped in ["model", "slot_save_path", "lora"] {
            assert!(value.get(dropped).is_none(), "{dropped}");
        }
        assert!(!body.contains('\n'));
    }

    #[test]
    fn what_is_no_conversation_is_refused() {
        for bad in [&b"\xff"[..], b"[]", b"{", b"{}", br#"{"messages":[]}"#, br#"{"messages":"hi"}"#] {
            assert!(chat_body(bad, 8192).is_err(), "{:?}", String::from_utf8_lossy(bad));
        }
    }

    fn sent(asked: &str) -> Value {
        let body = chat_body(asked.as_bytes(), 8192).unwrap_or_else(|e| panic!("{e}"));
        serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn a_model_answers_at_once_unless_asked_to_think() {
        let plain = sent(r#"{"messages":[{"role":"user","content":"hi"}]}"#);
        assert_eq!(plain["chat_template_kwargs"]["enable_thinking"], false);
        assert_eq!((&plain["temperature"], &plain["top_p"], &plain["top_k"]), (&0.7.into(), &0.8.into(), &20.0.into()));
        assert_eq!(plain["max_tokens"], 8192);
        assert!(plain.get("reasoning_budget_tokens").is_none());
        // Thought that is asked for is bounded, and sampled as thought is.
        let thinks =
            sent(r#"{"messages":[{"role":"user","content":"hi"}],"chat_template_kwargs":{"enable_thinking":true}}"#);
        assert_eq!(thinks["chat_template_kwargs"]["enable_thinking"], true);
        assert_eq!(thinks["reasoning_budget_tokens"], 2048);
        assert_eq!((&thinks["temperature"], &thinks["top_p"]), (&0.6.into(), &0.95.into()));
        // What the caller said stands.
        let own = sent(
            r#"{"messages":[{"role":"user","content":"hi"}],"chat_template_kwargs":{"enable_thinking":true},
               "reasoning_budget_tokens":64,"top_p":0.5,"max_completion_tokens":100}"#,
        );
        assert_eq!((&own["reasoning_budget_tokens"], &own["top_p"]), (&64.into(), &0.5.into()));
        assert_eq!(own["max_completion_tokens"], 100);
        assert!(own.get("max_tokens").is_none());
        // Whatever stands where the choice of thought belongs is not handed on.
        let odd = sent(r#"{"messages":[{"role":"user","content":"hi"}],"chat_template_kwargs":"think"}"#);
        assert_eq!(odd["chat_template_kwargs"]["enable_thinking"], false);
    }

    #[test]
    fn events_are_taken_apart_wherever_the_pieces_end() {
        let mut events = Events::default();
        assert!(events.push("data: {\"a\"").is_empty());
        assert_eq!(events.push(":1}\n\ndata: {\"b\":2}\n\ndata: [DO"), [r#"{"a":1}"#, r#"{"b":2}"#]);
        assert!(events.push("NE]\n\n").is_empty());
        // An event of another kind, and one with no data, are passed over.
        assert!(events.push(": comment\n\nevent: ping\n\ndata:\n\n").is_empty());
        assert_eq!(events.push("data:{\"c\":3}\n\n"), [r#"{"c":3}"#]);
    }
}
