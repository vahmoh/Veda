// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of the home as a whole.

use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Range;
use core::sync::atomic::{AtomicU64, Ordering};
use std::format;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;

mod cases;
pub mod check;
mod forged;
mod histories;
mod links;
pub mod model;
mod recorded;
pub mod requests;
pub mod simulation;
mod trees;
mod waiting;

pub use simulation::{Rng, SimulatedDisk};

/// Runs a test for each of these seeds, several at once, until one fails:
/// what failed.
pub fn each_seed(seeds: Range<u64>, test: impl Fn(u64) -> Result<(), String> + Sync) -> Vec<String> {
    let (next, failures) = (AtomicU64::new(seeds.start), Mutex::new(Vec::new()));
    let work = || {
        loop {
            let seed = next.fetch_add(1, Ordering::Relaxed);
            if seed >= seeds.end || !failures.lock().unwrap().is_empty() {
                return;
            }
            let done = catch_unwind(AssertUnwindSafe(|| test(seed)));
            if let Err(error) = done.unwrap_or_else(|_| Err("it panicked".into())) {
                failures.lock().unwrap().push(format!("seed {seed}: {error}"));
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |count| count.get()) {
            scope.spawn(work);
        }
    });
    failures.into_inner().unwrap()
}

/// The tests at random, to run by hand: for as many seeds, from `FIRST` on,
/// as `HISTORIES`, `WAITING` and `FORGED` say.
#[test]
#[ignore = "runs for as long as it is told to"]
fn many_more_seeds() {
    let number = |name: &str| std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(0);
    let seeds = |test: &str| number("FIRST")..number("FIRST") + number(test);
    let counts = histories::Counts::default();
    let failures = [
        each_seed(seeds("HISTORIES"), |seed| histories::live(seed, histories::Broken::Nothing, &counts)),
        each_seed(seeds("WAITING"), |seed| waiting::live(seed).map(|_| ())),
        each_seed(seeds("FORGED"), |seed| forged::live(seed).map(|_| ())),
    ];
    std::println!("{counts:#?}");
    assert!(failures.iter().all(Vec::is_empty), "{failures:#?}");
}
