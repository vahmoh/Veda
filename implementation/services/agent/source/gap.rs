// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Where a voice that was stopped goes on.
//!
//! The agent's voice pauses the moment someone speaks, which is mostly in the
//! middle of a word. If it turns out to go on, it does so as people do: from
//! the last place where it drew breath, or else between two words ([`last`]).

/// How far back the voice goes, at the most and at the least (ms): what it
/// said right before it stopped was talked over.
const BACK_MS: u32 = 1_000;
const LEAST_MS: u32 = 100;
/// A gap is as quiet as the quietest 25 ms, looked at in steps of 5 ms, or up
/// to twice as loud ...
const WIDTH_MS: u32 = 25;
const STEP_MS: u32 = 5;
const ALIKE: f32 = 2.0;
/// ... or than this (mean square; -56 dBFS): no breath is quieter.
const SILENT: f32 = 2_700.0;

/// Where in `said` (samples at `rate`), a voice's sound up to where it was
/// stopped, it goes on: in the last of its quietest moments.
pub fn last(said: &[i16], rate: u32) -> usize {
    let samples = |ms: u32| (rate * ms / 1_000) as usize;
    let (width, step) = (samples(WIDTH_MS), samples(STEP_MS).max(1));
    let from = said.len().saturating_sub(samples(BACK_MS));
    let to = said.len().saturating_sub(samples(LEAST_MS));
    let power = |at: usize| said[at..at + width].iter().map(|&s| s as f32 * s as f32).sum::<f32>() / width as f32;
    let starts = || (from..to.saturating_sub(width)).step_by(step);
    let quietest = starts().map(power).fold(f32::MAX, f32::min);
    let limit = (ALIKE * quietest).max(SILENT);
    // (What was only just begun is said again from its start.)
    starts().rev().find(|&at| power(at) <= limit).map_or(from, |at| at + width / 2)
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/agent/gap/tests.rs"]
mod tests;
