// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `model`.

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
    let tone: Vec<u8> =
        (0..VOICE_RATE / 2).flat_map(|i| (((i as f32 * 0.1).sin() * 8000.0) as i16).to_le_bytes()).collect();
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
    assert_eq!(Piece::read(r#"{"choices":[{"delta":{"role":"assistant","content":null}}]}"#), Some(Piece::default()));
    assert_eq!(Piece::read("not json"), None);
    assert_eq!(Piece::read("[1]"), None);
}
