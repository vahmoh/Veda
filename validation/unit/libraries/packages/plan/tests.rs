// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `packages::plan`.

use alloc::string::{String, ToString};
use alloc::vec;

use super::*;
use crate::archive::Entry;
use crate::database::Installed;
use crate::index::Offer;
use crate::manifest::Architecture;
use crate::resolve::{self, Available, Upgrade};
use crate::tests::manifest;

fn offer(label: &str) -> Offer {
    let m = manifest(label);
    Offer {
        file: alloc::format!("{}.vpkg", m.name),
        manifest: m,
        size: 100,
        sha256: Digest::of(label.as_bytes()),
        unpacked: 1000,
    }
}

fn installed(label: &str, size: u64) -> Installed {
    Installed {
        manifest: manifest(label),
        repository: String::from("main"),
        sha256: Digest::default(),
        installed: 0,
        files: vec![Entry { path: String::from("bin/x"), size, sha256: Digest::default() }],
    }
}

#[test]
fn plans_say_what_changes() {
    let mut db = Database::new();
    db.generation = 7;
    db.packages = vec![installed("gone 1.0", 50), installed("hello 1.0", 400), installed("lib 3.0", 300)];
    let offers = [offer("hello 2.0"), offer("lib 2.0"), offer("new 1.0")];
    let world = vec![Requirement::parse("new").unwrap(), Requirement::parse("hello").unwrap()];
    let lib = Requirement::parse("lib (< 3)").unwrap();
    let mut asked = world.clone();
    asked.push(lib);
    let problem = Problem {
        system: &[],
        installed: db.packages.iter().map(|package| resolve::Installed { package, repository: Some(0) }).collect(),
        available: offers.iter().map(|offer| Available { offer, repository: 0 }).collect(),
        world: &asked,
        removing: &[],
        upgrade: Upgrade::Everything,
        architecture: Architecture::Amd64,
    };
    let solution = resolve::resolve(&problem).unwrap();
    let p = plan(&db, &problem, &solution, asked.clone());
    let steps: Vec<String> = p
        .steps
        .iter()
        .map(|s| {
            alloc::format!(
                "{:?} {} {:?} -> {:?}",
                s.action,
                s.name,
                s.from.as_ref().map(Version::to_string),
                s.to.as_ref().map(Version::to_string)
            )
        })
        .collect();
    assert_eq!(
        steps,
        [
            "Remove gone Some(\"1.0\") -> None",
            "Upgrade hello Some(\"1.0\") -> Some(\"2.0\")",
            "Downgrade lib Some(\"3.0\") -> Some(\"2.0\")",
            "Install new None -> Some(\"1.0\")",
        ]
    );
    assert_eq!(p.download, 300);
    assert_eq!(p.growth, -50 + (1000 - 400) + (1000 - 300) + 1000);
    let written: Vec<String> = p.world.iter().map(|w| w.to_string()).collect();
    assert_eq!(written, ["hello", "lib (< 3)", "new"]);
    // The same plan, the same digest; anything changed, another.
    assert_eq!(plan(&db, &problem, &solution, asked.clone()).digest, p.digest);
    db.generation = 8;
    assert_ne!(plan(&db, &problem, &solution, asked.clone()).digest, p.digest);
    db.generation = 7;
    assert_ne!(plan(&db, &problem, &solution, world).digest, p.digest);
    assert!(!p.is_empty());
}
