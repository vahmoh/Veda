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
        assert_eq!(parse("speech"), Ok(Command::Speech));
        assert_eq!(parse("speech fetch"), Ok(Command::FetchSpeech));
        assert_eq!(parse("speech remove"), Ok(Command::RemoveSpeech));
        assert_eq!(parse("speech load"), Ok(Command::LoadSpeech));
        assert_eq!(parse("say good morning"), Ok(Command::Say { file: None, words: "good morning".into() }));
        assert_eq!(
            parse("say -o hello.wav good morning"),
            Ok(Command::Say { file: Some("hello.wav".into()), words: "good morning".into() })
        );
        assert_eq!(parse("hear hello.wav"), Ok(Command::Hear { file: "hello.wav".into() }));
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
        assert!(parse("speech now").is_err());
        assert!(parse("say").is_err());
        assert!(parse("say ...").is_err());
        assert!(parse("say -o").is_err());
        assert!(parse("say -o hello.wav").is_err());
        assert!(parse("say --loud hello").is_err());
        assert!(parse("hear").is_err());
        assert!(parse("hear a.wav b.wav").is_err());
        assert!(parse("hear --fast").is_err());
    }

    #[test]
    fn what_is_said_goes_to_the_voice_in_pieces_it_takes() {
        assert_eq!(sentences("Good morning."), ["Good morning."]);
        // Sentences that fit together are said together.
        assert_eq!(sentences("One.  Two!\nThree?"), ["One. Two! Three?"]);
        assert!(sentences(" ... ").is_empty());
        // What does not fit at once is cut at a sentence's end,
        let sentence = "The wallpaper is the dunes now. ";
        let long = sentence.repeat(40);
        let pieces = sentences(&long);
        assert!(pieces.len() > 1);
        assert!(pieces.iter().all(|piece| piece.len() <= SPEAK_BYTES && piece.ends_with('.')));
        assert_eq!(pieces.join(" "), long.trim());
        // between words where a sentence has no end,
        let endless = "word ".repeat(300);
        let pieces = sentences(&endless);
        assert!(pieces.iter().all(|piece| piece.len() <= SPEAK_BYTES && piece.ends_with("word")));
        assert_eq!(pieces.join(" "), endless.trim());
        // and anywhere in a word that is itself too long, a letter kept whole.
        let word = format!("a{}", "é".repeat(SPEAK_BYTES));
        let pieces = sentences(&word);
        assert_eq!(pieces.iter().map(String::len).collect::<Vec<_>>(), [SPEAK_BYTES - 1, SPEAK_BYTES, 2]);
        assert_eq!(pieces.concat(), word);
    }

    #[test]
    fn what_the_voice_said_is_a_recording_the_listener_hears() {
        // Half a second of the voice: a tone, as samples at 24 kHz.
        let tone: Vec<u8> = (0..VOICE_RATE / 2)
            .flat_map(|i| (((i as f32 * 0.1).sin() * 8000.0) as i16).to_le_bytes())
            .collect();
        let file = spoken(&tone);
        let info = WavInfo::parse(&file).unwrap();
        assert_eq!((info.rate, info.channels, info.frames), (VOICE_RATE, 1, u64::from(VOICE_RATE / 2)));
        // The listener is sent it at its own rate.
        let heard = recording(&file).unwrap();
        assert_eq!(heard.len(), HEARING_RATE as usize / 2 * 2);
        assert!(heard.as_chunks::<2>().0.iter().any(|pair| i16::from_le_bytes(*pair).abs() > 4000));
        // What is no recording is said to be none.
        assert!(recording(b"not a recording").is_err());
        assert!(recording(&spoken(&[])).is_err());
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
