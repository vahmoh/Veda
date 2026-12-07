// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Which models fit a computer, where each runs best on it, and which of
//! them Veda suggests.
//!
//! **Memory decides whether a model runs.** A model needs its weights (the
//! size of its file), what it keeps of the conversation
//! ([`Entry::kv`] bytes for each token of the room it is given), and what
//! the engine works in ([`working`]). On the card it also needs what
//! CUDA takes for itself ([`CARD_OVERHEAD`]), and all of it must be free
//! on the card; on the processors it must be free in the computer's
//! memory beside what the rest of the system keeps ([`reserve`]).
//!
//! **Where it runs decides how fast.** A model that is whole on the card
//! answers faster than anyone reads. On the processors every token reads
//! the weights at work once, so the pace is the memory's speed over their
//! size ([`pace`]): a small model is quick, a large one is not, and a
//! mixture of experts reads only the experts it uses. A model too large
//! for the card but not for the computer is shared: the layers the card
//! holds run there, the rest on the processors, at the pace of that rest.
//!
//! **The room for the conversation** is the largest of [`WINDOWS`] that
//! fits: the agent's instructions and tools alone take several thousand
//! tokens, so less than the smallest is no use, and more than the largest
//! is seldom filled.
//!
//! **The suggestion** ([`Fit::Best`]) is the model that answers best
//! ([`Entry::rank`]) among those that run well here; where two are as
//! good, the one that is whole on the card.
//!
//! The figures here are estimates, made before a model is fetched. The
//! engine measures the card when it loads a model and settles how many
//! layers go where ([`Layers::Fit`]); what this module must get right is
//! the order of things, and never to call a model fit that is not.

use proto::models::{Fit, Placement};

use crate::catalogue::Entry;

pub const MIB: u64 = 1 << 20;
pub const GIB: u64 = 1 << 30;

/// The rooms for a conversation a model may be given, in tokens, largest
/// first.
pub const WINDOWS: [u32; 3] = [32_768, 16_384, 8192];

/// What CUDA takes of a card's memory for itself: its context, its
/// kernels and the libraries' work areas.
pub const CARD_OVERHEAD: u64 = 512 * MIB;
/// The least of a model worth putting on a card that cannot hold it all.
const LEAST_SHARE: u64 = GIB;
/// What Linux, NVIDIA's driver and the engine take of the GPU VM's memory
/// beside the layers that run on its processors.
const VM_OVERHEAD: u64 = 3 * GIB / 2;
/// The pace from which a model runs well, in tenths of a token a second:
/// about as fast as people read.
pub const GOOD_PACE: u32 = 60;
/// The bytes of weights a laptop's processors read in a second while they
/// compute with them, eight threads at work, with AVX2. Measured with
/// llama.cpp b13104 and Qwen3.5 0.8B (Q4_0, 527 MiB) on a Core i9-12900H:
/// 62 tokens a second, which is 32 GiB a second; an ordinary laptop's
/// memory is slower than that one's, so the estimate takes three
/// quarters of it.
const READ_RATE: u64 = 24 * GIB;

/// The graphics card models can run on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Card {
    /// Its memory, and how much of it is free (bytes; 0 where not known:
    /// NVIDIA's driver says them once it has started the card, which it
    /// does for the first program that computes on it).
    pub memory: u64,
    pub free: u64,
    /// NVIDIA's driver and CUDA's libraries are here: a model can be
    /// started on it now.
    pub ready: bool,
}

/// What a computer has to run models with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Machine {
    /// Its memory (bytes).
    pub memory: u64,
    /// What of it a model could have: what is free, and what the model
    /// that is loaded now would give back.
    pub free: u64,
    pub processors: u32,
    /// The processors have AVX2, which the engine's fast build needs.
    pub vectors: bool,
    pub card: Option<Card>,
}

/// How a model stands on a computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub fit: Fit,
    pub placement: Placement,
    /// The room for the conversation, in tokens.
    pub window: u32,
    /// The memory it takes where it runs (the card's for
    /// [`Placement::Card`], the computer's otherwise), in bytes.
    pub needs: u64,
    /// Its pace, in tenths of a token a second; `u32::MAX` on the card,
    /// where it is not what limits a conversation.
    pub pace: u32,
    /// Why, in words.
    pub why: String,
}

/// How the engine divides a model's layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layers {
    /// All on the card.
    Card,
    /// None on the card.
    Processor,
    /// As many on the card as the engine finds room for when it loads
    /// the model.
    Fit,
}

/// What the engine is started with for a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub placement: Placement,
    pub window: u32,
    pub layers: Layers,
    /// The threads that compute, where the processors do.
    pub threads: u32,
}

/// What the engine works in beside the weights and the conversation: its
/// own memory and its buffers, which grow a little with the model.
pub fn working(entry: &Entry) -> u64 {
    256 * MIB + entry.size / 24
}

/// What stays the rest of the system's on a computer with `memory` bytes,
/// whatever a model takes: an eighth, and no less than 1 GiB.
pub fn reserve(memory: u64) -> u64 {
    (memory / 8).max(GIB)
}

/// The memory the GPU VM is given on a computer with `memory` bytes of
/// which `free` are free, in bytes, as the compute service sizes it;
/// `None` where it does not start.
pub fn vm_memory(memory: u64, free: u64) -> Option<u64> {
    compute::sizing::memory(memory, free).map(|mib| mib * MIB)
}

/// The pace of `bytes` of weights at work on `processors` processors, in
/// tenths of a token a second. Threads beyond eight add little (memory
/// is what limits them), and the build without AVX2 is some three times
/// slower.
pub fn pace(bytes: u64, processors: u32, vectors: bool) -> u32 {
    let threads = u64::from(processors.clamp(1, 8));
    let rate = READ_RATE / 8 * threads / if vectors { 1 } else { 3 };
    u32::try_from(rate.saturating_mul(10) / bytes.max(1)).unwrap_or(u32::MAX)
}

/// The weights at work on each token, of `bytes` of the model's.
fn at_work(entry: &Entry, bytes: u64) -> u64 {
    (u128::from(bytes) * u128::from(entry.active) / u128::from(entry.parameters.max(1))) as u64
}

/// `3.2 GiB`, `512 MiB`.
pub fn size(bytes: u64) -> String {
    if bytes >= GIB {
        let tenths = (bytes + GIB / 20) * 10 / GIB;
        if tenths.is_multiple_of(10) {
            format!("{} GiB", tenths / 10)
        } else {
            format!("{}.{} GiB", tenths / 10, tenths % 10)
        }
    } else {
        format!("{} MiB", bytes.div_ceil(MIB))
    }
}

/// The windows `entry` may be given, largest first.
fn windows(entry: &Entry) -> impl Iterator<Item = u32> + '_ {
    WINDOWS.into_iter().filter(|&w| w <= entry.context)
}

/// A way a model could run.
struct Way {
    placement: Placement,
    window: u32,
    needs: u64,
    pace: u32,
    why: String,
}

/// The model whole on the card, if the card has room.
fn on_card(entry: &Entry, card: &Card, machine: &Machine) -> Option<Way> {
    vm_memory(machine.memory, machine.free)?;
    windows(entry).find_map(|window| {
        let needs = entry.size + u64::from(entry.kv) * u64::from(window) + working(entry) + CARD_OVERHEAD;
        (needs <= card.free).then(|| Way {
            placement: Placement::Card,
            window,
            needs,
            pace: u32::MAX,
            why: format!("fits the graphics card: {} of its {} free", size(needs), size(card.free)),
        })
    })
}

/// The model shared between the card and the processors: what the card
/// holds of it there, the rest in the GPU VM's memory.
fn shared(entry: &Entry, card: &Card, machine: &Machine) -> Option<Way> {
    let vm = vm_memory(machine.memory, machine.free)?;
    let window = windows(entry).last()?;
    let beside = u64::from(entry.kv) * u64::from(window) + working(entry) + CARD_OVERHEAD;
    let there = card.free.checked_sub(beside).filter(|&there| there >= LEAST_SHARE && there < entry.size)?;
    let rest = entry.size - there;
    let needs = rest + VM_OVERHEAD;
    (needs <= vm).then(|| {
        let tenths = there * 10 / entry.size;
        Way {
            placement: Placement::Shared,
            window,
            needs,
            pace: pace(at_work(entry, rest), machine.processors, true),
            why: format!(
                "about {tenths} tenths of it fit the graphics card ({} free); the rest runs on the processor",
                size(card.free)
            ),
        }
    })
}

/// The model on a card whose memory is not known yet: the engine puts as
/// much of it there as the card holds when it loads it, and the rest in
/// the GPU VM's memory, which has to have room for all of it. Its pace is
/// no less than the processors' alone.
fn unmeasured(entry: &Entry, machine: &Machine) -> Option<Way> {
    let vm = vm_memory(machine.memory, machine.free)?;
    let needs = entry.size + VM_OVERHEAD;
    let window = windows(entry).last()?;
    (needs <= vm).then(|| Way {
        placement: Placement::Shared,
        window,
        needs,
        pace: pace(at_work(entry, entry.size), machine.processors, true),
        why: "runs on the graphics card as far as it holds it: its memory is known once it has been started".into(),
    })
}

/// The model on the processors, if the computer's memory has room.
/// `resident` bytes of its weights are in memory already, wherever it
/// runs: a model kept in memory takes none again.
fn on_processor(entry: &Entry, machine: &Machine, resident: u64) -> Result<Way, (u64, u64)> {
    let spare = machine.free.saturating_sub(reserve(machine.memory));
    let weights = entry.size.saturating_sub(resident);
    let least = weights + working(entry);
    let found = windows(entry).find_map(|window| {
        let needs = least + u64::from(entry.kv) * u64::from(window);
        (needs <= spare).then_some((window, needs))
    });
    let Some((window, needs)) = found else {
        let smallest = windows(entry).last().unwrap_or(WINDOWS[2]);
        return Err((least + u64::from(entry.kv) * u64::from(smallest), spare));
    };
    let pace = pace(at_work(entry, entry.size), machine.processors, machine.vectors);
    let slowly = if pace >= GOOD_PACE { "" } else { ", slowly" };
    Ok(Way {
        placement: Placement::Processor,
        window,
        needs,
        pace,
        why: format!("runs on the processor{slowly}, in {} of memory", size(needs)),
    })
}

/// How `entry` stands on `machine`, of which `resident` bytes of its
/// weights are in memory already (a model kept in memory). Never
/// [`Fit::Best`]: [`judge_all`] names that one.
pub fn judge(entry: &Entry, machine: &Machine, resident: u64) -> Verdict {
    let mut ways: Vec<Way> = Vec::new();
    match machine.card.filter(|card| card.ready) {
        Some(card) if card.free > 0 => {
            ways.extend(on_card(entry, &card, machine));
            if ways.is_empty() {
                ways.extend(shared(entry, &card, machine));
            }
        }
        Some(card) if card.memory == 0 => ways.extend(unmeasured(entry, machine)),
        _ => {}
    }
    let processor = on_processor(entry, machine, resident);
    let short = processor.as_ref().err().copied();
    ways.extend(processor.ok());
    // The fastest way; the card before the processors where it is as
    // fast, and all of the model there before a part.
    let rank = |placement| match placement {
        Placement::Card => 2,
        Placement::Shared => 1,
        Placement::Processor => 0,
    };
    let best = ways.into_iter().max_by_key(|way| (way.pace, rank(way.placement)));
    let Some(way) = best else {
        let (needs, spare) = short.unwrap_or_default();
        return Verdict {
            fit: Fit::TooLarge,
            placement: Placement::Processor,
            window: windows(entry).last().unwrap_or(WINDOWS[2]),
            needs,
            pace: 0,
            why: format!("needs {} of memory; this computer can spare {}", size(needs), size(spare)),
        };
    };
    let mut why = way.why;
    // A card that is not ready would change the answer: say so.
    if let Some(waiting) = machine.card.filter(|c| !c.ready && c.memory > 0)
        && way.placement == Placement::Processor
    {
        let whole = Card { free: waiting.memory.saturating_sub(256 * MIB), ..waiting };
        if on_card(entry, &whole, machine).is_some() {
            why.push_str("; it would fit the graphics card, once NVIDIA's driver is here");
        }
    }
    Verdict {
        fit: if way.pace >= GOOD_PACE { Fit::Good } else { Fit::Slow },
        placement: way.placement,
        window: way.window,
        needs: way.needs,
        pace: way.pace,
        why,
    }
}

/// Every entry of `entries` as it stands on `machine`, the suggestion
/// first ([`Fit::Best`], where any runs well), then those that run well,
/// the better first, then the slow ones, then those too large, the
/// smaller first. `resident` says how many bytes of an entry's weights
/// are in memory already.
pub fn judge_all<'a>(
    entries: impl IntoIterator<Item = &'a Entry>,
    machine: &Machine,
    resident: impl Fn(&Entry) -> u64,
) -> Vec<(&'a Entry, Verdict)> {
    let mut all: Vec<(&Entry, Verdict)> =
        entries.into_iter().map(|entry| (entry, judge(entry, machine, resident(entry)))).collect();
    let best = all
        .iter()
        .filter(|(_, verdict)| verdict.fit == Fit::Good)
        .max_by_key(|(entry, verdict)| (entry.rank, verdict.placement == Placement::Card))
        .map(|(entry, _)| entry.id);
    for (entry, verdict) in &mut all {
        if Some(entry.id) == best {
            verdict.fit = Fit::Best;
        }
    }
    all.sort_by_key(|(entry, verdict)| match verdict.fit {
        Fit::Best => (0, 0),
        Fit::Good => (1, u64::from(u32::MAX - entry.rank)),
        Fit::Slow => (2, u64::from(u32::MAX - entry.rank)),
        Fit::TooLarge => (3, entry.size),
    });
    all
}

/// What the engine is started with for a model that stands as `verdict`
/// on a computer with `processors` processors; `None` for one too large.
pub fn plan(verdict: &Verdict, processors: u32) -> Option<Plan> {
    let layers = match (verdict.fit, verdict.placement) {
        (Fit::TooLarge, _) => return None,
        (_, Placement::Card) => Layers::Card,
        (_, Placement::Shared) => Layers::Fit,
        (_, Placement::Processor) => Layers::Processor,
    };
    Some(Plan { placement: verdict.placement, window: verdict.window, layers, threads: threads(processors) })
}

/// The threads the engine computes with on `processors` processors: one
/// for each core where two processors share a core (which computing
/// with both gains nothing from), as they do on most computers with more
/// than four; at most sixteen, beyond which memory holds them back.
pub fn threads(processors: u32) -> u32 {
    let cores = if processors > 4 { processors.div_ceil(2) } else { processors };
    cores.clamp(1, 16)
}

#[cfg(test)]
mod tests {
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
}
