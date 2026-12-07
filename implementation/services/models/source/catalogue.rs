// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The models Veda offers: the Qwen families, as their makers and
//! llama.cpp's own organisation publish them in the GGUF format the engine
//! reads.
//!
//! An [`Entry`] is one file, pinned: where it is fetched from, its size
//! and its SHA-256, as the publisher's repository lists them (the same
//! care as a port's archive, `implementation/ports/README.md`). A model
//! is in the catalogue when Veda's engine runs it and its licence lets
//! everyone use it: all of these are under the Apache License 2.0, and
//! none asks for an account to fetch.
//!
//! Each file holds the model's weights in four bits a weight or so
//! (`Q4_K_M`, `Q4_0`): a little over half a byte for each parameter, at a
//! loss of quality that is hard to notice in conversation. That is the
//! size at which the largest model a computer can hold answers best: a
//! finer file of a smaller model does worse than a coarser file of a
//! larger one.
//!
//! The numbers the [`crate::fit`] module sizes memory with are the
//! models' own, from the configuration their maker publishes beside the
//! weights: Qwen3.5 and its successors keep attention's keys and values
//! for one layer in four (the others carry a state of fixed size), which
//! is why a long conversation costs them little memory ([`Entry::kv`]).

/// One model, as one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// What programs call it.
    pub id: &'static str,
    pub family: &'static str,
    /// What people call it.
    pub name: &'static str,
    /// What it is good for, in a sentence.
    pub summary: &'static str,
    /// Its parameters, in millions.
    pub parameters: u32,
    /// Those at work on each token, in millions: all of them, but for a
    /// mixture of experts, which uses a few of its experts at a time.
    pub active: u32,
    pub quantisation: &'static str,
    /// The file's name where it is published.
    pub file: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: [u8; 32],
    /// The longest conversation it was made for, in tokens.
    pub context: u32,
    /// Its layers, each of which runs on the card or on the processors.
    pub layers: u32,
    /// The bytes it keeps for each token of a conversation: attention's
    /// keys and values, in half precision, of the layers that keep them.
    pub kv: u32,
    /// How it compares with the others: a higher one answers better.
    pub rank: u32,
    pub licence: &'static str,
    /// Where it is published, for people.
    pub source: &'static str,
    /// It uses the agent's tools well enough to be given them: the agent
    /// offers them to no other, and only converses with one that does
    /// not.
    pub tools: bool,
    pub thinking: bool,
}

/// A SHA-256 from its 64 hexadecimal digits; anything else fails the
/// build.
pub(crate) const fn sha256(hex: &str) -> [u8; 32] {
    const fn digit(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("a SHA-256 is written in lower-case hexadecimal digits"),
        }
    }
    let hex = hex.as_bytes();
    assert!(hex.len() == 64, "a SHA-256 has 64 hexadecimal digits");
    let mut out = [0u8; 32];
    let mut i = 0;
    while i < 32 {
        out[i] = digit(hex[2 * i]) << 4 | digit(hex[2 * i + 1]);
        i += 1;
    }
    out
}

/// The bytes a model keeps for each token: `layers` of its layers keep
/// keys and values, for `heads` heads of 256 numbers each, two bytes a
/// number.
const fn kv(layers: u32, heads: u32) -> u32 {
    layers * 2 * heads * 256 * 2
}

const APACHE: &str = "Apache-2.0";

/// The catalogue, smallest first.
pub const CATALOGUE: &[Entry] = &[
    Entry {
        id: "qwen3.5-0.8b",
        family: "Qwen3.5",
        name: "Qwen3.5 0.8B",
        summary: "The smallest: quick answers to simple questions on any computer.",
        parameters: 800,
        active: 800,
        quantisation: "Q4_0",
        file: "Qwen3.5-0.8B-Q4_0.gguf",
        url: "https://huggingface.co/ggml-org/Qwen3.5-0.8B-GGUF/resolve/main/Qwen3.5-0.8B-Q4_0.gguf",
        size: 563_036_064,
        sha256: sha256("57d1997790d1744fba5b40a7317df71ea5e2acee28c47e78f0cce39c0703f8cf"),
        context: 262_144,
        layers: 24,
        kv: kv(6, 2),
        rank: 10,
        licence: APACHE,
        source: "https://huggingface.co/ggml-org/Qwen3.5-0.8B-GGUF",
        // Given the agent's tools it calls them without end and without
        // sense (tried in Veda, 2026-12-09): it converses, and no more.
        tools: false,
        thinking: true,
    },
    Entry {
        id: "qwen3.5-2b",
        family: "Qwen3.5",
        name: "Qwen3.5 2B",
        summary: "Small and fast: everyday questions and short tasks.",
        parameters: 2000,
        active: 2000,
        quantisation: "Q4_K_M",
        file: "Qwen3.5-2B-Q4_K_M.gguf",
        url: "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/main/Qwen3.5-2B-Q4_K_M.gguf",
        size: 1_280_835_840,
        sha256: sha256("aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223"),
        context: 262_144,
        layers: 24,
        kv: kv(6, 2),
        rank: 20,
        licence: APACHE,
        source: "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF",
        tools: true,
        thinking: true,
    },
    Entry {
        id: "qwen3.5-4b",
        family: "Qwen3.5",
        name: "Qwen3.5 4B",
        summary: "A capable all-rounder for a laptop: conversation, writing and the agent's tools.",
        parameters: 4000,
        active: 4000,
        quantisation: "Q4_K_M",
        file: "Qwen3.5-4B-Q4_K_M.gguf",
        url: "https://huggingface.co/ggml-org/Qwen3.5-4B-GGUF/resolve/main/Qwen3.5-4B-Q4_K_M.gguf",
        size: 3_032_091_584,
        sha256: sha256("217002fa8008ef4fc6d548353a3aebef055a96e6ff8e0e2c0953ef8254a89c14"),
        context: 262_144,
        layers: 32,
        kv: kv(8, 4),
        rank: 30,
        licence: APACHE,
        source: "https://huggingface.co/ggml-org/Qwen3.5-4B-GGUF",
        // Given the agent's whole instructions and its functions it does
        // what it is asked with the right calls (tried in Veda,
        // 2026-12-09: documentation/MODELS.md).
        tools: true,
        thinking: true,
    },
    Entry {
        id: "qwen3.5-9b",
        family: "Qwen3.5",
        name: "Qwen3.5 9B",
        summary: "Stronger reasoning and longer tasks, for a graphics card or plenty of memory.",
        parameters: 9000,
        active: 9000,
        quantisation: "Q4_K_M",
        file: "Qwen3.5-9B-Q4_K_M.gguf",
        url: "https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/main/Qwen3.5-9B-Q4_K_M.gguf",
        size: 5_680_522_464,
        sha256: sha256("03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8"),
        context: 262_144,
        layers: 32,
        kv: kv(8, 4),
        rank: 40,
        licence: APACHE,
        source: "https://huggingface.co/unsloth/Qwen3.5-9B-GGUF",
        tools: true,
        thinking: true,
    },
    Entry {
        id: "qwen3.6-35b-a3b",
        family: "Qwen3.6",
        name: "Qwen3.6 35B-A3B",
        summary: "A large mixture of experts that uses a few at a time: needs much memory, but not a fast card.",
        parameters: 35_000,
        active: 3000,
        quantisation: "Q4_K_M",
        file: "Qwen3.6-35B-A3B-Q4_K_M.gguf",
        url: "https://huggingface.co/ggml-org/Qwen3.6-35B-A3B-GGUF/resolve/main/Qwen3.6-35B-A3B-Q4_K_M.gguf",
        size: 20_542_732_576,
        sha256: sha256("f4ffe03c9139e6a905a5d346f77d9fabdd179367c3280dfd005d1e75ca5ed8c8"),
        context: 262_144,
        layers: 40,
        kv: kv(10, 2),
        rank: 50,
        licence: APACHE,
        source: "https://huggingface.co/ggml-org/Qwen3.6-35B-A3B-GGUF",
        tools: true,
        thinking: true,
    },
    Entry {
        id: "qwen3.6-27b",
        family: "Qwen3.6",
        name: "Qwen3.6 27B",
        summary: "A large model for demanding work: needs a card with 24 GiB of memory to answer at pace.",
        parameters: 27_000,
        active: 27_000,
        quantisation: "Q4_K_M",
        file: "Qwen3.6-27B-Q4_K_M.gguf",
        url: "https://huggingface.co/ggml-org/Qwen3.6-27B-GGUF/resolve/main/Qwen3.6-27B-Q4_K_M.gguf",
        size: 19_403_677_888,
        sha256: sha256("955aaaaf20d2f7577c73a180da37f48cdba3fb1de1419f42d682bd613d137aad"),
        context: 262_144,
        layers: 64,
        kv: kv(16, 4),
        rank: 60,
        licence: APACHE,
        source: "https://huggingface.co/ggml-org/Qwen3.6-27B-GGUF",
        tools: true,
        thinking: true,
    },
    Entry {
        id: "qwen3.8-27b",
        family: "Qwen3.8",
        name: "Qwen3.8 27B",
        summary: "The newest large model of its line: needs a card with 24 GiB of memory to answer at pace.",
        parameters: 27_000,
        active: 27_000,
        quantisation: "Q4_K_M",
        file: "Qwen3.8-27B-Q4_K_M.gguf",
        url: "https://huggingface.co/ggml-org/Qwen3.8-27B-GGUF/resolve/main/Qwen3.8-27B-Q4_K_M.gguf",
        size: 19_403_678_976,
        sha256: sha256("53c76c79094c8f908c185c12a7b341454be014f18bf43f140c4589890657c8cb"),
        context: 262_144,
        layers: 64,
        kv: kv(16, 4),
        rank: 70,
        licence: APACHE,
        source: "https://huggingface.co/ggml-org/Qwen3.8-27B-GGUF",
        tools: true,
        thinking: true,
    },
    Entry {
        id: "qwen4-35b-a3b",
        family: "Qwen4",
        name: "Qwen4 35B-A3B",
        summary: "The newest family: a large mixture of experts, for a computer with 48 GiB of memory or more.",
        parameters: 35_000,
        active: 3000,
        quantisation: "Q4_K_M",
        file: "Qwen4-35B-A3B-Q4_K_M.gguf",
        url: "https://huggingface.co/lmstudio-community/Qwen4-35B-A3B-GGUF/resolve/main/Qwen4-35B-A3B-Q4_K_M.gguf",
        size: 36_078_191_840,
        sha256: sha256("f471cd0986419792f35f7f8459f710490375c91eec7960a3a72bbde8fd50b88b"),
        context: 1_048_576,
        layers: 40,
        kv: kv(10, 2),
        rank: 80,
        licence: APACHE,
        source: "https://huggingface.co/lmstudio-community/Qwen4-35B-A3B-GGUF",
        tools: true,
        thinking: true,
    },
];

/// The entry called `id`.
pub fn find(id: &str) -> Option<&'static Entry> {
    CATALOGUE.iter().find(|entry| entry.id == id)
}

/// Whether `id` could name a model: what the catalogue's names are made
/// of, and no longer than they get. Anything else is refused before it is
/// looked for, logged or stored.
pub fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_pinned_and_named_once() {
        for (i, entry) in CATALOGUE.iter().enumerate() {
            assert!(is_id(entry.id), "{}", entry.id);
            assert!(entry.url.starts_with("https://huggingface.co/"), "{}", entry.id);
            assert!(entry.url.ends_with(entry.file), "{}", entry.id);
            assert!(entry.url.starts_with(entry.source), "{}", entry.id);
            assert!(entry.file.ends_with(".gguf") && !entry.file.contains('/'), "{}", entry.id);
            assert!(entry.size > 100 << 20, "{}", entry.id);
            assert_ne!(entry.sha256, [0; 32], "{}", entry.id);
            assert!(entry.active <= entry.parameters && entry.active > 0, "{}", entry.id);
            assert!(entry.context >= 32_768 && entry.layers > 0 && entry.kv > 0, "{}", entry.id);
            assert!(!entry.summary.is_empty() && entry.summary.ends_with('.'), "{}", entry.id);
            assert_eq!(entry.licence, "Apache-2.0", "{}", entry.id);
            for other in &CATALOGUE[i + 1..] {
                assert_ne!(entry.id, other.id);
                assert_ne!(entry.file, other.file);
                assert_ne!(entry.sha256, other.sha256);
                assert_ne!(entry.rank, other.rank);
            }
        }
    }

    #[test]
    fn a_file_is_about_half_a_byte_a_parameter() {
        for entry in CATALOGUE {
            let bits = entry.size as f64 * 8.0 / (entry.parameters as f64 * 1e6);
            assert!((4.0..8.5).contains(&bits), "{}: {bits:.1} bits a parameter", entry.id);
        }
    }

    #[test]
    fn models_are_found_by_name() {
        assert_eq!(find("qwen3.5-4b").map(|e| e.name), Some("Qwen3.5 4B"));
        assert_eq!(find("qwen9"), None);
        assert!(is_id("qwen3.5-0.8b"));
        for bad in ["", "Qwen", "a/b", "a b", "../x", &"a".repeat(49)] {
            assert!(!is_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_checksum_is_read_from_its_digits() {
        let digest = sha256("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
        assert_eq!(digest[0], 0);
        assert_eq!(digest[10], 0x0a);
        assert_eq!(digest[31], 0x1f);
        // Six layers that keep two heads of 256 numbers, keys and values,
        // two bytes each.
        assert_eq!(kv(6, 2), 12_288);
    }
}
