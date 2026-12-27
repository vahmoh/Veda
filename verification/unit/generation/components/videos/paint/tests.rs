// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videogen::paint`.

use super::*;

#[test]
fn paths_composite_with_their_coverage() {
    let mut c = Canvas::new(20, 10);
    let mut r = Rasterizer::new();
    let mut p = Path::new();
    p.rect(2.0, 2.0, 10.0, 5.5);
    c.fill_path(&mut r, &p, &Transform::IDENTITY, Blend::Over, |_, _| ([1.0, 0.5, 0.0], 1.0));
    assert_eq!(c.px[3 * 20 + 5], [1.0, 0.5, 0.0]);
    assert_eq!(c.px[3 * 20 + 15], [0.0; 3]);
    // The bottom row is half covered.
    let half = c.px[7 * 20 + 5][0];
    assert!((half - 0.5).abs() < 0.02, "{half}");
    c.fill_path(&mut r, &p, &Transform::translate(1.0, 0.0), Blend::Add, |_, _| ([0.0, 0.0, 1.0], 0.25));
    assert_eq!(c.px[3 * 20 + 5], [1.0, 0.5, 0.25]);
}

#[test]
fn text_has_ink_and_width() {
    let font = Font::from_bytes(crate::INTER_SEMIBOLD).unwrap();
    let (path, width) = text_path(&font, 100.0, "10", 0.0, 100.0);
    let b = path.bounds().unwrap();
    assert!(width > 80.0 && width < 160.0, "{width}");
    // Digits stand on the baseline and are about 70% of the size tall.
    assert!((b.y1 - 100.0).abs() < 2.0 && b.y0 > 20.0 && b.y0 < 35.0, "{b:?}");
    let centred = text_at(&font, 100.0, "10", 50.0, 100.0, 0.5).bounds().unwrap();
    assert!(((centred.x0 + centred.x1) / 2.0 - 50.0).abs() < 8.0, "{centred:?}");
}

#[test]
fn noise_is_smooth_and_bounded() {
    let mut last = noise1(0.0, 3);
    for i in 1..1000 {
        let v = fbm1(i as f32 * 0.01, 4, 3);
        assert!((-1.0..=1.0).contains(&v));
        let n = noise1(i as f32 * 0.01, 3);
        assert!((n - last).abs() < 0.05, "smooth");
        last = n;
    }
    assert_eq!(gradient(&[(0.0, [0.0; 3]), (1.0, [1.0; 3])], 0.5), [0.5; 3]);
}
