// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `models::catalogue`.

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
