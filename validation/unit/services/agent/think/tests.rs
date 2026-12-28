// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::think`.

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
    assert!(Service::OpenAi.ahead("https://api.openai.com", key, "gpt-4.1-mini", &brief(), &definitions()).is_none());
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
    let sent =
        Service::Anthropic.request("http://10.0.2.2:1", "test", "claude-opus-5-5", &history, &brief(), &definitions());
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
    let sent = Service::OpenAi.request("https://api.openai.com", "sk-key", "gpt-5", &history, &brief(), &definitions());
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
    let sent =
        Service::Anthropic.request("http://10.0.2.2:1", "test", "claude-haiku-5-5", &history, &brief(), &definitions());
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
    let sent =
        Service::OpenAi.request("https://api.openai.com", "sk-key", "gpt-4.1-mini", &history, &brief(), &definitions());
    let body: Value = serde_json::from_slice(&sent.body).unwrap();
    assert_eq!(body["messages"][3], json!({ "role": "tool", "tool_call_id": "toolu_1", "content": "{\"ok\":true}" }));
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
    let call = |name: &str, arguments: &str| Call { id: "c".into(), name: name.into(), arguments: arguments.into() };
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
