// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `models::speech`.

use super::*;

#[test]
fn speech_is_one_voice_one_listener_and_one_judge() {
    let roles: Vec<Role> = PARTS.iter().map(|part| part.role).collect();
    assert_eq!(roles, [Role::Voice, Role::Ears, Role::Turn]);
    for part in PARTS {
        assert!(!part.name.is_empty() && !part.licence.is_empty(), "{}", part.name);
        assert!(part.source.starts_with("https://huggingface.co/"), "{}", part.name);
        assert!(!part.files.is_empty(), "{}", part.name);
        for file in part.files {
            // Fetched from its publisher's repository, under the name it is kept by.
            assert!(file.url.starts_with(part.source), "{}", file.name);
            assert!(file.url.ends_with(&format!("/resolve/main/{}", file.name)), "{}", file.name);
            assert!(file.name.ends_with(".gguf") && file.size > MIB, "{}", file.name);
            assert_ne!(file.sha256, [0; 32], "{}", file.name);
        }
    }
    // The voice is a model and what makes its answer sound; the others one file each.
    assert_eq!(of(PARTS, Role::Voice).len(), 2);
    assert_eq!((of(PARTS, Role::Ears).len(), of(PARTS, Role::Turn).len()), (1, 1));
    // No file of speech is a file of the catalogue's.
    for file in files(PARTS) {
        assert!(crate::catalogue::CATALOGUE.iter().all(|entry| entry.file != file.name), "{}", file.name);
    }
    assert_eq!(files(PARTS).len(), 4);
    // Where the system's image has them is no place of the engines' own files.
    assert!(FOLDER.starts_with("/system/models/") && !FOLDER.ends_with('/'));
    assert_eq!(size(PARTS), 61_774_240 + 208_456_512 + 729_650_176 + 10_658_336);
}

#[test]
fn a_language_model_is_left_what_speech_does_not_take() {
    let all = memory(PARTS);
    assert!((1800 * MIB..2048 * MIB).contains(&all), "{all}");
    // Nothing where speech is not here; all of it where it is and nothing runs.
    assert_eq!(set_aside(PARTS, false, false, false, false), 0);
    assert_eq!(set_aside(PARTS, true, false, false, false), all);
    // What runs has its memory already.
    assert_eq!(set_aside(PARTS, true, false, true, true), 0);
    let voice = VOICE_WORKING + 61_774_240 + 208_456_512;
    assert_eq!(set_aside(PARTS, true, false, false, true), voice);
    assert_eq!(set_aside(PARTS, true, false, true, false), all - voice);
    // Models kept in memory, or that came in the system's image, are in memory already.
    assert_eq!(set_aside(PARTS, true, true, false, false), VOICE_WORKING + EARS_WORKING);
    // A stand-in that is one file in every part is counted once.
    let file: &'static [File] =
        Box::leak(Box::new([File { name: "stand-in.gguf", url: "", size: 5 * MIB, sha256: [1; 32] }]));
    let stand_in: Vec<Part> = [Role::Voice, Role::Ears, Role::Turn]
        .map(|role| Part { role, name: "A stand-in", licence: "none", source: "", files: file })
        .to_vec();
    assert_eq!((files(&stand_in).len(), size(&stand_in)), (1, 5 * MIB));
}

#[test]
fn the_engines_get_a_few_threads_each() {
    assert_eq!((voice_threads(1), voice_threads(4), voice_threads(8), voice_threads(20)), (1, 4, 4, 4));
    assert_eq!((ears_threads(0), ears_threads(1), ears_threads(2), ears_threads(20)), (1, 1, 2, 2));
}

#[test]
fn the_voice_is_asked_for_a_sentence() {
    let body =
        speech_body("  Done.\tThe dunes look \"lovely\"\nin the morning light. ").unwrap_or_else(|e| panic!("{e}"));
    let value: Value = serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(value["input"], "Done. The dunes look \"lovely\" in the morning light.");
    assert_eq!((&value["voice"], &value["response_format"]), (&"af_heart".into(), &"pcm".into()));
    assert_eq!(value["speed"], 0.94);
    // One line of JSON, whatever the text holds.
    assert!(!body.contains('\n'));
    // Nothing to say, and more than is said at once.
    for nothing in ["", "   ", "\n\t", "...", "?!"] {
        assert!(speech_body(nothing).is_err(), "{nothing:?}");
    }
    assert!(speech_body(&"a".repeat(SPEAK_BYTES)).is_ok());
    assert!(speech_body(&"a".repeat(SPEAK_BYTES + 1)).is_err());
    assert!(speech_body("Twelve.").is_ok() && speech_body("12").is_ok());
    assert!(speech_body("No.").is_ok_and(|body| body.contains("No\u{200b}.")));
}

#[test]
fn a_sentence_is_followed_by_the_pause_that_belongs_there() {
    let ms = |ms: usize| VOICE_RATE as usize * ms / 1000;
    // The voice's sound: noise of a few steps where it says nothing,
    // a word that begins softly, a gap, a word.
    let quiet = |ms_: usize| (0..ms(ms_)).map(|n| (n % 11) as i16 - 5).collect::<Vec<_>>();
    let word = |ms_: usize| (0..ms(ms_)).map(|n| if n % 2 == 0 { 4000 } else { -4000 }).collect::<Vec<_>>();
    let made = [quiet(374), vec![40, -40, 90], word(500), quiet(200), word(300), quiet(480)].concat();
    let bytes: Vec<u8> = made.iter().flat_map(|sample| sample.to_le_bytes()).collect();
    let played = |text: &str, piece: usize| {
        let mut pace = Pace::of(text);
        let mut out: Vec<u8> = bytes.chunks(piece).flat_map(|piece| pace.sound(piece)).collect();
        out.extend(pace.end());
        out.as_chunks::<2>().0.iter().map(|sample| i16::from_le_bytes(*sample)).collect::<Vec<i16>>()
    };
    let whole = played("Done.", bytes.len());
    // From just before the soft beginning, with the gap between the
    // words, to the pause after the last.
    let words = ms(500) + 3 + ms(200) + ms(300);
    assert_eq!(whole.len(), BEFORE + words + PAUSE);
    assert_eq!(whole[BEFORE..BEFORE + words], made[ms(374)..ms(374) + words]);
    assert!(whole[..BEFORE].iter().chain(&whole[BEFORE + words..]).all(|sample| sample.unsigned_abs() < SILENCE));
    // The same however the sound comes, half samples too.
    for piece in [1, 3, 777, 65_536] {
        assert_eq!(played("Done.", piece), whole, "{piece}");
    }
    // Two sentences are about as far apart as in one text; what goes
    // on is nearer.
    assert_eq!(PAUSE + BEFORE, ms(300));
    for (text, pause) in [
        ("Twelve.", PAUSE),
        ("Are you sure? ", PAUSE),
        ("Rain", PAUSE),
        ("I found three flights,", BREATH),
        ("Here:", BREATH),
    ] {
        assert_eq!(played(text, bytes.len()).len(), BEFORE + words + pause, "{text}");
    }
    // A sound shorter than the pause's silence before and after.
    let mut pace = Pace::of("Oh.");
    assert_eq!(pace.sound(&[0, 16]), [0, 16]);
    assert_eq!(pace.end().len(), 2 * PAUSE);
    // No sound, no pause.
    let mut pace = Pace::of("Hm.");
    assert_eq!(pace.sound(&[1, 0, 2, 0, 3]), [0; 0]);
    assert_eq!(pace.end(), [0; 0]);
}

#[test]
fn the_listener_is_told_a_line_at_a_time() {
    assert_eq!(listen(3, &[]), "{\"id\":3,\"listen\":true,\"words\":\"\"}\n");
    let names = ["Veda".into(), "Hey Veda".into(), " José,\"\\\n\u{1} ".into(), "!".into(), "a".repeat(NAME_BYTES + 1)];
    assert_eq!(listen(4, &names), "{\"id\":4,\"listen\":true,\"words\":\"Veda,Hey Veda,José\"}\n");
    let names: Vec<String> = (0..99).map(|n| n.to_string()).collect();
    assert_eq!(listen(5, &names).matches(',').count(), 2 + NAMES - 1);
    assert_eq!(sound(3, &[0, 1, 2, 255]), "{\"id\":3,\"sound\":\"AAEC/w==\"}\n");
    assert_eq!(sound(3, &[]), "{\"id\":3,\"sound\":\"\"}\n");
    assert_eq!(pause(3), "{\"id\":3,\"pause\":true}\n");
    assert_eq!(end(3), "{\"id\":3,\"end\":true}\n");
    assert_eq!(cancel(3), "{\"id\":3,\"cancel\":true}\n");
    for line in [listen(1, &names), sound(1, &[7; 100]), pause(1), end(1), cancel(1)] {
        assert!(serde_json::from_str::<Value>(&line).is_ok(), "{line}");
        assert_eq!(line.matches('\n').count(), 1);
    }
}

#[test]
fn the_listeners_lines_are_read() {
    assert_eq!(heard(r#"{"ready":true}"#), Heard::Ready);
    assert_eq!(
        heard(r#"{"id":1,"text":"Switch my wall","settled":9}"#),
        Heard::Words { id: 1, text: "Switch my wall".into(), settled: 9 }
    );
    // No further than the text, nor into the middle of a character.
    assert_eq!(
        heard(r#"{"id":1,"text":"café","settled":99}"#),
        Heard::Words { id: 1, text: "café".into(), settled: 5 }
    );
    assert_eq!(heard(r#"{"id":1,"text":"café","settled":4}"#), Heard::Words { id: 1, text: "café".into(), settled: 3 });
    assert_eq!(heard(r#"{"id":1,"text":"hello"}"#), Heard::Words { id: 1, text: "hello".into(), settled: 0 });
    for (turn, likely) in [("0.9891", 989), ("1", 1000), ("7.5", 1000), ("-1", 0)] {
        let line = format!(r#"{{"id":2,"turn":{turn},"whole":"Stop."}}"#);
        assert_eq!(heard(&line), Heard::Turn { id: 2, likely, said: "Stop.".into() });
    }
    assert_eq!(heard(r#"{"id":2,"turn":0.9}"#), Heard::Other);
    assert_eq!(
        heard(r#"{"id":4,"final":"Switch my wallpaper to the dunes."}"#),
        Heard::Final { id: 4, text: "Switch my wallpaper to the dunes.".into() }
    );
    assert_eq!(heard(r#"{"id":4,"final":""}"#), Heard::Final { id: 4, text: String::new() });
    assert_eq!(
        heard(r#"{"id":5,"error":"the sound is not base64 of 16-bit samples"}"#),
        Heard::Failed { id: 5, why: "the sound is not base64 of 16-bit samples".into() }
    );
    let long = format!(r#"{{"id":5,"error":"{}"}}"#, "x".repeat(500));
    assert!(matches!(heard(&long), Heard::Failed { why, .. } if why.len() == 200));
    // What is not the protocol is nothing.
    for other in [
        "",
        "transcribe: loading",
        "[1]",
        r#"{"ready":false}"#,
        r#"{"text":"no id"}"#,
        r#"{"id":"one","text":"x"}"#,
        r#"{"id":1}"#,
        r#"{"id":1,"turn":"soon"}"#,
        r#"{"id":1,"final":7}"#,
    ] {
        assert_eq!(heard(other), Heard::Other, "{other}");
    }
}
