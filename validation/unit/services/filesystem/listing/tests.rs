// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::listing`.

use super::*;
use alloc::string::String;
use std::format;

fn entries(names: &[&str]) -> Vec<DirEntry> {
    names.iter().map(|name| DirEntry { name: (*name).into(), inode: 2, ..DirEntry::default() }).collect()
}

#[test]
fn listings_come_in_pages() {
    let names: Vec<String> = (0..2000).map(|i| format!("{i:04}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let (mut all, mut pages) = (Vec::new(), 0);
    loop {
        let page = page(entries(&names[all.len()..]).into_iter(), 0);
        let bytes: usize = page.entries.iter().map(DirEntry::encoded_len).sum();
        assert!(bytes <= DIR_PAGE_BYTES && !page.entries.is_empty());
        all.extend(page.entries.into_iter().map(|entry| entry.name));
        pages += 1;
        if !page.more {
            break;
        }
    }
    assert!(pages > 1);
    assert_eq!(all, names);
    let few = |count, max| {
        let page = page(entries(&names[..count]).into_iter(), max);
        (page.entries.len(), page.more)
    };
    assert_eq!([few(5, 3), few(3, 3), few(2, 3), few(0, 3)], [(3, true), (3, false), (2, false), (0, false)]);
}

#[test]
fn a_page_holds_at_least_one_entry() {
    let huge = "x".repeat(DIR_PAGE_BYTES);
    let page = page(entries(&[&huge, "y"]).into_iter(), 0);
    assert_eq!((page.entries.len(), page.more), (1, true));
}

#[test]
fn listings_merge_in_name_order() {
    let merged = |a: &[&str], b: &[&str]| -> Vec<String> {
        merge(entries(a).into_iter(), entries(b).into_iter()).map(|entry| entry.name).collect()
    };
    assert_eq!(merged(&["a", "home", "tmp"], &["dev", "system", "z"]), ["a", "dev", "home", "system", "tmp", "z"]);
    assert_eq!((merged(&[], &["dev"]).len(), merged(&["a"], &[]).len()), (1, 1));
}
