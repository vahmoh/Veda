// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Many requests at once, which wait for the disk: what they want comes in
//! any order, and may be out of date by then. Each has to be as if it were
//! made alone, at the moment that it is done.

use alloc::rc::Rc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};
use std::format;

use proto::fs::FsError;

use super::check::check;
use super::each_seed;
use super::histories::{Broken, Counts, History, Outcome};
use super::requests::{Request, difference, set_time, state_of_home, state_of_tree};
use crate::home::{Page, Stop, Waiting, Wanted, read_block};

/// A request, and what it waits for.
struct Pending {
    request: Request,
    waiting: Waiting,
    /// What was asked of the disk and has not come yet: some was read
    /// already, before what others write now.
    asked: Vec<(Wanted, Option<Option<Rc<Page>>>)>,
    runs: usize,
}

/// Runs a request once: whether it is done. Then the tree in memory has to
/// answer the same.
fn attempt(history: &mut History, pending: &mut Pending) -> Outcome<bool> {
    history.now += 1;
    pending.runs += 1;
    let request = &pending.request;
    let answer = history.home.attempt(&mut pending.waiting, history.now, |op| request.of_home(op, &[]));
    let answer = match answer {
        Ok(answer) => Ok(answer),
        Err(Stop::Failed(FsError::NoSpace)) => return Ok(true),
        Err(Stop::Failed(error)) => Err(error),
        Err(Stop::Wait) => {
            for &wanted in pending.waiting.wanted() {
                let is_read_now = history.rng.chance(50);
                let page = is_read_now.then(|| read_block(&history.disk, wanted.block()));
                pending.asked.push((wanted, page));
            }
            assert!(!pending.asked.is_empty(), "it waits for nothing");
            return Ok(false);
        }
    };
    set_time(history.now);
    let expected = request.of_tree(&mut history.tree, &[]);
    if answer != expected {
        return Err(format!("{request:?}: {answer:?}, not {expected:?}"));
    }
    Ok(true)
}

/// Many requests at once, from a seed: how often one of them ran at the most.
pub fn live(seed: u64) -> Outcome<usize> {
    let counts = Counts::default();
    let mut history = History::new(seed, Broken::Nothing, &counts);
    let mut pending: Vec<Pending> = Vec::new();
    let mut most_runs = 0;
    for _ in 0..1500 {
        history.home.set_cache(30);
        if pending.len() < 6 && history.rng.chance(30) {
            let request = history.any_request(&state_of_tree(&history.tree));
            let mut new = Pending { request, waiting: Waiting::default(), asked: Vec::new(), runs: 0 };
            if !attempt(&mut history, &mut new)? {
                pending.push(new);
            }
        } else if !pending.is_empty() {
            // One block comes, of all that were asked for.
            let i = history.rng.below(pending.len() as u64) as usize;
            let mut one = pending.swap_remove(i);
            let (wanted, page) = one.asked.swap_remove(history.rng.below(one.asked.len() as u64) as usize);
            let page = page.unwrap_or_else(|| read_block(&history.disk, wanted.block()));
            history.home.arrived(&mut one.waiting, wanted, page);
            if !one.asked.is_empty() || !attempt(&mut history, &mut one)? {
                pending.push(one);
            } else {
                most_runs = most_runs.max(one.runs);
            }
        }
        if history.rng.chance(3) {
            history.save()?;
            history.clear()?;
        }
    }
    history.save()?;
    check(&mut history.home, &history.disk)?;
    let is = state_of_home(&mut history.home, &history.disk, false)?;
    match difference(&is, &state_of_tree(&history.tree), false) {
        Some(difference) => Err(difference),
        None => Ok(most_runs),
    }
}

#[test]
fn requests_that_wait_do_not_disturb_one_another() {
    let most_runs = AtomicUsize::new(0);
    let failures = each_seed(1..101, |seed| live(seed).map(|runs| _ = most_runs.fetch_max(runs, Ordering::Relaxed)));
    assert!(failures.is_empty(), "{failures:#?}");
    // They did wait, and none for ever.
    let most_runs = most_runs.into_inner();
    assert!((5..100).contains(&most_runs), "a request ran {most_runs} times");
}
