// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `files::path`.

use super::*;
use alloc::vec;

#[test]
fn normalize_collapses_dots_and_slashes() {
    assert_eq!(normalize("/a/b/../c/./d"), "/a/c/d");
    assert_eq!(normalize("//a///b//"), "/a/b");
    assert_eq!(normalize("/a/b/"), "/a/b");
    assert_eq!(normalize("/"), "/");
    assert_eq!(normalize(""), "/");
    // Never above the root.
    assert_eq!(normalize("/../.."), "/");
    assert_eq!(normalize("/a/../../b"), "/b");
    assert_eq!(normalize("/a/.."), "/");
}

#[test]
fn resolve_handles_relative_absolute_and_home() {
    assert_eq!(resolve("/home/user", "Documents"), "/home/user/Documents");
    assert_eq!(resolve("/home/user/Documents", ".."), "/home/user");
    assert_eq!(resolve("/home/user", "../../.."), "/");
    assert_eq!(resolve("/tmp", "/system/bin/"), "/system/bin");
    assert_eq!(resolve("/tmp", "~"), home());
    assert_eq!(resolve("/tmp", "~/Music/../Pictures"), "/home/user/Pictures");
    assert_eq!(resolve("/", "a"), "/a");
    assert_eq!(resolve("/a", "."), "/a");
    // `~` only means home at the start of a path.
    assert_eq!(resolve("/tmp", "a~b"), "/tmp/a~b");
}

#[test]
fn joining_and_splitting() {
    assert_eq!(join("/a", "b"), "/a/b");
    assert_eq!(join("/", "b"), "/b");
    assert_eq!(join("/a/", "b"), "/a/b");
    assert_eq!(parent("/a/b/c.txt"), "/a/b");
    assert_eq!(parent("/a"), "/");
    assert_eq!(parent("/"), "/");
    assert_eq!(parent("/a/b/"), "/a");
    assert_eq!(parent("name"), "/");
    assert_eq!(file_name("/a/b.txt"), "b.txt");
    assert_eq!(file_name("/a/b/"), "b");
    assert_eq!(file_name("/"), "");
    assert_eq!(file_name("c"), "c");
    assert_eq!(file_stem("/x/Song.Final.qoa"), "Song.Final");
    assert_eq!(file_stem("/x/.profile"), ".profile");
    assert_eq!(file_stem("/x/README"), "README");
}

#[test]
fn extensions() {
    assert_eq!(extension("Photo.JPG"), "jpg");
    assert_eq!(extension("/a/b.tar.gz"), "gz");
    assert_eq!(extension(".bashrc"), "");
    assert_eq!(extension("Makefile"), "");
    assert_eq!(extension("/a.dir/file"), "");
    assert_eq!(extension("trailing."), "");
}

#[test]
fn display_and_containment() {
    assert_eq!(display_path(home()), "~");
    assert_eq!(display_path("/home/user/Music"), "~/Music");
    assert_eq!(display_path("/home/username"), "/home/username");
    assert_eq!(display_path("/system"), "/system");
    assert!(is_within("/a/b", "/a"));
    assert!(is_within("/a", "/a"));
    assert!(!is_within("/ab", "/a"));
    assert!(is_within("/anything", "/"));
    assert!(is_read_only("/system"));
    assert!(is_read_only("/system/bin/init"));
    assert!(!is_read_only("/systemd"));
    assert!(!is_read_only("/home/user"));
}

#[test]
fn globbing() {
    assert!(glob_match("*.txt", "notes.txt"));
    assert!(!glob_match("*.txt", "notes.txt.bak"));
    assert!(glob_match("a?c", "abc"));
    assert!(!glob_match("a?c", "ac"));
    assert!(glob_match("*", ""));
    assert!(glob_match("**a*", "banana"));
    assert!(glob_match("b*n*a", "banana"));
    assert!(!glob_match("b*x", "banana"));
    assert!(glob_match("", ""));
    assert!(!glob_match("", "a"));
    assert!(glob_match("fïlé?", "fïléé"));
    assert!(has_wildcards("*.rs") && has_wildcards("a?") && !has_wildcards("plain"));
}

#[test]
fn unique_names_count_up_before_the_extension() {
    let taken = ["a.txt", "a (2).txt", "New folder", ".bashrc"];
    let is_taken = |n: &str| taken.contains(&n);
    assert_eq!(unique_name("b.txt", is_taken), "b.txt");
    assert_eq!(unique_name("a.txt", is_taken), "a (3).txt");
    assert_eq!(unique_name("New folder", is_taken), "New folder (2)");
    assert_eq!(unique_name(".bashrc", is_taken), ".bashrc (2)");
}

#[test]
fn places_are_in_the_home_folder() {
    // A program given no home has the first account's.
    assert_eq!(home(), FIRST_HOME);
    let places = places();
    assert_eq!(places[0].path, home());
    assert_eq!(places.len(), 1 + FOLDERS.len());
    for place in &places[1..] {
        assert_eq!(parent(&place.path), home(), "{place:?}");
        assert_eq!(file_name(&place.path), place.name);
        assert_eq!(normalize(&place.path), place.path);
    }
    assert_eq!((desktop(), pictures()), ("/home/user/Desktop".to_string(), "/home/user/Pictures".to_string()));
}

#[test]
fn natural_order() {
    let mut names = vec!["file10", "File2", "file1", "file02b", "a", "B", "file2a"];
    names.sort_by(|a, b| natural_cmp(a, b));
    assert_eq!(names, ["a", "B", "file1", "File2", "file2a", "file02b", "file10"]);
    // Equal by value and case: the bytes decide, so the order is total.
    assert_eq!(natural_cmp("x007", "x7"), "x007".cmp("x7"));
    assert_eq!(natural_cmp("abc", "ABC"), "abc".cmp("ABC"));
    // Digit runs of any length.
    assert_eq!(natural_cmp("img99999999999999999999", "img100000000000000000000"), Ordering::Less);
    // Case folding beyond ASCII.
    assert_eq!(natural_cmp("Ébc", "ébd"), Ordering::Less);
    assert_eq!(natural_cmp("", "a"), Ordering::Less);
    assert_eq!(natural_cmp("a", ""), Ordering::Greater);
}
