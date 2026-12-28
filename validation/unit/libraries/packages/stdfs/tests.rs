// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `packages::stdfs`.

use alloc::vec;

use super::*;
use crate::Digest;
use crate::archive::{Builder, Compression};
use crate::database::Database;
use crate::index::Offer;
use crate::name::Name;
use crate::requirement::Requirement;
use crate::tests::manifest;
use crate::transaction::{self, Change, Incoming, Layout, Recovery};

#[test]
fn changes_are_made_on_a_real_file_system() {
    let root = std::env::temp_dir().join(alloc::format!("packages-stdfs-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (live, state) = (root.join("packages"), root.join("private"));
    fs::create_dir_all(&live).unwrap();
    fs::create_dir_all(&state).unwrap();
    let layout = Layout { live: live.display().to_string(), state: state.display().to_string() };
    let mut files = StdFiles { anchor: root.clone() };
    let offer = |m: &str, contents: &[(&str, &[u8])]| {
        let mut b = Builder::new(manifest(m));
        for (path, data) in contents {
            b.add(path, data.to_vec()).unwrap();
        }
        let bytes = b.build(Compression::Deflate).unwrap();
        let offer = Offer {
            manifest: manifest(m),
            file: String::from("x.vpkg"),
            size: bytes.len() as u64,
            sha256: Digest::of(&bytes),
            unpacked: contents.iter().map(|(_, d)| d.len() as u64).sum(),
        };
        (bytes, offer)
    };
    let (one, one_offer) = offer("hello 1.0", &[("bin/hello", b"one"), ("share/hello/x", b"x")]);
    let (two, two_offer) = offer("hello 2.0", &[("bin/hello", b"two"), ("share/hello/x/y", b"y")]);
    let world = vec![Requirement::parse("hello").unwrap()];
    let db = Database::new();
    let (one_path, two_path) =
        (root.join("one.vpkg").display().to_string(), root.join("two.vpkg").display().to_string());
    fs::write(&one_path, &one).unwrap();
    fs::write(&two_path, &two).unwrap();
    let install = |path, offer| Incoming { path, offer, repository: "main" };
    let change = Change { remove: vec![], install: vec![install(&one_path, &one_offer)], world: world.clone(), now: 0 };
    let db = transaction::apply(&mut files, &layout, &db, &change, &mut |_| {}).unwrap();
    assert_eq!(fs::read(live.join("bin/hello")).unwrap(), b"one");
    let change = Change {
        remove: vec![Name::parse("hello").unwrap()],
        install: vec![install(&two_path, &two_offer)],
        world,
        now: 0,
    };
    let db = transaction::apply(&mut files, &layout, &db, &change, &mut |_| {}).unwrap();
    assert_eq!(fs::read(live.join("bin/hello")).unwrap(), b"two");
    assert_eq!(fs::read(live.join("share/hello/x/y")).unwrap(), b"y");
    assert_eq!(transaction::load(&mut files, &layout).unwrap(), db);
    assert_eq!(transaction::verify(&mut files, &layout, &db, None).unwrap(), []);
    assert_eq!(transaction::recover(&mut files, &layout).unwrap(), Recovery::Nothing);
    let left: Vec<String> =
        fs::read_dir(&state).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, ["installed.json"]);
    assert_eq!(files.read(&live.join("bin/hello").display().to_string(), 2).unwrap_err().failure, Failure::Other);
    assert_eq!(files.kind(&root.join("nothing").display().to_string()).unwrap(), None);
    fs::remove_dir_all(&root).unwrap();
}
