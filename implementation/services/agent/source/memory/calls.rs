// SPDX-FileCopyrightText: © 2026 Saeed Mohammadi Gahrooei
// SPDX-License-Identifier: GPL-3.0-only

//! The memory function's calls (`crate::tools::names::MEMORY`), as the
//! service handles them: made definite before they are classified
//! ([`pin`]), then run ([`run`]).

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde_json::{Value, json};

use super::recall::words;
use super::{MAX_SAID, MAX_TEXT, Memory, Moment, Proposal, Saved, one_line};
use crate::tools;

/// The most memories a search gives.
const SEARCH_LIMIT: usize = 15;
const NO_ID: &str = "which memory? give its id (search gives the ids)";
/// Words that only say whom a memory is about, or how they stand towards
/// it: a memory may use them where the user did not ("Likes jazz" for "I
/// love jazz").
const FRAMING: &str = "user users likes like loves love enjoys enjoy prefers prefer dislikes dislike hates hate wants want lives live \
     works work called named";
/// Words with which the user asks for something to be remembered
/// ("remember that...", "keep in mind...", "don't forget...", "note
/// that...", "save that..."). Searching passes some of them over
/// (`super::recall::words`): these are read as written.
const ASKING: [&str; 7] = ["remember", "memorise", "memorize", "note", "mind", "forget", "save"];
/// Words with which the user asks the agent to stop learning: to stop or
/// pause it, to turn it off, or not to remember, learn or keep notes.
const STOPPING: [&str; 17] = [
    "pause", "stop", "quit", "halt", "off", "enough", "not", "no", "never", "nothing", "don't", "dont", "didn't",
    "won't", "forget", "private", "privacy",
];

/// The id a call names, given as a number or as digits.
fn id_of(args: &Value) -> Option<u64> {
    args["id"].as_u64().or_else(|| args["id"].as_str().and_then(|s| s.trim().parse().ok()))
}

/// Whether a memory is in the user's own words: each of its words is one
/// they said, or only frames it ([`FRAMING`]), and one at least is theirs.
fn in_their_words(text: &str, said: &str) -> bool {
    let theirs: BTreeSet<String> = words(said).into_iter().collect();
    let framing = words(FRAMING);
    let mine = words(text);
    mine.iter().any(|w| theirs.contains(w)) && mine.iter().all(|w| theirs.contains(w) || framing.contains(w))
}

/// Whether the user's words ask for something to be remembered.
fn asks_to_remember(said: &str) -> bool {
    said.split(|c: char| !c.is_alphanumeric()).any(|w| ASKING.iter().any(|a| w.eq_ignore_ascii_case(a)))
}

/// Whether the user's words ask the agent to stop learning ([`STOPPING`]:
/// "don't" read as one word, however its apostrophe is written).
fn asks_to_stop(said: &str) -> bool {
    let apostrophe = |c: char| c == '\'' || c == '\u{2019}';
    said.split(|c: char| !c.is_alphanumeric() && !apostrophe(c))
        .map(|w| w.trim_matches(apostrophe).replace('\u{2019}', "'"))
        .any(|w| STOPPING.iter().any(|s| w.eq_ignore_ascii_case(s)))
}

/// A call made definite before it is classified, if it needs to be (None:
/// as it is). A forget names its memories ([`Memory::pin_forget`]). A
/// remember or an update is refused at once if it would be (a secret, a
/// memory that is not there, learning paused...); else it carries its text
/// as it would be kept, what it changes (`was`), the user's words before it
/// (`said`), whether they asked for it to be remembered (`asked`: only if
/// their words say so) and whether it is to be asked about because words
/// from outside the system reached the model in this conversation and it
/// is not in the user's own words (`outside`, which `crate::tools::risk`
/// reads), whatever the model put there. A pause carries whether the
/// user's words ask for it (`asked`): learning stops for every later
/// conversation, at once only then. Once allowed, it runs as it was asked
/// about.
pub fn pin(m: &Memory, args: &Value, outside: bool, at: &Moment) -> Result<Option<Value>, String> {
    let op = args["operation"].as_str().unwrap_or("");
    let mut pinned = args.clone();
    if let Some(id) = id_of(args) {
        pinned["id"] = json!(id);
    }
    match op {
        "forget" => m.pin_forget(&pinned).map(Some).map_err(String::from),
        "remember" | "update" => {
            let given = Proposal::from_args(args);
            let p = Proposal { asked: given.asked && asks_to_remember(at.said), ..given };
            let was = if op == "update" {
                m.preview_update(id_of(args).ok_or(NO_ID)?, &p, at).map_err(|r| r.to_string())?
            } else {
                match m.preview(&p, at).map_err(|r| r.to_string())? {
                    Saved::Replaced { was, .. } => was,
                    Saved::Added(_) | Saved::Merged(_) => String::new(),
                }
            };
            let text = one_line(p.text, MAX_TEXT);
            pinned["outside"] = json!(outside && !in_their_words(&text, at.said));
            pinned["text"] = json!(text);
            pinned["said"] = json!(one_line(at.said, MAX_SAID));
            pinned["asked"] = json!(p.asked);
            pinned["was"] = json!(was);
            Ok(Some(pinned))
        }
        "pause" => {
            pinned["asked"] = json!(asks_to_stop(at.said));
            Ok(Some(pinned))
        }
        _ => Ok(None),
    }
}

/// Runs a memory call (made definite by [`pin`]): what it did, for the
/// model, or why it did not.
pub fn run(m: &mut Memory, args: &Value, at: &Moment) -> Result<Value, String> {
    let at = Moment { said: args["said"].as_str().unwrap_or(at.said), ..*at };
    let refused = |r: super::Refusal| r.to_string();
    match args["operation"].as_str().unwrap_or("") {
        "remember" => Ok(match m.remember(&Proposal::from_args(args), &at).map_err(refused)? {
            Saved::Added(id) => json!({ "remembered": id }),
            Saved::Merged(id) => {
                json!({ "remembered": id, "note": "it was known already: the memory says it as fully as either did" })
            }
            Saved::Replaced { id, was } => json!({ "remembered": id, "replaced": was }),
        }),
        "update" => {
            let id = id_of(args).ok_or(NO_ID)?;
            let was = m.update(id, &Proposal::from_args(args), &at).map_err(refused)?;
            Ok(json!({ "updated": id, "was": was }))
        }
        "search" => {
            if !m.settings.recall {
                return Err(String::from("the user turned off the use of memories"));
            }
            let found: Vec<(u64, Value)> = m
                .search(args["text"].as_str().unwrap_or(""), SEARCH_LIMIT)
                .into_iter()
                .map(|i| {
                    let mut v = json!({ "id": i.id, "text": i.text.as_str(), "category": i.category.as_str() });
                    if !i.expires.is_empty() {
                        v["until"] = json!(i.expires.as_str());
                    }
                    if i.sensitive {
                        v["sensitive"] = json!(true);
                    }
                    (i.id, v)
                })
                .collect();
            let ids: Vec<u64> = found.iter().map(|(id, _)| *id).collect();
            m.note_used(&ids, at.now);
            Ok(Value::Array(found.into_iter().map(|(_, v)| v).collect()))
        }
        "forget" => {
            let gone = m.forget_ids(&tools::forget_ids(args));
            if gone.is_empty() {
                return Err(String::from("nothing with that id"));
            }
            Ok(json!({ "forgot": gone.iter().map(|i| i.text.as_str()).collect::<Vec<_>>() }))
        }
        "forget_all" => {
            m.forget_all();
            Ok(json!({ "forgot": "everything" }))
        }
        "pause" => {
            m.settings.learn = false;
            Ok(json!({ "learning": "paused" }))
        }
        "resume" => {
            m.settings.learn = true;
            Ok(json!({ "learning": "on" }))
        }
        other => Err(format!("unknown memory operation {other}")),
    }
}

#[cfg(test)]
#[path = "../../../../../verification/unit/services/agent/memory/calls/tests.rs"]
mod tests;
