// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::models`.

use alloc::string::ToString;

use ipc::{Decode, Decoder, Encode, Encoder};

use super::*;

fn round_trip<T: Encode + Decode + Clone + PartialEq + fmt::Debug>(value: T) {
    let mut e = Encoder::new();
    value.clone().encode(&mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    assert_eq!(T::decode(&mut d).ok(), Some(value));
    assert!(d.finish().is_ok());
}

fn hardware() -> Hardware {
    Hardware {
        memory: 16 << 30,
        free: 11 << 30,
        processors: 8,
        processor: "An Example Processor".into(),
        vectors: "AVX2".into(),
        card: "NVIDIA GeForce RTX 3060".into(),
        card_memory: 6 << 30,
        card_free: 6 << 30,
        card_ready: true,
        card_note: String::new(),
        store: Store::Disk,
        store_size: 64 << 30,
        store_free: 60 << 30,
    }
}

#[test]
fn what_is_said_of_models_travels_whole() {
    round_trip(Model {
        id: "qwen3.5-4b".into(),
        family: "Qwen3.5".into(),
        name: "Qwen3.5 4B".into(),
        summary: "A capable all-rounder.".into(),
        parameters: 4000,
        quantisation: "Q4_K_M".into(),
        size: 3_032_091_584,
        context: 262_144,
        licence: "Apache-2.0".into(),
        source: "https://huggingface.co/ggml-org/Qwen3.5-4B-GGUF".into(),
        tools: true,
        thinking: true,
        kept: Kept::Fetching,
        done: 1 << 20,
        fit: Fit::Best,
        placement: Placement::Card,
        window: 8192,
        needs: 4 << 30,
        why: "fits the card's 6 GiB".into(),
    });
    round_trip(Status {
        hardware: hardware(),
        best: "qwen3.5-4b".into(),
        engine: Engine::Loading,
        loaded: "qwen3.5-4b".into(),
        placement: Placement::Shared,
        window: 8192,
        fetching: String::new(),
        problem: String::new(),
        usable: true,
        cuda: Cuda::Fetching,
        cuda_size: 563_233_760,
        cuda_fetch: 426_279_656,
        cuda_done: 1 << 20,
        cuda_release: "13.2.2".into(),
        cuda_licence: "https://docs.nvidia.com/cuda/eula/".into(),
    });
    round_trip(Speech {
        usable: true,
        kept: Kept::Partial,
        system: false,
        size: 1_010_539_264,
        done: 270_230_752,
        fetched: 270_230_752,
        memory: 2 << 30,
        voice: Engine::Ready,
        ears: Engine::Off,
        listening: false,
        parts: alloc::vec![SpeechPart {
            role: Role::Ears,
            name: "A listener".into(),
            size: 729_650_176,
            licence: "NVIDIA Open Model License".into(),
            source: "https://example.org/listener".into(),
        }],
        problem: String::new(),
    });
    round_trip(Words { text: "Switch my wallpaper".into(), settled: 9 });
    round_trip(Paused { likely: 980, said: "Switch my wallpaper.".into() });
    round_trip(Progress { stage: Stage::Verify, done: 1, total: 2 });
    round_trip(Failure::new(ModelsError::Download, "huggingface.co did not answer"));
}

#[test]
fn a_failure_reads_as_a_sentence() {
    assert_eq!(Failure::new(ModelsError::Unknown, "").to_string(), "no such model");
    assert_eq!(
        Failure::new(ModelsError::Download, "the file is not the one published").to_string(),
        "the model could not be fetched: the file is not the one published"
    );
    assert_eq!(Placement::Card.to_string(), "on the graphics card");
    assert_eq!(Failure::new(ModelsError::NoSpeech, "").to_string(), "the voice and the listener have not been fetched");
    assert_eq!(Role::Ears.to_string(), "the listener");
}
