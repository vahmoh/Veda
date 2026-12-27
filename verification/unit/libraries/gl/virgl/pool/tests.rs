// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gl::virgl::pool`.

use super::*;

impl Pool {
    /// How many buffers it keeps.
    pub fn len(&self) -> usize {
        self.kept.len()
    }
}

#[test]
fn sizes_round_up_by_a_quarter_at_most() {
    assert_eq!(Pool::capacity(1), 64);
    assert_eq!(Pool::capacity(1000), 1024);
    assert_eq!(Pool::capacity(1025), 1280);
    assert_eq!(Pool::capacity(5000), 5120);
    for size in [3u32, 77, 4096, 4097, 100_000, LARGEST] {
        let c = Pool::capacity(size);
        assert!(c >= size && c - size < (size / 4).max(64), "{size}: {c}");
    }
    assert_eq!(Pool::capacity(LARGEST + 1), LARGEST + 1);
}

#[test]
fn buffers_are_reused_once_their_fence_has_signaled() {
    let mut p = Pool::default();
    assert!(p.keep(1, 1024).is_empty());
    // No fence yet: not to be reused.
    assert_eq!(p.take(1000, |_| true), None);
    assert!(p.unfenced());
    p.fenced(5);
    assert!(!p.unfenced());
    assert_eq!(p.take(1000, |f| f < 5), None);
    // Too small, or more than twice as large: not taken.
    assert_eq!(p.take(1025, |_| true), None);
    assert_eq!(p.take(511, |_| true), None);
    assert_eq!(p.take(1000, |f| f <= 5), Some((1, 1024)));
    assert_eq!(p.len(), 0);
}

#[test]
fn the_oldest_go_to_make_room() {
    let mut p = Pool::default();
    for id in 0..KEPT as u32 {
        assert!(p.keep(id, 64).is_empty());
    }
    assert_eq!(p.keep(1000, 64), [0]);
    assert_eq!(p.len(), KEPT);
    // Too large to keep at all.
    assert_eq!(p.keep(2000, LARGEST + 64), [2000]);
    // Room by bytes: eight of the largest fill it, a ninth pushes out
    // the oldest.
    let mut p = Pool::default();
    for id in 0..8 {
        assert!(p.keep(id, LARGEST).is_empty());
    }
    assert_eq!(p.keep(8, LARGEST), [0]);
    assert_eq!(p.keep(9, 64), [1]);
    // All of them, and then there is room for as many again.
    assert_eq!(p.empty(), [2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(p.len(), 0);
    for id in 0..8 {
        assert!(p.keep(id, LARGEST).is_empty());
    }
}
