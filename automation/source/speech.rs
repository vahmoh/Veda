// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The models of speech in a system image: the voice and the listener,
//! which the agent speaks and hears with on the computer from the moment
//! it starts (`documentation/MODELS.md`, Speech).
//!
//! `iso` puts them in its image unless it is told not to (`--no-speech`);
//! the other commands do when they are asked to (`--speech`). Which models
//! they are, where their publishers have them and what each file's size and
//! SHA-256 are is the models service's to say
//! ([`models::speech::PARTS`]), as is where in the image it looks for them
//! ([`models::speech::FOLDER`]). The build fetches them the first time an
//! image is to have them, into `target/models/downloads/model`, where the
//! real tests find them too, and builds the engines they run in if they
//! are not built (`cargo automation models`).
//!
//! An image passes the models on, which each one's licence allows as long
//! as its text goes with it ([`terms`]). The texts are fetched and pinned
//! as the models are, and go in `/system/licences/speech`, with where each
//! model's files are from.
//!
//! An image that was to have speech and cannot is an error, which says what
//! is missing: one without a voice says so only to whoever starts it, long
//! after.

use std::path::{Path, PathBuf};

use ::models::speech::{self as models_of_speech, FOLDER, PARTS, Part, Role};

use crate::architecture;
use crate::models as engines;
use crate::ports;
use crate::util::{self, Result};

/// What pins the models' files.
const PINNED_BY: &str = "implementation/services/models/source/speech.rs";

/// A text that goes wherever a model does: its name beside the model's
/// others, and where it is published, pinned as the model's files are.
struct Text {
    name: &'static str,
    url: &'static str,
    sha256: &'static str,
}

/// The texts that go with the model that is `role`'s, and their directory
/// in `/system/licences/speech`. Another model in its place has its own:
/// a test keeps the two together.
fn terms(role: Role) -> (&'static str, &'static [Text]) {
    match role {
        // Its publishers name the licence and have no text of it: this is
        // the licence's own.
        Role::Voice => (
            "kokoro-82m",
            &[Text {
                name: "LICENSE",
                url: "https://www.apache.org/licenses/LICENSE-2.0.txt",
                sha256: "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
            }],
        ),
        // NVIDIA's agreement asks whoever passes the model on for a copy of
        // the agreement and for a notice in its words (section 3.1): the
        // model's publisher has both beside it.
        Role::Ears => (
            "nemotron-speech-streaming",
            &[
                Text {
                    name: "LICENSE",
                    url: "https://huggingface.co/handy-computer/nemotron-speech-streaming-en-0.6b-gguf/resolve/7df420cc3fb915a3b334560dac712af44fc41ef5/LICENSE",
                    sha256: "99d771ff4869fcddca4907a360e04d4c0a4627dcdc0d74f6618acabe64da5e75",
                },
                Text {
                    name: "NOTICE",
                    url: "https://huggingface.co/handy-computer/nemotron-speech-streaming-en-0.6b-gguf/resolve/7df420cc3fb915a3b334560dac712af44fc41ef5/NOTICE",
                    sha256: "0148580ec14d93f33e31f42df7a5e32b2db78f0926cdd9ddb29c7b6d60df9b63",
                },
            ],
        ),
        // Its publisher has no text of the licence; its authors do.
        Role::Turn => (
            "smart-turn",
            &[Text {
                name: "LICENSE",
                url: "https://raw.githubusercontent.com/pipecat-ai/smart-turn/24c720337e17befe0413bbc93b3504036c3a3bdc/LICENSE",
                sha256: "0d66364067f678c08586ebb60a16a2aed4fa081ec11057df35585759ce0e774f",
            }],
        ),
    }
}

/// Where a file of a model of speech is kept, in the engines' downloads.
fn kept_as(name: &str) -> String {
    format!("model/{name}")
}

/// `file` of a model of speech in the image, at its path there.
fn in_image(name: &str) -> String {
    format!("{}/{name}", FOLDER.trim_start_matches("/system/"))
}

/// Fetches the models and their texts into `downloads`, all but those that
/// are there already, each checked against its SHA-256; returns the path in
/// the image of each, and where it is.
fn fetch(downloads: &Path) -> Result<Vec<(String, PathBuf)>> {
    let missing: u64 = models_of_speech::files(PARTS)
        .iter()
        .filter(|file| !downloads.join(kept_as(file.name)).is_file())
        .map(|file| file.size)
        .sum();
    if missing > 0 {
        util::status(
            "Fetching",
            format!("the voice and the listener, {} of models, this once", util::human_size(missing)),
        );
    }
    let mut files = Vec::new();
    for part in PARTS {
        for file in part.files {
            let sha256 = util::hex(&file.sha256);
            let there = ports::download_named(file.url, &kept_as(file.name), &sha256, PINNED_BY, downloads)?;
            files.push((in_image(file.name), there));
        }
        let (directory, texts) = terms(part.role);
        for text in texts {
            let name = format!("speech/{directory}/{}", text.name);
            let there = ports::download_named(text.url, &name, text.sha256, "automation/source/speech.rs", downloads)?;
            files.push((format!("licences/{name}"), there));
        }
    }
    Ok(files)
}

/// Where the files of `part` are from, for whoever has them from an image:
/// its texts' `SOURCE`.
fn source_note(part: &Part) -> String {
    let mut note = format!("{} ({}), as published at\n\n  {}\n", part.name, part.licence, part.source);
    for file in part.files {
        note.push_str(&format!("\n{FOLDER}/{}\n  {}\n  SHA-256 {}\n", file.name, file.url, util::hex(&file.sha256)));
    }
    note
}

/// The licences of the models, each once, for the list of the system's
/// parts.
pub fn licences() -> String {
    let mut all: Vec<&str> = Vec::new();
    for part in PARTS {
        if !all.contains(&part.licence) {
            all.push(part.licence);
        }
    }
    all.join(", ")
}

/// Sees to it that an image can have speech, before anything of the image
/// is built: the engines are built and the models fetched, where they are
/// not here yet.
pub fn prepare() -> Result {
    let ready = || -> Result {
        let architecture = architecture::current();
        if !architecture.speech {
            return Err(format!("its engines do not run on {}", architecture.name));
        }
        engines::build_once()?;
        let _lock = engines::lock()?;
        fetch(&engines::root().join("downloads")).map(drop)
    };
    ready().map_err(|e| {
        format!(
            "the image cannot have speech: {e}\n\
             (`--no-speech` builds it without: the agent then has no voice, and answers in writing)"
        )
    })
}

/// What an image with speech has of it, at the paths in it: the models
/// (`models/speech/`), and the texts that go with each, with where it is
/// from (`licences/speech/<model>/`).
pub fn image_files() -> Result<Vec<(String, Vec<u8>)>> {
    let _lock = engines::lock()?;
    let mut files = Vec::new();
    for (path, there) in fetch(&engines::root().join("downloads"))? {
        files.push((path, util::read(&there)?));
    }
    for part in PARTS {
        files.push((format!("licences/speech/{}/SOURCE", terms(part.role).0), source_note(part).into_bytes()));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_model_goes_with_the_texts_of_its_own_licence() {
        // Another model, or another licence, has texts of its own: `terms`
        // is looked at again with this list.
        let models: Vec<(&str, &str, &str)> =
            PARTS.iter().map(|part| (terms(part.role).0, part.name, part.licence)).collect();
        assert_eq!(
            models,
            [
                ("kokoro-82m", "Kokoro 82M", "Apache-2.0"),
                ("nemotron-speech-streaming", "Nemotron Speech Streaming 0.6B (English)", "NVIDIA Open Model License"),
                ("smart-turn", "Smart Turn v3.2", "BSD-2-Clause"),
            ]
        );
        for part in PARTS {
            let (_, texts) = terms(part.role);
            assert!(texts.iter().any(|t| t.name == "LICENSE"), "{}", part.name);
            for text in texts {
                assert!(text.url.starts_with("https://"), "{}", text.url);
                assert!(text.sha256.len() == 64 && text.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
                // A place that keeps what it has: the licence's own page, or
                // one commit of a repository.
                let fixed = |part: &str| part.len() == 40 && part.bytes().all(|b| b.is_ascii_hexdigit());
                assert!(text.url.contains("www.apache.org/") || text.url.split('/').any(fixed), "{}", text.url);
            }
        }
        // NVIDIA's agreement asks for the notice too.
        assert!(terms(Role::Ears).1.iter().any(|t| t.name == "NOTICE"));
        assert_eq!(licences(), "Apache-2.0, NVIDIA Open Model License, BSD-2-Clause");
    }

    #[test]
    fn the_image_has_the_models_where_the_service_looks_for_them() {
        for file in models_of_speech::files(PARTS) {
            assert_eq!(format!("/system/{}", in_image(file.name)), format!("{FOLDER}/{}", file.name));
        }
    }

    #[test]
    fn whoever_has_an_image_can_find_where_its_models_are_from() {
        for part in PARTS {
            let note = source_note(part);
            assert!(note.contains(part.name) && note.contains(part.licence) && note.contains(part.source), "{note}");
            for file in part.files {
                assert!(note.contains(file.url) && note.contains(&util::hex(&file.sha256)), "{note}");
                assert!(note.contains(&format!("{FOLDER}/{}", file.name)), "{note}");
            }
        }
    }

    #[test]
    fn what_is_fetched_once_is_not_fetched_again_and_what_is_wrong_is_refused() {
        let dir = std::env::temp_dir().join(format!("automation-speech-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        util::create_dir_all(&dir.join("model")).unwrap();
        util::create_dir_all(&dir.join("publisher")).unwrap();
        let published = |name: &str| format!("file://{}/publisher/{name}", dir.display());
        // A file that is there and right is taken as it is: its publisher,
        // who has another by now, is not asked.
        util::write(&dir.join("model/a.gguf"), b"right").unwrap();
        util::write(&dir.join("publisher/a.gguf"), b"another").unwrap();
        let sha256 = util::sha256_file(&dir.join("model/a.gguf")).unwrap();
        let get = |name: &str| ports::download_named(&published(name), &kept_as(name), &sha256, PINNED_BY, &dir);
        assert_eq!(get("a.gguf").unwrap(), dir.join("model/a.gguf"));
        assert_eq!(util::read(&dir.join("model/a.gguf")).unwrap(), b"right");
        // One that is fetched and is not what is pinned is refused, and
        // nothing of it is kept.
        util::write(&dir.join("publisher/b.gguf"), b"wrong").unwrap();
        let error = get("b.gguf").unwrap_err();
        assert!(error.contains(&sha256) && error.contains(PINNED_BY), "{error}");
        assert!(!dir.join("model/b.gguf").exists() && !dir.join("model/b.part").exists());
        // One that is what is pinned is kept.
        util::write(&dir.join("publisher/b.gguf"), b"right").unwrap();
        assert_eq!(get("b.gguf").unwrap(), dir.join("model/b.gguf"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
