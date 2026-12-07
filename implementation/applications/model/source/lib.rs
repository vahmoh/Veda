// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the `model` command decides without the models service, tested on
//! the host: what its arguments ask for ([`Command::parse`]), how it
//! words sizes and rates ([`bytes`], [`bar`]), the conversation it sends
//! ([`request`]) and what it reads in a model's answer ([`Piece`]).

use serde_json::{Value, json};

pub const USAGE: &str = "\
usage: model COMMAND [ARGUMENTS]

  model status                    this computer, the engine, and the model Veda suggests
  model list                      the models Veda offers, and how each stands here
  model fetch [MODEL]             fetch a model (the suggested one, if none is named)
  model stop                      stop the fetch under way; what has arrived is kept
  model remove MODEL              remove a model's file
  model ask [-m MODEL] WORDS...   ask a model one thing
  model chat [MODEL]              talk with a model; an empty line or Ctrl-D ends it
  model load [MODEL]              load a model now, so that its first answer comes at once
  model unload                    stop the engine: its memory is the computer's again
  model cuda [--agree]            fetch NVIDIA's CUDA libraries, which models run on a
                                  graphics card with; --agree says that you have read
                                  NVIDIA's licence for them and agree to it
  model cuda remove               remove them

Where no model is named, the one that is loaded answers, else the best of
those that are here.
";

/// What the command was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Status,
    List,
    Fetch {
        id: Option<String>,
    },
    Stop,
    Remove {
        id: String,
    },
    Ask {
        id: Option<String>,
        words: String,
    },
    Chat {
        id: Option<String>,
    },
    Load {
        id: Option<String>,
    },
    Unload,
    /// Fetch NVIDIA's CUDA libraries; `agree`: the person said on the
    /// command line that they agree to NVIDIA's licence.
    Cuda {
        agree: bool,
    },
    RemoveCuda,
}

impl Command {
    /// Reads the command's arguments; `Err` says what is wrong with them.
    pub fn parse(args: &[String]) -> Result<Command, String> {
        let Some((command, rest)) = args.split_first() else { return Ok(Command::Help) };
        let none = || match rest.first() {
            Some(other) => Err(format!("{command} takes no {other}")),
            None => Ok(()),
        };
        let one = || match rest {
            [] => Ok(None),
            [id] if !id.starts_with('-') => Ok(Some(id.clone())),
            [flag] => Err(format!("{command} has no option {flag}")),
            _ => Err(format!("{command} takes one model")),
        };
        match command.as_str() {
            "-h" | "--help" | "help" => Ok(Command::Help),
            "status" => none().map(|()| Command::Status),
            "list" | "ls" => none().map(|()| Command::List),
            "stop" => none().map(|()| Command::Stop),
            "unload" => none().map(|()| Command::Unload),
            "fetch" | "get" => one().map(|id| Command::Fetch { id }),
            "chat" => one().map(|id| Command::Chat { id }),
            "load" => one().map(|id| Command::Load { id }),
            "remove" | "rm" => match one()? {
                Some(id) => Ok(Command::Remove { id }),
                None => Err("remove names a model".into()),
            },
            "cuda" => match rest {
                [] => Ok(Command::Cuda { agree: false }),
                [flag] if flag == "--agree" => Ok(Command::Cuda { agree: true }),
                [what] if what == "remove" || what == "rm" => Ok(Command::RemoveCuda),
                [other, ..] => Err(format!("cuda takes no {other}")),
            },
            "ask" => {
                let (id, words) = match rest {
                    [flag, id, words @ ..] if flag == "-m" || flag == "--model" => (Some(id.clone()), words),
                    [flag] if flag == "-m" || flag == "--model" => return Err("-m names a model".into()),
                    [flag, ..] if flag.starts_with('-') && flag != "--" => {
                        return Err(format!("ask has no option {flag}"));
                    }
                    [flag, words @ ..] if flag == "--" => (None, words),
                    words => (None, words),
                };
                let words = words.join(" ");
                if words.trim().is_empty() {
                    return Err("ask says what to ask".into());
                }
                Ok(Command::Ask { id, words })
            }
            other => Err(format!("there is no command {other}")),
        }
    }
}

/// A size as people read it: `537 MiB`, `5.3 GiB`.
pub fn bytes(n: u64) -> String {
    const GIB: u64 = 1 << 30;
    const MIB: u64 = 1 << 20;
    if n >= 10 * GIB {
        format!("{} GiB", (n + GIB / 2) / GIB)
    } else if n >= GIB {
        format!("{:.1} GiB", n as f64 / GIB as f64)
    } else if n >= MIB {
        format!("{} MiB", (n + MIB / 2) / MIB)
    } else {
        format!("{} KiB", n.div_ceil(1024))
    }
}

/// How far `done` of `total` is, as a line of `width` marks:
/// `[#########...........]  45%`.
pub fn bar(done: u64, total: u64, width: usize) -> String {
    let part = if total == 0 { 0.0 } else { (done.min(total) as f64) / total as f64 };
    let full = (part * width as f64) as usize;
    format!("[{}{}] {:3.0}%", "#".repeat(full), ".".repeat(width - full), (part * 100.0).floor())
}

/// One thing said in a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    /// `user` or `assistant`.
    pub role: &'static str,
    pub text: String,
}

/// The conversation `turns` as the models service takes it: the body of a
/// request to OpenAI's chat completions.
pub fn request(turns: &[Turn]) -> Vec<u8> {
    let messages: Vec<Value> = turns.iter().map(|t| json!({"role": t.role, "content": t.text})).collect();
    json!({ "messages": messages }).to_string().into_bytes()
}

/// What one object of a model's answer holds, of what the command shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Piece {
    /// More of what the model thinks before it answers.
    pub thinking: String,
    /// More of the answer.
    pub text: String,
    /// At the end: the tokens of the answer, and how many came a second.
    pub tokens: Option<u64>,
    pub rate: Option<f64>,
}

impl Piece {
    /// Reads one `chat.completion.chunk`, as JSON; `None` if it is none.
    pub fn read(json: &str) -> Option<Piece> {
        let value: Value = serde_json::from_str(json).ok()?;
        let object = value.as_object()?;
        let delta = value.pointer("/choices/0/delta");
        let part = |name: &str| {
            delta.and_then(|d| d.get(name)).and_then(Value::as_str).map(str::to_string).unwrap_or_default()
        };
        let timings = object.get("timings");
        Some(Piece {
            thinking: part("reasoning_content"),
            text: part("content"),
            tokens: timings
                .and_then(|t| t.get("predicted_n"))
                .and_then(Value::as_u64)
                .or_else(|| value.pointer("/usage/completion_tokens").and_then(Value::as_u64)),
            rate: timings.and_then(|t| t.get("predicted_per_second")).and_then(Value::as_f64),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Command, String> {
        let args: Vec<String> = line.split_whitespace().map(String::from).collect();
        Command::parse(&args)
    }

    #[test]
    fn the_arguments_say_what_to_do() {
        assert_eq!(parse(""), Ok(Command::Help));
        assert_eq!(parse("status"), Ok(Command::Status));
        assert_eq!(parse("list"), Ok(Command::List));
        assert_eq!(parse("fetch"), Ok(Command::Fetch { id: None }));
        assert_eq!(parse("fetch qwen3.5-4b"), Ok(Command::Fetch { id: Some("qwen3.5-4b".into()) }));
        assert_eq!(parse("remove qwen3.5-4b"), Ok(Command::Remove { id: "qwen3.5-4b".into() }));
        assert_eq!(parse("chat"), Ok(Command::Chat { id: None }));
        assert_eq!(parse("unload"), Ok(Command::Unload));
        assert_eq!(parse("cuda"), Ok(Command::Cuda { agree: false }));
        assert_eq!(parse("cuda --agree"), Ok(Command::Cuda { agree: true }));
        assert_eq!(parse("cuda remove"), Ok(Command::RemoveCuda));
        assert!(parse("cuda --yes").is_err());
        assert_eq!(
            parse("ask -m qwen3.5-2b why is the sky blue?"),
            Ok(Command::Ask { id: Some("qwen3.5-2b".into()), words: "why is the sky blue?".into() })
        );
        assert_eq!(parse("ask hello there"), Ok(Command::Ask { id: None, words: "hello there".into() }));
    }

    #[test]
    fn arguments_that_make_no_sense_are_refused() {
        assert!(parse("remove").is_err());
        assert!(parse("status now").is_err());
        assert!(parse("fetch a b").is_err());
        assert!(parse("fetch --all").is_err());
        assert!(parse("ask").is_err());
        assert!(parse("ask -m").is_err());
        assert!(parse("ask -m qwen3.5-2b").is_err());
        assert!(parse("ask --fast hello").is_err());
        assert!(parse("dance").is_err());
    }

    #[test]
    fn sizes_and_progress_read_as_people_read_them() {
        assert_eq!(bytes(563_036_064), "537 MiB");
        assert_eq!(bytes(5_680_522_464), "5.3 GiB");
        assert_eq!(bytes(20_542_732_576), "19 GiB");
        assert_eq!(bytes(900), "1 KiB");
        assert_eq!(bar(0, 100, 10), "[..........]   0%");
        assert_eq!(bar(45, 100, 10), "[####......]  45%");
        assert_eq!(bar(100, 100, 10), "[##########] 100%");
        assert_eq!(bar(7, 0, 4), "[....]   0%");
    }

    #[test]
    fn a_conversation_is_sent_as_messages() {
        let turns = [Turn { role: "user", text: "Say \"hi\"".into() }, Turn { role: "assistant", text: "hi".into() }];
        let sent: Value = serde_json::from_slice(&request(&turns)).unwrap();
        assert_eq!(sent["messages"][0]["role"], "user");
        assert_eq!(sent["messages"][0]["content"], "Say \"hi\"");
        assert_eq!(sent["messages"][1]["role"], "assistant");
    }

    #[test]
    fn an_answer_is_read_piece_by_piece() {
        let said = Piece::read(r#"{"choices":[{"delta":{"content":"Hel"}}],"object":"chat.completion.chunk"}"#);
        assert_eq!(said, Some(Piece { text: "Hel".into(), ..Piece::default() }));
        let thought = Piece::read(r#"{"choices":[{"delta":{"reasoning_content":"Hm."}}]}"#);
        assert_eq!(thought.map(|p| p.thinking), Some("Hm.".into()));
        let end = Piece::read(
            r#"{"choices":[],"usage":{"completion_tokens":12},"timings":{"predicted_n":12,"predicted_per_second":61.5}}"#,
        );
        assert_eq!(end, Some(Piece { tokens: Some(12), rate: Some(61.5), ..Piece::default() }));
        // A role alone, an empty choice, a null: nothing to show.
        assert_eq!(
            Piece::read(r#"{"choices":[{"delta":{"role":"assistant","content":null}}]}"#),
            Some(Piece::default())
        );
        assert_eq!(Piece::read("not json"), None);
        assert_eq!(Piece::read("[1]"), None);
    }
}
