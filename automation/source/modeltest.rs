// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A stand-in for a language model, for the scripts that check the models
//! service without one (`verification/ui/models.vts`;
//! documentation/MODELS.md).
//!
//! It is bytes that are no model, which the service fetches, checks and
//! keeps as it does a model, and which the stand-in for the engine
//! (`verification/modelstand`) reads and says the sum of. The host's web
//! server serves it under [`PATH`]; a script's `{models}` is the models
//! service's options that name it ([`options`]): where models are fetched
//! from, an entry of the catalogue for the stand-in (its size and its
//! SHA-256, as the catalogue has every model's), and the stand-in for the
//! engine.

use std::sync::OnceLock;

use sha2::{Digest, Sha256};

use crate::util;

/// Where the host's web server has the models, and the stand-in's file.
pub const PATH: &str = "/models/";
pub const FILE: &str = "stand-in.gguf";

/// What the catalogue calls the stand-in.
pub const ID: &str = "stand-in";

/// What the stand-in for the engine says of the stand-in it read: its
/// length and the sum of its bytes, as `modelstand` computes it.
#[cfg(test)]
const SUMMARY: &str = "model of 5243003 bytes, sum 0049bfd9";

/// Its size: some megabytes, which arrive in many pieces.
const SIZE: usize = 5 * 1024 * 1024 + 123;

/// The stand-in: bytes that do not repeat soon.
pub fn model() -> &'static [u8] {
    static MADE: OnceLock<Vec<u8>> = OnceLock::new();
    MADE.get_or_init(|| {
        let mut state = 0x9E37_79B9u32;
        (0..SIZE)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state >> 8) as u8
            })
            .collect()
    })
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
        // What `modelstand` says of the stand-in it read, which the scripts
        // look for.
        let sum = model().iter().fold(0u32, |sum, &b| sum.wrapping_mul(31).wrapping_add(u32::from(b)));
        assert_eq!(format!("model of {} bytes, sum {sum:08x}", model().len()), SUMMARY);
    }
}
