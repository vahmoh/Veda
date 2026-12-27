// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `screensaver`.

use super::*;
use alloc::vec::Vec;
use gfx::Bitmap;

fn frame(id: &str, w: i32, h: i32, t: f64) -> Bitmap {
    let mut saver = make(id, w, h, 1).unwrap();
    let mut b = Bitmap::new(w, h);
    saver.draw(&mut Canvas::for_bitmap(&mut b), t);
    b
}

/// The average of each channel (0 to 255) and how much the picture
/// varies (the standard deviation of its brightness).
fn stats(b: &Bitmap) -> ([f32; 3], f32) {
    let n = b.pixels.len() as f32;
    let mut sum = [0.0f32; 3];
    let mut luma = Vec::with_capacity(b.pixels.len());
    for p in &b.pixels {
        let c = [(p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF].map(|v| v as f32);
        for i in 0..3 {
            sum[i] += c[i];
        }
        luma.push(0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]);
    }
    let mean = luma.iter().sum::<f32>() / n;
    let var = luma.iter().map(|l| (l - mean) * (l - mean)).sum::<f32>() / n;
    (sum.map(|s| s / n), var.sqrt())
}

#[test]
fn every_screensaver_fills_the_screen() {
    for k in KINDS {
        for (w, h) in [(1280, 800), (1366, 768), (640, 480), (320, 200), (97, 61), (1, 1)] {
            for t in [0.0, 0.4, 3600.0 * 30.0 + 0.7] {
                let b = frame(k.id, w, h, t);
                assert!(b.pixels.iter().all(|p| p >> 24 == 0xFF), "{} {w}x{h} at {t}", k.id);
            }
        }
    }
}

#[test]
fn every_screensaver_moves_and_repeats_itself() {
    for k in KINDS {
        let a = frame(k.id, 320, 200, 10.0);
        assert_eq!(a.pixels, frame(k.id, 320, 200, 10.0).pixels, "{}", k.id);
        assert_ne!(a.pixels, frame(k.id, 320, 200, 11.0).pixels, "{}", k.id);
        // Another seed draws another picture.
        let mut other = make(k.id, 320, 200, 2).unwrap();
        let mut b = Bitmap::new(320, 200);
        other.draw(&mut Canvas::for_bitmap(&mut b), 10.0);
        assert_ne!(a.pixels, b.pixels, "{}", k.id);
    }
}

#[test]
fn every_screensaver_is_a_picture() {
    // Neither black, nor blinding, nor flat.
    for k in KINDS {
        for t in [0.0, 37.0, 600.0] {
            let (mean, spread) = stats(&frame(k.id, 480, 300, t));
            let luma = 0.3 * mean[0] + 0.59 * mean[1] + 0.11 * mean[2];
            assert!((6.0..200.0).contains(&luma), "{} at {t}: {mean:?}", k.id);
            assert!(spread > 3.0, "{} at {t}: {spread}", k.id);
        }
    }
}

#[test]
fn names_are_unique_and_known() {
    for (i, k) in KINDS.iter().enumerate() {
        assert!(KINDS[i + 1..].iter().all(|o| o.id != k.id && o.name != k.name));
        assert_eq!(kind(k.id), Some(k));
        assert!(k.id.len() <= proto::screensaver::MAX_NAME && k.id != proto::screensaver::SHUFFLE);
    }
    assert!(make("nonesuch", 10, 10, 0).is_none());
}

#[test]
fn phases_stay_precise_for_days() {
    let week = 7.0 * 86_400.0;
    // A frame later is a frame's turn further, a week in as at first.
    let step = |t: f64| phase(t + 1.0 / 30.0, 0.5) - phase(t, 0.5);
    assert!((step(week) - step(0.0)).abs() < 1e-4);
    assert!((0.0..core::f32::consts::TAU).contains(&phase(-3.0, 1.0)));
    assert!((0.0..100.0).contains(&drift(week, 0.37, 100.0)));
}
