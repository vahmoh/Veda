// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `models::fit`.

use super::*;
use crate::catalogue::{CATALOGUE, find};

fn entry(id: &str) -> &'static Entry {
    find(id).unwrap_or_else(|| panic!("no {id} in the catalogue"))
}

fn laptop(memory: u64, card: Option<u64>) -> Machine {
    Machine {
        memory: memory * GIB,
        free: memory * GIB - 2 * GIB,
        processors: 8,
        vectors: true,
        card: card.map(|gib| Card { memory: gib * GIB, free: gib * GIB - 200 * MIB, ready: true }),
    }
}

#[test]
fn a_card_that_has_not_been_started_is_tried_as_far_as_it_goes() {
    // The driver and CUDA's libraries are here; the card's memory is
    // not known until the GPU VM has started it.
    let unknown = Machine { card: Some(Card { memory: 0, free: 0, ready: true }), ..laptop(16, None) };
    let small = judge(entry("qwen3.5-0.8b"), &unknown, 0);
    assert_eq!(small.placement, Placement::Shared);
    assert_eq!(plan(&small, 8).map(|p| p.layers), Some(Layers::Fit));
    assert!(small.why.contains("known once it has been started"), "{}", small.why);
    // Not a model the GPU VM's memory could not hold if none of it
    // fitted the card: that one runs on the processors, or not here.
    let tight = Machine { card: unknown.card, ..laptop(8, None) };
    for candidate in CATALOGUE.iter() {
        let verdict = judge(candidate, &tight, 0);
        if verdict.placement == Placement::Shared {
            assert!(
                candidate.size + VM_OVERHEAD <= vm_memory(tight.memory, tight.free).unwrap_or(0),
                "{}",
                candidate.id
            );
        }
    }
    // A card that is not ready is not planned for.
    let waiting = Machine { card: Some(Card { memory: 0, free: 0, ready: false }), ..laptop(16, None) };
    assert_eq!(judge(entry("qwen3.5-0.8b"), &waiting, 0).placement, Placement::Processor);
}

fn ids(all: &[(&Entry, Verdict)], fit: Fit) -> Vec<&'static str> {
    all.iter().filter(|(_, v)| v.fit == fit).map(|(e, _)| e.id).collect()
}

#[test]
fn sizes_read_as_people_say_them() {
    assert_eq!(size(6 * GIB), "6 GiB");
    assert_eq!(size(3_032_091_584), "2.8 GiB");
    assert_eq!(size(512 * MIB), "512 MiB");
    assert_eq!(size(1), "1 MiB");
    assert_eq!(size(GIB - 1), "1024 MiB");
}

#[test]
fn a_small_laptop_without_a_card_gets_a_small_model() {
    let all = judge_all(CATALOGUE, &laptop(8, None), |_| 0);
    assert_eq!(ids(&all, Fit::Best), ["qwen3.5-4b"]);
    assert_eq!(all[0].0.id, "qwen3.5-4b");
    assert_eq!(all[0].1.placement, Placement::Processor);
    assert_eq!(ids(&all, Fit::Good), ["qwen3.5-2b", "qwen3.5-0.8b"]);
    // Nothing larger fits in what 8 GiB can spare.
    assert!(ids(&all, Fit::TooLarge).contains(&"qwen3.5-9b"));
    assert!(ids(&all, Fit::Slow).is_empty());
    let nine = all.iter().find(|(e, _)| e.id == "qwen3.5-9b").map(|(_, v)| v.why.clone()).unwrap_or_default();
    assert!(nine.starts_with("needs ") && nine.contains("can spare"), "{nine}");
}

#[test]
fn four_gigabytes_run_the_smallest() {
    let all = judge_all(CATALOGUE, &laptop(4, None), |_| 0);
    assert_eq!(ids(&all, Fit::Best), ["qwen3.5-0.8b"]);
    assert!(ids(&all, Fit::Good).is_empty());
    // And two run nothing: no suggestion is made.
    let all = judge_all(CATALOGUE, &laptop(2, None), |_| 0);
    assert!(all.iter().all(|(_, v)| v.fit == Fit::TooLarge));
    // Too large ones come the smallest first.
    assert_eq!(all[0].0.id, "qwen3.5-0.8b");
}

#[test]
fn a_card_takes_the_model_it_holds_whole() {
    // 16 GiB and a 12 GiB card: the 9B model is whole on the card.
    let all = judge_all(CATALOGUE, &laptop(16, Some(12)), |_| 0);
    assert_eq!(ids(&all, Fit::Best), ["qwen3.5-9b"]);
    let (_, nine) = &all[0];
    assert_eq!((nine.placement, nine.window, nine.pace), (Placement::Card, 32_768, u32::MAX));
    assert!(nine.why.starts_with("fits the graphics card"), "{}", nine.why);
    assert!(nine.needs > entry("qwen3.5-9b").size && nine.needs < 12 * GIB);
    // The smaller ones fit it too, and run well.
    assert_eq!(ids(&all, Fit::Good), ["qwen3.5-4b", "qwen3.5-2b", "qwen3.5-0.8b"]);
    for (e, v) in all.iter().filter(|(_, v)| v.fit == Fit::Good) {
        assert_eq!(v.placement, Placement::Card, "{}", e.id);
    }
}

#[test]
fn a_model_too_large_for_the_card_is_shared_with_the_processor() {
    // A 6 GiB card does not hold the 9B model's 5.3 GiB and what
    // goes with it; the computer's memory holds the rest.
    let machine = laptop(32, Some(6));
    let nine = judge(entry("qwen3.5-9b"), &machine, 0);
    assert_eq!((nine.fit, nine.placement, nine.window), (Fit::Good, Placement::Shared, 8192));
    assert!(nine.why.contains("tenths of it fit the graphics card"), "{}", nine.why);
    let four = judge(entry("qwen3.5-4b"), &machine, 0);
    assert_eq!((four.fit, four.placement), (Fit::Good, Placement::Card));
    // The mixture of experts reads a tenth of itself for a token: on
    // the processors of a computer with the memory for it, it runs
    // well, and is the suggestion.
    let all = judge_all(CATALOGUE, &machine, |_| 0);
    assert_eq!(ids(&all, Fit::Best), ["qwen3.6-35b-a3b"]);
    // The dense 27B models do not: slow, where they fit at all.
    let dense = judge(entry("qwen3.8-27b"), &machine, 0);
    assert_eq!(dense.fit, Fit::Slow);
}

#[test]
fn a_card_that_is_not_ready_is_not_counted_on_but_is_mentioned() {
    let mut machine = laptop(16, Some(12));
    machine.card = Some(Card { memory: 12 * GIB, free: 0, ready: false });
    let nine = judge(entry("qwen3.5-9b"), &machine, 0);
    assert_eq!(nine.placement, Placement::Processor);
    assert!(nine.why.ends_with("once NVIDIA's driver is here"), "{}", nine.why);
    // Nothing is said of a card it would not fit anyway.
    let large = judge(entry("qwen3.8-27b"), &machine, 0);
    assert!(!large.why.contains("driver"), "{}", large.why);
}

#[test]
fn weights_already_in_memory_are_not_counted_again() {
    let machine = Machine { memory: 8 * GIB, free: 3 * GIB, processors: 8, vectors: true, card: None };
    let four = entry("qwen3.5-4b");
    assert_eq!(judge(four, &machine, 0).fit, Fit::TooLarge);
    let kept = judge(four, &machine, four.size);
    assert_eq!((kept.fit, kept.placement), (Fit::Good, Placement::Processor));
    // The conversation and the engine alone: the weights are there.
    assert!(kept.needs < 2 * GIB && kept.needs < four.size);
}

#[test]
fn processors_without_avx2_are_slow() {
    let mut machine = laptop(16, None);
    assert_eq!(judge(entry("qwen3.5-4b"), &machine, 0).fit, Fit::Good);
    machine.vectors = false;
    assert_eq!(judge(entry("qwen3.5-4b"), &machine, 0).fit, Fit::Slow);
    assert_eq!(judge(entry("qwen3.5-0.8b"), &machine, 0).fit, Fit::Good);
    // Fewer processors, slower; more than eight, no faster.
    assert!(pace(3 * GIB, 2, true) < pace(3 * GIB, 8, true));
    assert_eq!(pace(3 * GIB, 8, true), pace(3 * GIB, 64, true));
    assert_eq!(pace(3 * GIB, 8, true), 80);
    assert_eq!(pace(0, 8, true), u32::MAX);
}

#[test]
fn the_room_for_the_conversation_shrinks_before_the_model_does_not_fit() {
    let four = entry("qwen3.5-4b");
    let least = four.size + working(four) + u64::from(four.kv) * 8192;
    let mut machine = Machine { memory: 8 * GIB, free: 0, processors: 8, vectors: true, card: None };
    machine.free = reserve(machine.memory) + least;
    assert_eq!(judge(four, &machine, 0).window, 8192);
    machine.free -= 1;
    assert_eq!(judge(four, &machine, 0).fit, Fit::TooLarge);
    machine.free += GIB;
    assert_eq!(judge(four, &machine, 0).window, 32_768);
}

#[test]
fn the_engine_is_started_as_the_verdict_says() {
    let machine = laptop(32, Some(6));
    let four = judge(entry("qwen3.5-4b"), &machine, 0);
    assert_eq!(
        plan(&four, 8),
        Some(Plan { placement: Placement::Card, window: four.window, layers: Layers::Card, threads: 4 })
    );
    let nine = judge(entry("qwen3.5-9b"), &machine, 0);
    assert_eq!(plan(&nine, 8).map(|p| p.layers), Some(Layers::Fit));
    let none = judge(entry("qwen4-35b-a3b"), &laptop(8, None), 0);
    assert_eq!(plan(&none, 8), None);
    assert_eq!([1, 2, 4, 6, 8, 20, 64].map(threads), [1, 2, 4, 3, 4, 10, 16]);
}

#[test]
fn the_gpu_vm_must_have_memory_for_a_card_to_be_used() {
    // 2 GiB free start no GPU VM: the card is no use, and the model
    // runs on the processors where it fits them.
    let machine = Machine {
        memory: 8 * GIB,
        free: 5 * GIB / 2,
        processors: 8,
        vectors: true,
        card: Some(Card { memory: 8 * GIB, free: 8 * GIB, ready: true }),
    };
    assert_eq!(vm_memory(machine.memory, machine.free), None);
    assert_eq!(judge(entry("qwen3.5-0.8b"), &machine, 0).placement, Placement::Processor);
    assert_eq!(vm_memory(16 * GIB, 12 * GIB), Some(8 * GIB));
    assert_eq!(vm_memory(256 * GIB, 200 * GIB), Some(32 * GIB));
}
