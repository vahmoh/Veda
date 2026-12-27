// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `browser::search`.

use super::*;

#[test]
fn results_of_words() {
    assert_eq!(engine("duckduckgo").results(" veda os "), "https://duckduckgo.com/?q=veda+os");
    assert_eq!(engine("nonsense").id, "duckduckgo");
    assert_eq!(engine("wikipedia").results("C++"), "https://en.wikipedia.org/w/index.php?search=C%2B%2B");
    // Ids are unique.
    for (i, e) in ENGINES.iter().enumerate() {
        assert!(ENGINES[i + 1..].iter().all(|o| o.id != e.id));
        assert!(e.template.starts_with("https://") && e.template.contains("{}"));
    }
}
