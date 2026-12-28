// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `models::options`.

use super::*;

#[test]
fn a_computer_in_use_fetches_models_where_they_are_published() {
    let options = Options::read(["live", "agent.endpoint=x", "compute.idle=20"]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(options, Options::default());
    // The compute service's test without a card is this service's too.
    let tested = Options::read(["compute.without-card", "models.from=10.0.2.2:8000"]).unwrap_or_else(|e| panic!("{e}"));
    assert!(tested.in_gpu_vm);
    assert_eq!(tested.source.as_deref(), Some("http://10.0.2.2:8000/models/"));
    assert!(Options::read(["models.from=http://x/"]).is_err());
    let entry = &catalogue::CATALOGUE[0];
    assert_eq!(options.url(entry), entry.url);
    assert_eq!(options.idle_seconds, IDLE_SECONDS);
    // Speech is Veda's choice of models, each from where it is published.
    assert_eq!(options.parts(), speech::PARTS);
    let voice = &speech::PARTS[0].files[0];
    assert_eq!(options.speech_url(voice), voice.url);
    assert_eq!(tested.speech_url(voice), "http://10.0.2.2:8000/models/Kokoro-82M-F32.gguf");
}

#[test]
fn a_test_puts_one_file_in_the_place_of_speech() {
    let digest = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    let speech = format!("models.speech=tiny.gguf:4096:{digest}");
    let options = Options::read([speech.as_str(), "models.engine=/system/bin/modelstand", "models.from=10.0.2.2:8000"])
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(options.engine.as_deref(), Some("/system/bin/modelstand"));
    // It is no model of the catalogue's.
    assert!(options.extra.is_empty());
    let parts = options.parts();
    assert_eq!(parts.iter().map(|part| part.role).collect::<Vec<_>>(), [Role::Voice, Role::Ears, Role::Turn]);
    let files = speech::files(&parts);
    assert_eq!(files.len(), 1);
    assert_eq!((files[0].name, files[0].size, files[0].sha256[1]), ("tiny.gguf", 4096, 0x11));
    assert_eq!(options.speech_url(&files[0]), "http://10.0.2.2:8000/models/tiny.gguf");
    // The tests' own file is named in a word.
    let options = Options::read(["models.speech=stand-in"]).unwrap_or_else(|e| panic!("{e}"));
    let files = speech::files(&options.parts());
    assert_eq!((files.len(), files[0].name, files[0].size), (1, STAND_IN.0, STAND_IN.1));
    assert_eq!(Some(files[0].sha256), sha256(STAND_IN.2));
}

#[test]
fn speech_that_came_with_the_system_is_looked_for_where_the_image_has_it() {
    assert_eq!(Options::default().speech_in, speech::FOLDER);
    // A test's image has its stand-in in a folder of its own, so that the
    // other tests are of a system that came without speech.
    let options = Options::read(["models.speech=stand-in", "models.speech-in=/system/tests/speech"])
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(options.speech_in, "/system/tests/speech");
    // Nothing outside the image came with the system.
    for bad in ["models.speech-in=/home/user", "models.speech-in=speech", "models.speech-in="] {
        assert!(Options::read([bad]).is_err(), "{bad}");
    }
}

#[test]
fn a_test_names_its_server_its_models_and_its_engine() {
    let digest = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    let entry = format!("models.entry=tiny:tiny.gguf:4096:{digest}");
    let all = [
        "models.source=http://10.0.2.2:8080/m",
        &entry,
        "models.engine=/system/tests/models/engine",
        "models.idle=3",
        "models.in-memory",
    ];
    let options = Options::read(all).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(options.source.as_deref(), Some("http://10.0.2.2:8080/m/"));
    assert_eq!(options.engine.as_deref(), Some("/system/tests/models/engine"));
    assert_eq!((options.idle_seconds, options.in_memory), (3, true));
    let extra = &options.extra[0];
    assert_eq!((extra.id.as_str(), extra.file.as_str(), extra.size), ("tiny", "tiny.gguf", 4096));
    assert_eq!((extra.sha256[1], extra.sha256[31]), (0x11, 0xff));
    let entry = extra.entry();
    assert_eq!((entry.id, entry.file, entry.size), ("tiny", "tiny.gguf", 4096));
    assert_eq!(options.url(entry), "http://10.0.2.2:8080/m/tiny.gguf");
    assert_eq!(options.url(&catalogue::CATALOGUE[0]), "http://10.0.2.2:8080/m/Qwen3.5-0.8B-Q4_0.gguf");
}

#[test]
fn an_installed_veda_names_its_model_partition() {
    let options = Options::read([
        "home=4606ea6e-27fc-401e-88d6-7cd5b30cce85",
        "models.disk=7CE58C75-2b09-4d19-bc29-9898e54b5137",
    ])
    .unwrap_or_else(|e| panic!("{e}"));
    // As the disk's driver serves it, whatever case it was written in.
    assert_eq!(options.disk.as_deref(), Some("block/gpt-7ce58c75-2b09-4d19-bc29-9898e54b5137"));
    assert_eq!(Options { disk: None, ..options }, Options::default());
}

#[test]
fn what_is_not_understood_is_said() {
    let digest = "0".repeat(64);
    for bad in [
        "models.disk=veda-models".to_string(),
        "models.disk=".to_string(),
        "models.source=ftp://x/".to_string(),
        "models.engine=engine".to_string(),
        "models.speech=tiny.gguf".to_string(),
        format!("models.speech=a/b.gguf:1:{digest}"),
        format!("models.speech=tiny.gguf:big:{digest}"),
        "models.idle=soon".to_string(),
        "models.nothing".to_string(),
        "models.other=1".to_string(),
        "models.entry=tiny:tiny.gguf:4096".to_string(),
        format!("models.entry=Tiny:tiny.gguf:4096:{digest}"),
        format!("models.entry=tiny:a/b:4096:{digest}"),
        format!("models.entry=tiny:tiny.gguf:big:{digest}"),
        format!("models.entry=tiny:tiny.gguf:1:{}", "g".repeat(64)),
        format!("models.entry=tiny:tiny.gguf:1:{digest}:more"),
    ] {
        assert!(Options::read([bad.as_str()]).is_err(), "{bad}");
    }
}
