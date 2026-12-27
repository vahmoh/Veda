// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::fft`.

use super::*;
use rand::{RngExt, SeedableRng};
use rand_pcg::Pcg32;

fn naive(x: &[f32]) -> Vec<(f64, f64)> {
    let n = x.len();
    (0..n)
        .map(|k| {
            let (mut r, mut i) = (0f64, 0f64);
            for (t, &v) in x.iter().enumerate() {
                let a = -core::f64::consts::TAU * (k * t) as f64 / n as f64;
                r += v as f64 * a.cos();
                i += v as f64 * a.sin();
            }
            (r, i)
        })
        .collect()
}

#[test]
fn complex_and_real_fft_match_dft() {
    let mut rng = Pcg32::seed_from_u64(1);
    for n in [4usize, 8, 64, 512] {
        let x: Vec<f32> = (0..n).map(|_| rng.random_range(-1.0..1.0)).collect();
        let want = naive(&x);
        let mut re = x.clone();
        let mut im = vec![0.0; n];
        Fft::new(n).transform(&mut re, &mut im);
        let mut rf = RealFft::new(n);
        let (mut rr, mut ri) = (vec![0.0; n / 2 + 1], vec![0.0; n / 2 + 1]);
        rf.forward(&x, &mut rr, &mut ri);
        for k in 0..n {
            assert!((re[k] as f64 - want[k].0).abs() < 1e-3 * n as f64, "n={n} k={k}");
            assert!((im[k] as f64 - want[k].1).abs() < 1e-3 * n as f64, "n={n} k={k}");
            if k <= n / 2 {
                assert!((rr[k] as f64 - want[k].0).abs() < 1e-3 * n as f64, "real n={n} k={k}");
                assert!((ri[k] as f64 - want[k].1).abs() < 1e-3 * n as f64, "real n={n} k={k}");
            }
        }
    }
}

#[test]
fn real_inverse_restores_the_signal() {
    let mut rng = Pcg32::seed_from_u64(7);
    for n in [4usize, 8, 32, 256, 1024] {
        let x: Vec<f32> = (0..n).map(|_| rng.random_range(-1.0..1.0)).collect();
        let mut rf = RealFft::new(n);
        let (mut re, mut im) = (vec![0.0; n / 2 + 1], vec![0.0; n / 2 + 1]);
        rf.forward(&x, &mut re, &mut im);
        let mut back = vec![0.0; n];
        rf.inverse(&re, &im, &mut back);
        for (a, b) in x.iter().zip(&back) {
            assert!((a - b).abs() < 1e-5, "n={n}: {a} vs {b}");
        }
        // A single bin (and its implied mirror image) gives a unit cosine.
        re.fill(0.0);
        im.fill(0.0);
        re[1] = n as f32 / 2.0;
        rf.inverse(&re, &im, &mut back);
        for (t, v) in back.iter().enumerate() {
            let want = (core::f64::consts::TAU * t as f64 / n as f64).cos() as f32;
            assert!((v - want).abs() < 1e-5, "n={n} t={t}: {v} vs {want}");
        }
    }
}

#[test]
fn analyzer_finds_the_tone() {
    let rate = 44_100;
    let mut a = Analyzer::new(2048, rate, 32, 40.0, 16_000.0);
    let x: Vec<f32> =
        (0..2048).map(|i| 0.5 * (i as f32 * 1000.0 / rate as f32 * core::f32::consts::TAU).sin()).collect();
    let mut levels = vec![0.0; 32];
    a.analyze(&x, &mut levels);
    let (best, _) = levels.iter().enumerate().fold((0, 0.0f32), |b, (i, &v)| if v > b.1 { (i, v) } else { b });
    // 1 kHz lies in band log(1000/40)/log(16000/40)*32 = 17.2.
    assert_eq!(best, 17, "{levels:?}");
    assert!(levels[best] > 0.8);
    assert!(levels[2] < 0.2 && levels[30] < 0.2);
    // Silence maps to zero.
    a.analyze(&vec![0.0; 2048], &mut levels);
    assert!(levels.iter().all(|&l| l == 0.0));
}
