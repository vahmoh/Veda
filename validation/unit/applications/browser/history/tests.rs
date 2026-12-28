// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `browser::history`.

use super::*;

const DAY: u64 = 86_400;

#[test]
fn visits_are_kept_latest_first() {
    let mut h = History::default();
    h.visit("https://a.example/", "A", 100);
    h.visit("https://b.example/", "B", 200);
    h.visit("https://a.example/", "", 300);
    h.visit("about:blank", "", 400);
    h.visit("data:text/plain,x", "", 400);
    let e = h.entries();
    assert_eq!(e.len(), 2);
    assert_eq!((e[0].url.as_str(), e[0].title.as_str(), e[0].visits), ("https://a.example/", "A", 2));
    h.retitle("https://b.example/", "Bee");
    assert_eq!(History::parse(&h.serialize()), h);
    assert!(h.remove("https://b.example/") && !h.remove("https://b.example/"));
    h.clear_since(0);
    assert!(h.entries().is_empty());
}

#[test]
fn a_page_cannot_make_the_file_too_large_to_read_back() {
    let mut h = History::default();
    h.visit("https://a.example/", "A", DAY);
    h.visit("https://huge.example/", "B", 2 * DAY);
    // A page made its title as long as the file may be.
    let title = "x".repeat(17 << 20);
    h.retitle("https://huge.example/", &title);
    let file = h.serialize();
    assert!(file.len() < text::MAX_WRITTEN);
    let again = History::parse(&file);
    assert_eq!(again.entries().len(), 1, "the page's record is not written, the others are");
    assert_eq!(again.entries()[0].url, "https://a.example/");
    // Many long addresses: as many of the latest as fit.
    let mut h = History::default();
    for i in 0..MAX_ENTRIES {
        h.visit(&alloc::format!("https://a.example/{i}/{}", "y".repeat(8000)), "", i as u64);
    }
    let file = h.serialize();
    assert!(file.len() < text::MAX_WRITTEN);
    let again = History::parse(&file);
    assert!(again.entries().len() > 1000);
    assert!(again.entries()[0].url.starts_with(&alloc::format!("https://a.example/{}/", MAX_ENTRIES - 1)));
}

#[test]
fn a_damaged_file_loses_its_bad_lines() {
    let file = "100\t1\thttps://a/\tA\nnonsense\n200\tx\thttps://b/\tB\n300\t2\thttps://c/\tC\n";
    let h = History::parse(file);
    assert_eq!(h.entries().iter().map(|e| e.url.as_str()).collect::<Vec<_>>(), ["https://c/", "https://a/"]);
}

#[test]
fn suggestions_begin_with_what_is_typed() {
    let mut h = History::default();
    let now = 100 * DAY;
    h.visit("https://www.wikipedia.org/", "Wikipedia", now - 50 * DAY);
    h.visit("https://example.com/wiki", "Example", now);
    h.visit("https://news.example/", "Daily Wiki digest", now);
    h.visit("https://www.wikipedia.org/", "Wikipedia", now - 50 * DAY);
    let got: Vec<&str> = h.suggest("wiki", now, 5).iter().map(|e| e.url.as_str()).collect();
    assert_eq!(got, ["https://www.wikipedia.org/", "https://news.example/", "https://example.com/wiki"]);
    assert!(h.suggest("  ", now, 5).is_empty());
    assert_eq!(h.suggest("wiki", now, 1).len(), 1);
}

#[test]
fn the_most_visited_sites() {
    let mut h = History::default();
    for i in 0..5 {
        h.visit(&format!("https://a.example/{i}"), "", 10);
    }
    h.visit("https://b.example/", "", 10);
    let top: Vec<&str> = h.top(10, 4).iter().map(|e| url::host(&e.url).unwrap()).collect();
    assert_eq!(top, ["a.example", "b.example"], "one a site");
    assert_eq!(ago(0, 30), "just now");
    assert_eq!(ago(0, 7200), "2 h ago");
}
