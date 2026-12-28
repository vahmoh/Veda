// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `browser::downloads`.

use super::*;

#[test]
fn a_long_name_is_cut_whatever_its_dots() {
    let long = format!("a.{}", "b".repeat(400));
    assert_eq!(file_name(&long, "").len(), MAX_NAME);
    let long = format!("{}.pdf", "é".repeat(300));
    let name = file_name(&long, "");
    assert!(name.len() <= MAX_NAME && name.ends_with(".pdf"));
}

#[test]
fn names_are_safe() {
    assert_eq!(file_name("report.pdf", "https://a/x"), "report.pdf");
    assert_eq!(file_name("", "https://example.com/files/data.csv?x=1"), "data.csv");
    assert_eq!(file_name("", "https://example.com/my%20report%20%E2%82%AC.pdf"), "my report €.pdf");
    assert_eq!(file_name("", "https://example.com/a/..%2F..%2Fetc%2Fpasswd"), "passwd");
    assert_eq!(file_name("", "https://example.com/%2E%2Ehidden%0A"), "hidden_");
    assert_eq!(file_name("../../etc/passwd", ""), "passwd");
    assert_eq!(file_name("..hidden", ""), "hidden");
    assert_eq!(file_name("a\nb\u{7}c.txt", ""), "a_b_c.txt");
    assert_eq!(file_name("", "https://example.com/"), "example.com");
    assert_eq!(file_name("  ", "data:text/plain,hi"), "download");
    let long = format!("{}.tar.gz", "x".repeat(500));
    let got = file_name(&long, "");
    assert!(got.len() <= MAX_NAME && got.ends_with(".tar.gz"));
}

#[test]
fn names_are_new() {
    let taken = ["a.txt", "a (1).txt", "b"];
    let exists = |n: &str| taken.contains(&n);
    assert_eq!(unique("a.txt", exists), "a (2).txt");
    assert_eq!(unique("b", exists), "b (1)");
    assert_eq!(unique("c.tar.gz", exists), "c.tar.gz");
    assert_eq!(size(999), "999 B");
    assert_eq!(size(1500), "1.5 KB");
    assert_eq!(size(25_000_000), "25 MB");
}
