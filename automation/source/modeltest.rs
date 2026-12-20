// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A stand-in for a language model, for the scripts that check the models
//! service without one (`verification/ui/models.vts`;
//! documentation/MODELS.md), and one for the models of speech
//! (`verification/ui/models-speech.vts`).
//!
//! It is bytes that are no model, which the service fetches, checks and
//! keeps as it does a model, and which the stand-in for the engine
//! (`verification/modelstand`) reads and says the sum of. The host's web
//! server serves it under [`PATH`]; a script's `{models}` is the models
//! service's options that name it ([`options`]): where models are fetched
//! from, an entry of the catalogue for the stand-in (its size and its
//! SHA-256, as the catalogue has every model's), and the stand-in for the
//! engine. The models of speech are one smaller file of the same kind
//! ([`speech`]); a script's `{speech}` is the options that name it
//! ([`speech_options`]). A kernel command line has no room for both.

use std::sync::OnceLock;

use sha2::{Digest, Sha256};

use crate::util;

/// Where the host's web server has the models, and the stand-in's file.
pub const PATH: &str = "/models/";
pub const FILE: &str = "stand-in.gguf";

/// What the catalogue calls the stand-in.
pub const ID: &str = "stand-in";

/// The file that stands for every model of speech.
pub const SPEECH_FILE: &str = "stand-in-speech.gguf";

/// What the stand-in for the engine says of the stand-in it read: its
/// length and the sum of its bytes, as `modelstand` computes it.
#[cfg(test)]
const SUMMARY: &str = "model of 5243003 bytes, sum 0049bfd9";

/// Its size: some megabytes, which arrive in many pieces.
const SIZE: usize = 5 * 1024 * 1024 + 123;

/// The size of the stand-in for speech: smaller, and still many pieces.
const SPEECH_SIZE: usize = 2 * 1024 * 1024 + 77;

/// `size` bytes that do not repeat soon, from `seed`.
fn bytes(seed: u32, size: usize) -> Vec<u8> {
    let mut state = seed;
    (0..size)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as u8
        })
        .collect()
}

/// The stand-in: bytes that do not repeat soon.
pub fn model() -> &'static [u8] {
    static MADE: OnceLock<Vec<u8>> = OnceLock::new();
    MADE.get_or_init(|| bytes(0x9E37_79B9, SIZE))
}

/// The stand-in for the models of speech: other bytes of the same kind.
pub fn speech() -> &'static [u8] {
    static MADE: OnceLock<Vec<u8>> = OnceLock::new();
    MADE.get_or_init(|| bytes(0x85EB_CA6B, SPEECH_SIZE))
}

/// The models service's options that have it fetch the stand-in from the
/// host's web server at `address` (`host:port`) and run it in the
/// stand-in for the engine.
pub fn options(address: &str) -> String {
    format!(
        "models.source=http://{address}{PATH} models.entry={ID}:{FILE}:{}:{} models.engine=/system/bin/modelstand",
        model().len(),
        util::hex(&Sha256::digest(model()))
    )
}

/// The models service's options that have it fetch the stand-in for the
/// models of speech from the host's web server at `address`, and start
/// the stand-in for the engine as the voice and as the listener.
pub fn speech_options(address: &str) -> String {
    format!("models.from={address} models.speech=stand-in models.engine=/system/bin/modelstand")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_options_name_the_stand_in_as_the_catalogue_names_a_model() {
        let options = options("10.0.2.2:8080");
        assert!(
            options
                .starts_with("models.source=http://10.0.2.2:8080/models/ models.entry=stand-in:stand-in.gguf:5243003:")
        );
        assert!(options.ends_with(" models.engine=/system/bin/modelstand"));
        // The stand-in for speech is another file, fetched from the same
        // place (`models.from` names the server whose `/models/` has it).
        let options = speech_options("10.0.2.2:8080");
        assert_eq!(options, "models.from=10.0.2.2:8080 models.speech=stand-in models.engine=/system/bin/modelstand");
        // The service knows that file by a word: its name, size and sum.
        let digest = util::hex(&Sha256::digest(speech()));
        assert_eq!(models::options::STAND_IN, (SPEECH_FILE, speech().len() as u64, digest.as_str()));
        assert_eq!(PATH, "/models/");
        assert_ne!(speech()[..64], model()[..64]);
        // With a program to run and the time zone, it fits the kernel
        // command line; and so it does with a stand-in for a language
        // model's service and the test microphone, for the agent to talk
        // with, and room to spare.
        assert!(options.len() + " run=terminal models.idle=10 tz=+01:00".len() < bootinfo::CMDLINE_MAX - 16);
        let talking = " agent.think=anthropic agent.anthropic=http://10.0.2.2:65535 agent.log-words agent.wake \
                       run=testmic:10.0.2.2,65535,16000 run=terminal";
        assert!(options.len() + talking.len() < bootinfo::CMDLINE_MAX - 32, "{}", options.len() + talking.len());
        // What `modelstand` says of the stand-in it read, which the scripts
        // look for.
        let sum = model().iter().fold(0u32, |sum, &b| sum.wrapping_mul(31).wrapping_add(u32::from(b)));
        assert_eq!(format!("model of {} bytes, sum {sum:08x}", model().len()), SUMMARY);
    }
}
