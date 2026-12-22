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
mod tests {
    use alloc::vec::Vec;

    use super::*;

    const RATE: u32 = 24_000;

    /// Sound of the lengths and loudnesses given (ms, amplitude).
    fn sound(parts: &[(u32, f32)]) -> Vec<i16> {
        let mut said = Vec::new();
        for &(ms, loud) in parts {
            for i in 0..RATE * ms / 1_000 {
                said.push((loud * (i as f32 * core::f32::consts::TAU * 200.0 / RATE as f32).sin()) as i16);
            }
        }
        said
    }

    /// Where it goes on, in ms before it was stopped.
    fn back(parts: &[(u32, f32)]) -> u32 {
        let said = sound(parts);
        (said.len() - last(&said, RATE)) as u32 * 1_000 / RATE
    }

    #[test]
    fn it_goes_on_where_it_drew_breath() {
        // A pause between two sentences, though it is quieter between two
        // words after it, and right before the words.
        let at = back(&[(900, 9_000.0), (200, 10.0), (300, 9_000.0), (40, 600.0), (300, 9_000.0)]);
        assert!((640..=680).contains(&at), "{at} ms");
        // Two of them: the later one.
        let at = back(&[(300, 9_000.0), (100, 0.0), (200, 9_000.0), (100, 20.0), (300, 9_000.0)]);
        assert!((300..=340).contains(&at), "{at} ms");
    }

    #[test]
    fn or_between_two_words() {
        let at = back(&[(1_500, 9_000.0), (40, 600.0), (350, 9_000.0)]);
        assert!((350..=390).contains(&at), "{at} ms");
        // Not in the last moment, which was talked over ...
        let at = back(&[(600, 9_000.0), (40, 900.0), (300, 9_000.0), (40, 600.0), (50, 9_000.0)]);
        assert!((390..=430).contains(&at), "{at} ms");
        // ... nor long ago.
        let at = back(&[(500, 9_000.0), (200, 0.0), (1_200, 9_000.0)]);
        assert!((100..=1_000).contains(&at), "{at} ms");
    }

    #[test]
    fn what_was_only_just_begun_is_said_again() {
        for ms in [0, 5, 20, 90, 120] {
            assert_eq!(last(&sound(&[(ms, 9_000.0)]), RATE), 0, "{ms} ms");
        }
    }
}
