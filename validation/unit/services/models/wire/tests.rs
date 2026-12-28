// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `models::wire`.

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
