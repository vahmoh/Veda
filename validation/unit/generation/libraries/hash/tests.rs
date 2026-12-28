// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gencommon::hash`.

use super::*;

#[test]
fn hashes_are_the_same_everywhere_and_spread() {
    // The pictures depend on these values staying what they are.
    assert_eq!(hash(0, 0, 0), 0);
    assert_eq!(hash(1, 2, 3), hash(1, 2, 3));
    let values: Vec<f32> = (0..1000).map(|i| hash01(i, -i, 7)).collect();
    assert!(values.iter().all(|v| (0.0..1.0).contains(v)));
    let mean = values.iter().sum::<f32>() / values.len() as f32;
    assert!((mean - 0.5).abs() < 0.05, "{mean}");
}
