// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Finding the echo: the bulk delay estimator, and keeping the filters
//! aligned with what it finds (see the module documentation of [`super`]).

use alloc::vec;
use alloc::vec::Vec;

use num_traits::Float;

use super::suppress::hann_kernel;
use super::{EchoCanceller, NOISE_MAX, energy, smoothing};

/// Bands of the delay estimator.
const BANDS: usize = 32;
/// How many standard deviations above the correlation at the other delays
/// a peak must stand to give the delay, and to show a new one while the
/// filter works (the fast correlation is noisier); how many above the best
/// of them (speech has a rhythm, and the delay plus a syllable can compete
/// with the delay); and to be worth probing.
const Z_DELAY: f32 = 4.5;
const Z_CHANGE: f32 = 5.5;
const Z_LEAD: f32 = 2.5;
const Z_PROBE: f32 = 2.0;
/// Seconds of audible sound: that the shadow has to converge in before it
/// probes another delay; and without echo removed before it searches where the
/// onsets do not point to.
const CONVERGE_S: f32 = 0.3;
const BLIND_S: f32 = 0.6;
/// Onsets that correlate more than this at another delay, and nearly as well
/// as where the filter is, leave open which of them is the echo's.
const OTHER: f32 = 0.25;
const OTHER_SHARE: f32 = 0.9;
/// Seconds of audible sound that the shadow has to learn the echo at the other
/// delay; how many times as much as the main filter it must then leave to be
/// wrong; and seconds until it tries another again.
const TRIAL_S: f32 = 0.5;
const WORSE: f32 = 2.0;
const REST_S: f32 = 5.0;
/// Blocks between the start of the modelled span and an estimated delay
/// (which can be late by up to two and a half).
const ALIGN_MARGIN: usize = 3;

/// One onset correlation of the delay estimator, smoothed with its own time
/// constant: per candidate delay (in blocks), the smoothed products of the
/// capture's and the reference's onsets and the smoothed reference onset
/// energy at that delay; and the smoothed capture onset energy. Together
/// they give the normalised correlation per candidate.
struct Correlation {
    c: f32,
    cross: Vec<f32>,
    ref_energy: Vec<f32>,
    cap_energy: f32,
    /// Smoothed mean onsets per band: of the capture, and of the reference
    /// per candidate delay.
    cap_mean: [f32; BANDS],
    ref_mean: Vec<[f32; BANDS]>,
    norm: Vec<f32>,
    /// Best candidate and for how many updates it has stayed the best, give
    /// or take a block (a delay between two blocks splits the peak).
    best: usize,
    stable: u32,
    /// How many standard deviations the peak stands above the candidates
    /// outside it, and above the best of them.
    z: f32,
    zm: f32,
}

impl Correlation {
    fn new(c: f32, candidates: usize) -> Correlation {
        Correlation {
            c,
            cross: vec![0.0; candidates],
            ref_energy: vec![0.0; candidates],
            cap_energy: 0.0,
            cap_mean: [0.0; BANDS],
            ref_mean: vec![[0.0; BANDS]; candidates],
            norm: vec![0.0; candidates],
            best: 0,
            stable: 0,
            z: 0.0,
            zm: 0.0,
        }
    }

    fn reset(&mut self) {
        self.cross.fill(0.0);
        self.ref_energy.fill(0.0);
        self.cap_energy = 0.0;
        self.cap_mean = [0.0; BANDS];
        self.ref_mean.fill([0.0; BANDS]);
        self.norm.fill(0.0);
        self.best = 0;
        self.stable = 0;
        self.z = 0.0;
        self.zm = 0.0;
    }

    /// Takes the statistics of `other` (not its time constant).
    fn copy_from(&mut self, other: &Correlation) {
        self.cross.copy_from_slice(&other.cross);
        self.ref_energy.copy_from_slice(&other.ref_energy);
        self.cap_energy = other.cap_energy;
        self.cap_mean = other.cap_mean;
        self.ref_mean.copy_from_slice(&other.ref_mean);
        self.norm.copy_from_slice(&other.norm);
        self.best = other.best;
        self.stable = other.stable;
        self.z = other.z;
        self.zm = other.zm;
    }

    /// Adds a block: the products of the capture's onsets with the
    /// reference's at every candidate delay (`prod`), the reference's onsets
    /// there (`refs`) and their energy, and the capture's. The runner-up must
    /// lie outside the best candidate's peak, which onsets (tens of
    /// milliseconds long) make `peak_width` blocks wide on either side.
    fn update<'a>(
        &mut self,
        prod: &[f32],
        refs: impl Iterator<Item = (&'a [f32; BANDS], f32)>,
        cap: &[f32; BANDS],
        cap_energy: f32,
        peak_width: usize,
    ) {
        let c = self.c;
        self.cap_energy += c * (cap_energy - self.cap_energy);
        for (m, &v) in self.cap_mean.iter_mut().zip(cap) {
            *m += c * (v - *m);
        }
        // Covariances rather than plain products: onsets are never
        // negative, and their means would add to every candidate. (At a delay
        // where nothing has played yet there is nothing to compare.)
        let dot = |a: &[f32; BANDS], b: &[f32; BANDS]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
        let cap_var = (self.cap_energy - dot(&self.cap_mean, &self.cap_mean)).max(0.0);
        let mut best = 0;
        for (q, (onsets, energy)) in refs.enumerate() {
            self.cross[q] += c * (prod[q] - self.cross[q]);
            self.ref_energy[q] += c * (energy - self.ref_energy[q]);
            let mean = &mut self.ref_mean[q];
            for (m, &v) in mean.iter_mut().zip(onsets) {
                *m += c * (v - *m);
            }
            let ref_var = (self.ref_energy[q] - dot(mean, mean)).max(0.0);
            self.norm[q] = (self.cross[q] - dot(&self.cap_mean, mean)) / Float::sqrt(ref_var * cap_var + 1e-12);
            if self.norm[q] > self.norm[best] {
                best = q;
            }
        }
        let (mut second, mut n, mut sum, mut sum2) = (f32::MIN, 0.0f32, 0.0f32, 0.0f32);
        for (q, &v) in self.norm.iter().enumerate() {
            if q.abs_diff(best) > peak_width {
                second = second.max(v);
                n += 1.0;
                sum += v;
                sum2 += v * v;
            }
        }
        let score = self.norm[best];
        let mean = sum / n.max(1.0);
        let sd = Float::sqrt((sum2 / n.max(1.0) - mean * mean).max(0.0));
        self.z = (score - mean) / (sd + 1e-6);
        self.zm = (score - second.max(0.0)) / (sd + 1e-6);
        if best.abs_diff(self.best) <= 1 {
            self.stable = self.stable.saturating_add(1);
        } else {
            self.stable = 0;
        }
        self.best = best;
    }

    /// The peak stands at least `z` standard deviations above the
    /// correlation at the delays outside it, and well above the best of them.
    fn clear(&self, z: f32) -> bool {
        self.z >= z && self.zm >= Z_LEAD
    }

    /// The best delay to a fraction of a block (the vertex of the parabola
    /// through the best candidate and its neighbours).
    fn fractional(&self) -> f32 {
        let b = self.best;
        if b == 0 || b + 1 >= self.norm.len() {
            return b as f32;
        }
        let (l, m, r) = (self.norm[b - 1], self.norm[b], self.norm[b + 1]);
        let den = l - 2.0 * m + r;
        let d = if den < 0.0 { (0.5 * (l - r) / den).clamp(-0.5, 0.5) } else { 0.0 };
        b as f32 + d
    }
}

/// Band energies as log2, floored.
fn logs(energies: &[f32; BANDS], floor: &[f32; BANDS]) -> [f32; BANDS] {
    core::array::from_fn(|i| Float::log2(energies[i].max(1e-30)).max(floor[i]))
}

/// Finds the bulk delay between reference and capture by correlating their
/// onsets (see the module documentation).
pub(super) struct DelayEstimator {
    /// Bin range of every band.
    bands: [(usize, usize); BANDS],
    /// The windowed spectrum of a frame (scratch).
    re: Vec<f32>,
    im: Vec<f32>,
    /// Log2 of each band's lowest energy (-70 dBFS).
    floor_log: [f32; BANDS],
    /// Last band log-energies of reference and capture.
    ref_last: [f32; BANDS],
    cap_last: [f32; BANDS],
    /// Noise floor of the capture's band energies.
    cap_noise: [f32; BANDS],
    /// Smoothed band energies of reference and capture (while the reference
    /// plays), whose ratio carries the capture's floor over to the reference.
    ref_level: [f32; BANDS],
    cap_level: [f32; BANDS],
    c_level: f32,
    /// Reference onsets per block and their energy, newest at `head`.
    ref_flux: Vec<[f32; BANDS]>,
    ref_flux_energy: Vec<f32>,
    head: usize,
    /// This block's capture onsets times the reference onsets at every
    /// candidate delay (scratch).
    prod: Vec<f32>,
    /// The correlation over about a second, which gives the delay, and over
    /// about 0.3 s, which notices a new delay sooner.
    slow: Correlation,
    fast: Correlation,
    updates: u32,
    /// For how many blocks the microphone has given nothing but zeros while
    /// there was something to hear; and in how many more its own start shows.
    unheard: usize,
    starts: u32,
    /// Half width of a correlation peak in blocks (40 ms).
    peak_width: usize,
    /// Updates (blocks) in 0.25 s: how long a new delay must persist.
    change_updates: u32,
    floor_rise: f32,
}

impl DelayEstimator {
    pub(super) fn new(rate: u32, block: usize, candidates: usize) -> DelayEstimator {
        let n = 2 * block;
        let bin_hz = rate as f32 / n as f32;
        let lo = 200.0 / bin_hz;
        let hi = (4000.0f32.min(rate as f32 * 0.45)) / bin_hz;
        let mut bands = [(0usize, 0usize); BANDS];
        let mut floor_log = [0.0f32; BANDS];
        for i in 0..BANDS {
            let a = ((lo + (hi - lo) * i as f32 / BANDS as f32) as usize).min(block);
            let b = ((lo + (hi - lo) * (i + 1) as f32 / BANDS as f32) as usize).clamp(a + 1, block + 1);
            bands[i] = (a, b);
            // A -70 dBFS signal: 1e-7 x 2B per bin, 3/8 of it windowed.
            floor_log[i] = Float::log2(0.375e-7 * n as f32 * (b - a) as f32);
        }
        let mut d = DelayEstimator {
            bands,
            re: vec![0.0; block + 1],
            im: vec![0.0; block + 1],
            floor_log,
            ref_last: floor_log,
            cap_last: floor_log,
            cap_noise: [NOISE_MAX; BANDS],
            ref_level: [0.0; BANDS],
            cap_level: [0.0; BANDS],
            c_level: smoothing(block, rate, 1.0),
            ref_flux: vec![[0.0; BANDS]; candidates],
            ref_flux_energy: vec![0.0; candidates],
            head: 0,
            prod: vec![0.0; candidates],
            slow: Correlation::new(smoothing(block, rate, 1.0), candidates),
            fast: Correlation::new(smoothing(block, rate, 0.3), candidates),
            updates: 0,
            unheard: 0,
            starts: 0,
            peak_width: ((0.04 * rate as f32) as usize).div_ceil(block),
            change_updates: (0.25 * rate as f32 / block as f32) as u32,
            floor_rise: Float::powf(10.0, 0.3 * block as f32 / rate as f32),
        };
        d.reset();
        d
    }

    pub(super) fn reset(&mut self) {
        self.ref_last = self.floor_log;
        self.cap_last = self.floor_log;
        self.cap_noise = [NOISE_MAX; BANDS];
        self.ref_level = [0.0; BANDS];
        self.cap_level = [0.0; BANDS];
        self.ref_flux.fill([0.0; BANDS]);
        self.ref_flux_energy.fill(0.0);
        self.slow.reset();
        self.fast.reset();
        self.updates = 0;
        self.unheard = 0;
        self.starts = 0;
    }

    /// Band energies of a frame, from its spectrum: Hann-windowed. (A frame
    /// that is cut off at its ends has some of every note in all bands, more
    /// or less of it as the note's phase is there: a sustained sound would
    /// be full of onsets that are none, and that are others in its echo.)
    fn energies(&mut self, re: &[f32], im: &[f32]) -> [f32; BANDS] {
        hann_kernel(re, im, &mut self.re, &mut self.im);
        self.bands.map(|(a, b)| energy(&self.re[a..b], &self.im[a..b]))
    }

    /// Adds the next reference block (the spectrum of its 2B window; `silent`
    /// when that window is all zeros).
    pub(super) fn push_reference(&mut self, re: &[f32], im: &[f32], silent: bool) {
        let mut flux = [0.0; BANDS];
        let mut energy = 0.0;
        if silent {
            self.ref_last = self.floor_log;
        } else {
            // The capture's onsets start where its band energies rise above
            // its noise floor (see `push_capture`), the reference's where the
            // echo of its band energies would: at the capture's floor scaled
            // by how much louder the reference is. (Floored at different
            // levels, the onsets of a syllable's attack would show in the
            // reference a block or two before they show in the capture.)
            let energies = self.energies(re, im);
            let mut floor = self.floor_log;
            for (i, f) in floor.iter_mut().enumerate() {
                self.ref_level[i] += self.c_level * (energies[i] - self.ref_level[i]);
                if self.cap_level[i] > 0.0 && self.cap_noise[i] < NOISE_MAX {
                    let scaled = 2.0 * self.cap_noise[i] * self.ref_level[i] / self.cap_level[i];
                    *f = f.max(Float::log2(scaled + 1e-30));
                }
            }
            let logs = logs(&energies, &floor);
            for i in 0..BANDS {
                // Onsets only (rises of the band energy, at most 24 dB): the
                // room smears decays but keeps onsets in place.
                flux[i] = (logs[i] - self.ref_last[i]).clamp(0.0, 4.0);
                energy += flux[i] * flux[i];
            }
            self.ref_last = logs;
        }
        self.head = (self.head + 1) % self.ref_flux.len();
        self.ref_flux[self.head] = flux;
        self.ref_flux_energy[self.head] = energy;
    }

    /// True when the reference had onsets within the searched delays.
    pub(super) fn reference_active(&self) -> bool {
        self.ref_flux_energy.iter().any(|&e| e > 0.0)
    }

    /// Correlates the capture block's onsets (from the spectrum of its 2B
    /// window) with the reference history. `searching`: the filters do not
    /// work, and a new delay is accepted sooner.
    pub(super) fn push_capture(&mut self, re: &[f32], im: &[f32], searching: bool) {
        // Background noise has no onsets: floor each band at twice its level.
        let energies = self.energies(re, im);
        let mut floor = [0.0f32; BANDS];
        for (i, f) in floor.iter_mut().enumerate() {
            let e = energies[i];
            let n = &mut self.cap_noise[i];
            *n = if e < *n { e } else { (*n * self.floor_rise).min(NOISE_MAX) };
            *f = Float::log2(2.0 * *n + 1e-30).max(self.floor_log[i]);
            self.cap_level[i] += self.c_level * (e - self.cap_level[i]);
        }
        let logs = logs(&energies, &floor);
        let mut flux = [0.0; BANDS];
        let mut energy = 0.0;
        for i in 0..BANDS {
            flux[i] = (logs[i] - self.cap_last[i]).clamp(0.0, 4.0);
            energy += flux[i] * flux[i];
        }
        self.cap_last = logs;
        let len = self.ref_flux.len();
        // A microphone that has given only zeros for longer than an echo takes
        // has just started: the two frames that this shows in have no onsets.
        if re.iter().chain(im).all(|&v| v == 0.0) {
            self.unheard += 1;
        } else if core::mem::take(&mut self.unheard) > len {
            self.starts = 2;
        }
        if self.starts > 0 {
            self.starts -= 1;
            (flux, energy) = ([0.0; BANDS], 0.0);
        }
        for q in 0..len {
            let i = (self.head + len - q) % len;
            let mut x = 0.0;
            for (a, b) in flux.iter().zip(&self.ref_flux[i]) {
                x += a * b;
            }
            self.prod[q] = x;
        }
        let refs =
            || (0..len).map(|q| (self.head + len - q) % len).map(|i| (&self.ref_flux[i], self.ref_flux_energy[i]));
        self.slow.update(&self.prod, refs(), &flux, energy, self.peak_width);
        self.fast.update(&self.prod, refs(), &flux, energy, self.peak_width);
        self.updates = self.updates.saturating_add(1);
        // A clear peak of the fast correlation that has stayed away from the
        // slow one's for a while is a new delay (the echo path changed): the
        // slow correlation, which would take seconds to forget the old one,
        // starts again from the fast one. While the filters work, the peak
        // must stand out more and the slow correlation must have lost its
        // own (speech has a rhythm: the fast correlation can show the delay
        // plus a syllable for a moment).
        let accept =
            if searching { self.fast.clear(Z_DELAY) } else { self.fast.clear(Z_CHANGE) && !self.slow.clear(Z_DELAY) };
        if accept
            && self.fast.stable >= self.change_updates
            && self.fast.best.abs_diff(self.slow.best) > self.peak_width
        {
            self.slow.copy_from(&self.fast);
        }
    }

    /// The delay in blocks (to a fraction of one), if the estimate is clear.
    pub(super) fn estimate(&self) -> Option<f32> {
        (self.updates >= 20 && self.slow.stable >= 8 && self.slow.clear(Z_DELAY)).then(|| self.slow.fractional())
    }

    /// The delay (in blocks) the fast correlation points to, when its peak
    /// stands out somewhat and has for a while: worth probing.
    fn candidate(&self) -> Option<usize> {
        (self.updates >= 20 && self.fast.stable >= 8 && self.fast.z >= Z_PROBE).then_some(self.fast.best)
    }

    /// The delay before or after the `parts` blocks from `start` on that the
    /// last second's onsets point to as well. (Music that repeats itself
    /// sounds the same a bar later: a filter that is a bar off removes its
    /// echo, until the tune changes.)
    pub(super) fn elsewhere(&self, start: usize, parts: usize) -> Option<usize> {
        let norm = &self.slow.norm;
        let best = |among: &dyn Fn(usize) -> bool| {
            (0..norm.len()).filter(|&q| among(q)).max_by(|&a, &b| norm[a].total_cmp(&norm[b]))
        };
        let span = start..start + parts;
        let here = best(&|q| span.contains(&q))?;
        // (A peak on the edge of the span is one, not two.)
        let there = best(&|q| !span.contains(&q) && q.abs_diff(here) > self.peak_width)?;
        (norm[there] > OTHER && norm[there] > OTHER_SHARE * norm[here]).then_some(there)
    }

    /// How well the onsets fit at every delay, over a second and over less.
    #[cfg(test)]
    pub(super) fn correlations(&self) -> impl Iterator<Item = f32> {
        self.slow.norm.iter().chain(&self.fast.norm).copied()
    }

    /// Forgets the delay learnt before the last few tenths of a second (the
    /// echo path has changed): the slow correlation starts again from the
    /// fast one.
    pub(super) fn forget(&mut self) {
        self.slow.copy_from(&self.fast);
    }
}

impl EchoCanceller {
    /// Moves the reference alignment so that the echo path fits the filters:
    /// by the converged filter's energy profile while it works, or else by
    /// the delay estimator when the echo now starts before the modelled span
    /// (where no filter can follow it) or late in it.
    pub(super) fn control_alignment(&mut self) {
        self.probe();
        if self.realign_wait > 0 {
            self.realign_wait -= 1;
            return;
        }
        let wait = (0.5 * self.rate as f32 / self.block as f32) as u32;
        let profile = self.w.scanned >= self.parts;
        let (start, estimate) = (self.delay as f32, self.delay_est.estimate());
        // The echo starts before the span by more than the estimate's
        // precision; and by no more than a peak is wide.
        let before = estimate.filter(|&q| q + 1.0 < start);
        let just_before = before.filter(|&q| q + self.delay_est.peak_width as f32 >= start);
        if let Some(q) = just_before.filter(|_| !self.left.proven()) {
            // A filter that works all the same may only have learnt what is
            // being held (a chord): it fails at the next note. (Further before,
            // the onsets may be those of another beat: see `compare_delays`.)
            self.learn_anew(q, wait);
        } else if profile && self.adapted && self.w.strongest() == 0 && self.delay > 0 {
            // The response may start before the span: move it a block
            // earlier (the filters keep what they learnt).
            self.realign(self.delay - 1);
            self.realign_wait = wait;
        } else if profile && self.working && self.work_age >= wait {
            // A filter that has worked for a while knows best: keep its
            // strongest partition near the front of the span. (A young
            // filter's partitions hold more of what it has yet to learn than
            // of the echo path.)
            let p = self.w.strongest();
            if p >= 3 {
                self.realign(self.delay + p - 1);
                self.realign_wait = wait;
            }
        } else if let Some(q) = estimate {
            // Else, while the filters do not work, the span starts a few
            // blocks before the estimated delay when the echo starts before
            // it or late in it (the filters learn an echo at the front of the
            // span fastest, and the shift keeps what they learnt).
            let late = q > start + (self.parts / 2) as f32;
            // (What someone says over the echo can seem to come after it: a
            // filter that is trusted has to agree.)
            if self.working || !(self.left.lost() || (late && self.w.late())) {
                // (A young filter that works is left to settle.)
            } else if before.is_some() {
                self.learn_anew(q, wait);
            } else if late {
                self.realign((q as usize).saturating_sub(ALIGN_MARGIN));
                self.realign_wait = wait;
                // (What the filters achieved before they stopped working no
                // longer tells how much echo they leave.)
                self.forget_reduction();
            }
        }
    }

    /// The echo starts at `q`, before the span: that is moved there, and the
    /// filters start again, as what they learnt belongs to another echo path.
    /// The alignment then stays for `wait` blocks.
    fn learn_anew(&mut self, q: f32, wait: u32) {
        self.realign((q as usize).saturating_sub(ALIGN_MARGIN));
        self.reset_filter();
        self.realign_wait = wait;
    }

    /// While the main filter neither works nor is trusted, the shadow probes
    /// the delay that the fast onset correlation points to, before that is
    /// certain: if the echo is there, the shadow converges, and the main
    /// filter takes it with its delay (see `compare_filters`). Once the main
    /// filter works, the shadow follows it again.
    fn probe(&mut self) {
        if self.compare_delays() {
            return;
        }
        if self.working && self.sh_delay != self.delay {
            self.sh.copy_from(&self.w);
            self.sh_delay = self.delay;
        }
        if self.working || !self.left.lost() {
            self.unexplained = 0;
            return;
        }
        // (Nothing is learnt while nothing is heard: a pause between two
        // words is no time to converge in.)
        if !self.far_active || !self.left.heard() {
            return;
        }
        if self.probe_wait > 0 {
            self.probe_wait -= 1;
            return;
        }
        // (A shadow that has started to remove echo stays where it is.)
        if self.cmp_s < 0.5 * self.cmp_d {
            self.unexplained = 0;
            return;
        }
        self.unexplained = self.unexplained.saturating_add(1);
        let blocks = |seconds: f32| (seconds * self.rate as f32 / self.block as f32) as u32;
        // Not where either filter has shown that the echo is not (an empty
        // main filter has shown nothing: it only learns from the shadow).
        let near = |a: usize, b: usize| a.abs_diff(b) <= 1;
        let shown = |s: usize| near(s, self.sh_delay) || (near(s, self.delay) && !self.w.is_empty());
        // Where the onsets point to, or else (or if the shadow is already
        // there) the next of the spans that together cover all the searched
        // delays, overlapping by a few blocks. (This blind search waits until
        // no filter has removed echo for a while: at the start, the echo is
        // most likely in the first span.)
        let hint = self.delay_est.candidate().map(|q| q.saturating_sub(ALIGN_MARGIN).min(self.max_delay));
        let mut start = hint.filter(|&s| !shown(s));
        if start.is_none() && self.unexplained > blocks(BLIND_S) {
            let step = self.parts.saturating_sub(4).max(1);
            let spans = self.max_delay / step + 1;
            for _ in 0..spans {
                self.probe_next = (self.probe_next + 1) % spans;
                let s = (self.probe_next * step).min(self.max_delay);
                if !shown(s) {
                    start = Some(s);
                    break;
                }
            }
        }
        if let Some(start) = start {
            self.sh.clear();
            self.sh_jumped = false;
            self.sh_delay = start;
            // Time for the shadow to converge before it moves again.
            self.probe_wait = blocks(CONVERGE_S);
        }
    }

    /// While the main filter works, but the onsets fit another delay as well,
    /// the shadow tries that one: the main filter takes it if it proves
    /// better, as music seldom repeats itself exactly. Returns whether the
    /// shadow is busy with that.
    fn compare_delays(&mut self) -> bool {
        let blocks = |seconds: f32| (seconds * self.rate as f32 / self.block as f32) as u32;
        let (trial, rest) = (blocks(TRIAL_S), blocks(REST_S));
        self.trial_rest = if self.left.lost() { 0 } else { self.trial_rest.saturating_sub(1) };
        let other = self.delay_est.elsewhere(self.delay, self.parts);
        if self.trial > 0 {
            if self.far_active && self.left.heard() {
                self.trial = (self.trial - 1).max(1);
            }
            let (main, shadow) = self.jump.errors();
            let wrong = self.trial == 1 && shadow > WORSE * main;
            if self.working && other.is_some() && !wrong {
                return true;
            }
            self.trial = 0;
            if wrong {
                self.trial_rest = rest;
            }
        } else if let Some(other) = other
            && self.working
            && self.trial_rest == 0
            && !self.sh_jumped
        {
            self.sh.clear();
            self.sh_delay = other.saturating_sub(ALIGN_MARGIN).min(self.max_delay);
            self.trial = trial;
            return true;
        }
        false
    }

    /// Changes the bulk delay to `delay` blocks, shifting the filters'
    /// partitions so that what they learnt stays in place.
    fn realign(&mut self, delay: usize) {
        let delay = delay.min(self.max_delay);
        if delay == self.delay {
            return;
        }
        let d = delay as isize - self.delay as isize;
        self.w.shift(d);
        if self.sh_delay == self.delay {
            self.sh.shift(d);
            self.sh_delay = delay;
        }
        self.delay = delay;
        self.norm_stale = true;
    }
}
