// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `files::trash`.

use super::*;
use alloc::string::ToString;

const DAY: u64 = 86_400 * NS_PER_SEC;

#[test]
fn info_records_round_trip() {
    let t = (20_369 * 86_400 + 14 * 3_600 + 3 * 60 + 12) * NS_PER_SEC + 999;
    let text = info_text("/home/user/Documents/Notes for Monday.txt", t);
    assert_eq!(
        text,
        "[Trash Info]\nPath=/home/user/Documents/Notes%20for%20Monday.txt\nDeletionDate=2025-10-08T14:03:12\n"
    );
    let info = parse_info(&text).unwrap();
    assert_eq!(info.origin, "/home/user/Documents/Notes for Monday.txt");
    // Records keep whole seconds.
    assert_eq!(info.deleted, t - 999);
}

#[test]
fn paths_are_escaped_as_in_urls() {
    assert_eq!(escape("/home/user/a-b_c.d~e"), "/home/user/a-b_c.d~e");
    assert_eq!(escape("/tmp/100% ü#?.txt"), "/tmp/100%25%20%C3%BC%23%3F.txt");
    assert_eq!(unescape("/tmp/100%25%20%C3%BC%23%3F.txt"), "/tmp/100% ü#?.txt");
    // Lower-case digits, and a % that starts no escape.
    assert_eq!(unescape("/a%c3%bc"), "/aü");
    assert_eq!(unescape("/50%zz/%4"), "/50%zz/%4");
    for p in ["/home/user/x y", "/home/user/日本語 (2).txt", "/tmp/%41"] {
        assert_eq!(unescape(&escape(p)), p);
    }
}

#[test]
fn reading_info_records() {
    let text = "[Desktop Entry]\nPath=/elsewhere\n[Trash Info]\nDeletionDate = 1970-01-02T01:05:00\n \
                Path = /home/user/a%20b \nOther=1\n";
    let info = parse_info(text).unwrap();
    assert_eq!(info.origin, "/home/user/a b");
    assert_eq!(info.deleted, DAY + 3_900 * NS_PER_SEC);
    // A date that cannot be read is unknown; a record without a path is
    // none.
    assert_eq!(parse_info("[Trash Info]\nPath=/a\nDeletionDate=yesterday").unwrap().deleted, 0);
    assert_eq!(parse_info("[Trash Info]\nDeletionDate=2026-10-08T14:03:12"), None);
    assert_eq!(parse_info("Path=/a"), None);
    assert_eq!(parse_info(""), None);
}

#[test]
fn dates() {
    assert_eq!(parse_date("1970-01-01T00:00:00"), Some(0));
    assert_eq!(parse_date("1970-03-01T00:00:00"), Some(59 * DAY));
    assert_eq!(parse_date("2000-02-29T12:00:00.25+02:00"), Some(11_016 * DAY + DAY / 2));
    for days in [0, 58, 59, 365, 10_957, 11_016, 20_369, 24_837, 47_482] {
        let t = days * 86_400 + 45_296;
        let d = DateTime::from_unix(t);
        let text = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", d.year, d.month, d.day, d.hour, d.minute, d.second);
        assert_eq!(parse_date(&text), Some(t * NS_PER_SEC), "{text}");
    }
    for bad in
        ["", "2026-10-08", "2026-10-08 14:03:12", "2026-13-01T00:00:00", "1969-12-31T23:59:59", "+026-10-08T14:03:12"]
    {
        assert_eq!(parse_date(bad), None, "{bad}");
    }
}

#[test]
fn places_in_the_trash() {
    let t = Trash::of("/home/user");
    let files = t.files();
    assert_eq!((t.dir(), files), ("/home/user/.local/share/Trash", "/home/user/.local/share/Trash/files"));
    assert!(t.contains(files));
    assert!(t.contains(&join(files, "a.txt")));
    assert!(!t.contains(t.dir()) && !t.contains("/home/user/.local/share/Trash/info") && !t.contains("/home/user/x"));
    assert_eq!(t.item_name(&join(files, "a.txt")), Some("a.txt"));
    assert_eq!(t.item_name(&format!("{files}/Trips/Beacon.jpg")), Some("Trips"));
    assert_eq!(t.item_name(files), None);
    assert_eq!(t.item_name(&format!("{files}x/a")), None);
    assert_eq!(t.item_name("/home/user/a"), None);
    assert_eq!(t.path("notes (2).txt"), format!("{files}/notes (2).txt"));
    // The program's own is its account's (here, as given no home, the
    // first account's).
    assert_eq!(Trash::mine(), &t);
    assert_eq!(files_of_mine(), files);
}

fn files_of_mine() -> &'static str {
    super::files()
}

#[test]
fn each_home_has_its_own() {
    let alice = Trash::of("/home/alice");
    assert_eq!(alice.files(), "/home/alice/.local/share/Trash/files");
    assert!(!alice.contains("/home/user/.local/share/Trash/files/x"));
    // Its items go back only into its own home.
    assert_eq!(alice.restorable("/home/alice/notes.txt").as_deref(), Some("/home/alice/notes.txt"));
    assert_eq!(alice.restorable("/home/user/notes.txt"), None);
    assert_eq!(alice.restorable("/tmp/x").as_deref(), Some("/tmp/x"));
}

#[test]
fn items_go_back_only_to_the_users_places() {
    let t = Trash::of("/home/user");
    let restorable = |origin: &str| t.restorable(origin);
    assert_eq!(restorable("/home/user/Documents/a.txt").as_deref(), Some("/home/user/Documents/a.txt"));
    assert_eq!(restorable("/tmp/x").as_deref(), Some("/tmp/x"));
    assert_eq!(restorable("/home/user//Music/./b.qoa").as_deref(), Some("/home/user/Music/b.qoa"));
    for bad in [
        // A service's private directory, however the path reaches it.
        "/home/.private/agent/permissions",
        "/home/user/../.private/agent/timers",
        "/home/user/Documents/../../.private/agent",
        // Any `.private` folder, and places outside the user's.
        "/home/user/.private/x",
        "/home/other/x",
        "/system/bin/init",
        "/etc/x",
        "/home/user",
        "/tmp",
        "/home",
        "/",
        // The Trash itself, and paths that are not absolute.
        "/home/user/.local/share/Trash/files/x",
        "home/user/x",
        "",
    ] {
        assert_eq!(restorable(bad), None, "{bad}");
    }
    // A record naming somewhere private names no place to go back to.
    let planted = parse_info("[Trash Info]\nPath=/home/user/%2E%2E/.private/agent/permissions\n").unwrap();
    assert_eq!(restorable(&planted.origin), None);
}

#[test]
fn items_know_their_original_names() {
    let info = Info { origin: "/home/user/notes.txt".to_string(), deleted: 5 };
    let item = Item { name: "notes (2).txt".to_string(), is_dir: false, size: 3, info: Some(info) };
    assert_eq!(item.original_name(), "notes.txt");
    assert_eq!(item.deleted(), 5);
    let stray = Item { name: "x".to_string(), is_dir: true, size: 0, info: None };
    assert_eq!(stray.original_name(), "x");
    assert_eq!(stray.deleted(), 0);
}
