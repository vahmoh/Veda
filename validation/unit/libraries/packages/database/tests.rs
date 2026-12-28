// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `packages::database`.

use alloc::vec;

use super::*;
use crate::tests::manifest;

fn installed(label: &str, files: &[&str]) -> Installed {
    Installed {
        manifest: manifest(label),
        repository: String::from("main"),
        sha256: Digest::of(label.as_bytes()),
        installed: 1_700_000_000,
        files: files.iter().map(|p| Entry { path: p.to_string(), size: 3, sha256: Digest::of(p.as_bytes()) }).collect(),
    }
}

fn database() -> Database {
    Database {
        format: FORMAT,
        generation: 4,
        world: vec![Requirement::parse("hello").unwrap()],
        packages: vec![installed("hello 1.0", &["bin/hello", "share/hello/a"]), installed("libgreet 2.0", &["lib/g"])],
    }
}

#[test]
fn the_database_reads_back_as_written() {
    let db = database();
    let back = Database::parse(&db.to_bytes()).unwrap();
    assert_eq!(back, db);
    assert_eq!(back.get("libgreet").unwrap().manifest.label(), "libgreet 2.0");
    assert!(back.get("nothing").is_none());
    assert_eq!(back.owner("share/hello/a").unwrap().manifest.name.as_str(), "hello");
    assert!(back.owner("share/hello").is_none());
    assert_eq!(back.owners().len(), 3);
    assert!(back.wanted("hello").is_some() && back.wanted("libgreet").is_none());
    assert_eq!(back.get("hello").unwrap().size(), 6);
    assert_eq!(Database::parse(&Database::new().to_bytes()).unwrap().generation, 0);
}

#[test]
fn a_damaged_database_is_refused() {
    let mut twice = database();
    twice.packages[1].files[0].path = String::from("bin/hello");
    let mut unordered = database();
    unordered.packages.swap(0, 1);
    let mut bad_path = database();
    bad_path.packages[0].files[0].path = String::from("../etc/x");
    let mut world = database();
    world.world.push(Requirement::parse("hello (< 2)").unwrap());
    let mut newer = database();
    newer.format = 2;
    for (db, why) in [
        (twice, "belongs to both"),
        (unordered, "out of order"),
        (bad_path, "../etc/x"),
        (world, "out of order, or twice"),
        (newer, "format 2"),
    ] {
        let e = Database::parse(&db.to_bytes()).unwrap_err();
        assert!(e.to_string().contains(why), "{why}: {e}");
    }
    assert!(Database::parse(b"{}").is_err());
}

#[test]
fn the_world_keeps_one_requirement_a_name() {
    let world = ["zed", "hello", "hello (< 2)"].iter().map(|r| Requirement::parse(r).unwrap()).collect();
    let tidy: Vec<String> = Database::tidy_world(world).iter().map(|r| r.to_string()).collect();
    assert_eq!(tidy, ["hello (< 2)", "zed"]);
}
