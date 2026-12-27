// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the `model` command decides without the models service, tested on
//! the host: what its arguments ask for ([`Command::parse`]), how it
//! words sizes and rates ([`bytes`], [`bar`]), the conversation it sends
//! ([`request`]), what it reads in a model's answer ([`Piece`]), the
//! sentences it has the voice say ([`sentences`]) and the recording it
//! has the listener hear ([`recording`]).

use audio::resample::Resampler;
use audio::tags::Tags;
use audio::wav::{self, WavInfo};
use proto::models::{HEARING_RATE, SPEAK_BYTES, VOICE_RATE};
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
  model speech                    the voice and the listener, and how they stand here
  model speech fetch              fetch them
  model speech remove             remove their files
  model speech load               start them now, so that the first word comes at once
  model say [-o FILE] WORDS...    say something in Veda's voice: aloud, or with -o
                                  into a WAV file
  model hear FILE                 what the listener hears in a recording (a WAV file),
                                  as it hears it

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
    Speech,
    FetchSpeech,
    RemoveSpeech,
    LoadSpeech,
    /// Say `words` in the voice: aloud, or into the WAV file `file`.
    Say {
        file: Option<String>,
        words: String,
    },
    /// Have the listener hear the recording `file`.
    Hear {
        file: String,
    },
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
            "speech" => match rest {
                [] => Ok(Command::Speech),
                [what] if what == "status" => Ok(Command::Speech),
                [what] if what == "fetch" || what == "get" => Ok(Command::FetchSpeech),
                [what] if what == "remove" || what == "rm" => Ok(Command::RemoveSpeech),
                [what] if what == "load" => Ok(Command::LoadSpeech),
                [other, ..] => Err(format!("speech takes no {other}")),
            },
            "say" => {
                let (file, words) = match rest {
                    [flag, file, words @ ..] if flag == "-o" || flag == "--output" => (Some(file.clone()), words),
                    [flag] if flag == "-o" || flag == "--output" => return Err("-o names a file".into()),
                    [flag, ..] if flag.starts_with('-') && flag != "--" => {
                        return Err(format!("say has no option {flag}"));
                    }
                    [flag, words @ ..] if flag == "--" => (None, words),
                    words => (None, words),
                };
                let words = words.join(" ");
                if !words.chars().any(char::is_alphanumeric) {
                    return Err("say says what to say".into());
                }
                Ok(Command::Say { file, words })
            }
            "hear" => match rest {
                [file] if !file.starts_with('-') => Ok(Command::Hear { file: file.clone() }),
                [flag] => Err(format!("hear has no option {flag}")),
                _ => Err("hear names one recording".into()),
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

/// `words` as the pieces the voice is asked for, none longer than it
/// takes at once ([`SPEAK_BYTES`]): its sentences, several together where
/// they fit, and a sentence that is too long cut between words.
pub fn sentences(words: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let mut add = |piece: &str| {
        let piece = piece.trim();
        if !piece.chars().any(char::is_alphanumeric) {
            return;
        }
        match all.last_mut() {
            Some(last) if last.len() + 1 + piece.len() <= SPEAK_BYTES => {
                last.push(' ');
                last.push_str(piece);
            }
            _ => all.push(piece.into()),
        }
    };
    let mut sentence = String::new();
    let mut words = words.split_whitespace().peekable();
    while let Some(word) = words.next() {
        // A word no voice says at once is cut where it must be.
        let mut word = word;
        while word.len() > SPEAK_BYTES {
            let cut = (0..=SPEAK_BYTES).rev().find(|at| word.is_char_boundary(*at)).unwrap_or(0);
            add(&std::mem::take(&mut sentence));
            add(&word[..cut]);
            word = &word[cut..];
        }
        if sentence.len() + 1 + word.len() > SPEAK_BYTES {
            add(&std::mem::take(&mut sentence));
        }
        if !sentence.is_empty() {
            sentence.push(' ');
        }
        sentence.push_str(word);
        if word.ends_with(['.', '!', '?', ':', ';']) || words.peek().is_none() {
            add(&std::mem::take(&mut sentence));
        }
    }
    all
}

/// The voice's `sound` (16-bit samples at [`VOICE_RATE`], one channel) as
/// a WAV file.
pub fn spoken(sound: &[u8]) -> Vec<u8> {
    let samples: Vec<i16> = sound.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
    wav::write(&samples, 1, VOICE_RATE, &Tags::default())
}

/// The WAV file `bytes` as the listener takes sound: 16-bit samples at
/// [`HEARING_RATE`], one channel, its channels mixed.
pub fn recording(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let info = WavInfo::parse(bytes).map_err(|e| format!("it is no WAV file Veda reads ({e})"))?;
    let mut stereo = vec![0i16; info.frames as usize * 2];
    let frames = wav::read_stereo(&info, bytes, 0, &mut stereo);
    let mono: Vec<i16> =
        stereo[..frames * 2].as_chunks::<2>().0.iter().map(|[l, r]| ((*l as i32 + *r as i32) / 2) as i16).collect();
    if mono.is_empty() {
        return Err("there is no sound in it".into());
    }
    let heard = Resampler::process_all(info.rate, HEARING_RATE, 1, &mono);
    Ok(heard.iter().flat_map(|sample| sample.to_le_bytes()).collect())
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
#[path = "../../../../verification/unit/applications/model/tests.rs"]
mod tests;
