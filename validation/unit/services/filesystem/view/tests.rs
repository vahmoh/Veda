// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::view`.

use super::*;
use crate::paths;

/// A view of `places` written as paths, `+` before the ones that may
/// be changed.
fn view(places: &[&str]) -> View {
    View::new(places.iter().map(|p| {
        let (path, write) = match p.strip_prefix('+') {
            Some(path) => (path, true),
            None => (*p, false),
        };
        (paths::components(path).unwrap(), write)
    }))
}

fn reach(v: &View, path: &str) -> Reach {
    v.reach(&paths::components(path).unwrap())
}

/// Whether a listing of a directory shows the view this name.
fn shows(v: &View, dir: &[&str], name: &str) -> bool {
    let shows = v.reach(&[dir, &[name]].concat()) != Reach::None;
    if v.reach(dir) == Reach::Through {
        assert_eq!(v.leading_on(dir).contains(name), shows, "{dir:?}, {name}");
    }
    shows
}

/// What a page's process reaches (the browser's web processes).
fn page() -> View {
    view(&["/system", "/tmp/fontconfig", "/dev", "+/dev/null"])
}

#[test]
fn shared_memory_is_reached_by_its_own_places() {
    // The devices to read, or everything, do not reach the memory of
    // others.
    let v = page();
    assert_eq!(reach(&v, "/dev/shm"), Reach::None);
    assert_eq!(reach(&v, "/dev/shm/psm_1234"), Reach::None);
    assert!(!shows(&v, &["dev"], "shm") && shows(&v, &["dev"], "zero"));
    assert_eq!(reach(&view(&["+/"]), "/dev/shm/psm_1234"), Reach::None);
    assert_eq!(reach(&view(&["+/"]), "/dev/null"), Reach::Write);
    // A place inside it does.
    let v = view(&["/dev", "+/dev/shm/mine"]);
    assert_eq!(reach(&v, "/dev/shm/mine"), Reach::Write);
    assert_eq!(reach(&v, "/dev/shm"), Reach::Through);
    assert_eq!(reach(&v, "/dev/shm/other"), Reach::None);
    assert_eq!(reach(&v, "/dev/zero"), Reach::Read);
    assert_eq!(reach(&view(&["/dev/shm"]), "/dev/shm/other"), Reach::Read);
    // `/dev/shmem` is no part of it.
    assert_eq!(reach(&page(), "/dev/shmem"), Reach::Read);
}

#[test]
fn places_and_what_is_inside_them() {
    let v = page();
    assert_eq!(reach(&v, "/system"), Reach::Read);
    assert_eq!(reach(&v, "/system/fonts/Inter.ttf"), Reach::Read);
    assert_eq!(reach(&v, "/tmp/fontconfig/cache-1"), Reach::Read);
    // The innermost place says how.
    assert_eq!(reach(&v, "/dev/null"), Reach::Write);
    assert_eq!(reach(&v, "/dev/urandom"), Reach::Read);
    assert_eq!(reach(&v, "/dev"), Reach::Read);
}

#[test]
fn the_way_to_places_and_nothing_else() {
    let v = page();
    assert_eq!(reach(&v, "/"), Reach::Through);
    assert_eq!(reach(&v, "/tmp"), Reach::Through);
    for outside in ["/home", "/home/user", "/home/user/Documents/notes.txt", "/tmp/other", "/tmp/fontconfigs", "/x"] {
        assert_eq!(reach(&v, outside), Reach::None, "{outside}");
    }
    // Listings show what leads on to places, and inside them all.
    assert!(shows(&v, &[], "system") && shows(&v, &[], "tmp") && shows(&v, &[], "dev"));
    assert!(!shows(&v, &[], "home") && !shows(&v, &["tmp"], "other"));
    assert!(shows(&v, &["tmp"], "fontconfig") && shows(&v, &["system", "fonts"], "Inter.ttf"));
    // A path that climbs out of a place is where it ends up.
    assert_eq!(reach(&v, "/system/../home/user"), Reach::None);
    assert_eq!(reach(&v, "/tmp/fontconfig/../../system/x"), Reach::Read);
}

#[test]
fn a_view_of_nothing_and_of_everything() {
    let nothing = view(&[]);
    assert_eq!(reach(&nothing, "/"), Reach::None);
    assert_eq!(reach(&nothing, "/system"), Reach::None);
    let everything = view(&["+/"]);
    assert_eq!(reach(&everything, "/"), Reach::Write);
    assert_eq!(reach(&everything, "/home/user/x"), Reach::Write);
    let read = view(&["/"]);
    assert_eq!(reach(&read, "/home/user/x"), Reach::Read);
}

#[test]
fn a_read_only_place_inside_a_writable_one() {
    let v = view(&["+/tmp", "/tmp/fontconfig"]);
    assert_eq!(reach(&v, "/tmp/x"), Reach::Write);
    assert_eq!(reach(&v, "/tmp/fontconfig/cache"), Reach::Read);
    assert_eq!(reach(&v, "/"), Reach::Through);
}

#[test]
fn confining_again_only_narrows() {
    let v = page();
    // Less of it, or the same, or less wholly.
    for narrower in [
        &[][..],
        &["/system"],
        &["/system/fonts", "/dev/null"],
        &["/dev"],
        &["/system", "/tmp/fontconfig", "/dev", "+/dev/null"],
    ] {
        assert!(v.admits(&view(narrower)), "{narrower:?}");
    }
    // More, or more wholly.
    for wider in [&["/home"][..], &["+/system"], &["+/dev"], &["/"], &["/tmp"], &["/system", "/home/user"]] {
        assert!(!v.admits(&view(wider)), "{wider:?}");
    }
    // A writable place that would take back what an inner place of the
    // view only reads.
    let tmp = view(&["+/tmp", "/tmp/fontconfig"]);
    assert!(!tmp.admits(&view(&["+/tmp"])));
    assert!(tmp.admits(&view(&["+/tmp/a", "/tmp/fontconfig/x"])));
    assert!(!tmp.admits(&view(&["+/tmp/fontconfig/x"])));
    // Every view admits itself.
    assert!(tmp.admits(&tmp) && v.admits(&v));
}

/// Paths around the places of the views below.
const AROUND: [&str; 14] = [
    "/",
    "/home",
    "/home/user",
    "/home/user/Documents",
    "/home/user/Documents/page.html",
    "/home/user/Documents/Pictures/a.png",
    "/home/user/Documents2",
    "/home/user/Pictures/a.png",
    "/home/user/.cache",
    "/home/user/.cache/browser/x",
    "/home/user/.cache/other",
    "/tmp/browser/x",
    "/system/fonts",
    "/dev/null",
];

/// The browser's network process, as it confines itself.
fn network() -> View {
    view(&["/system", "/dev", "+/dev/null", "+/home/user/.cache/browser", "+/tmp/browser"])
}

#[test]
fn a_borrowed_place_is_read() {
    let mut v = network();
    let places = v.len();
    assert!(v.borrow(&paths::components("/home/user/Documents").unwrap(), None, 1));
    assert_eq!((v.len(), v.borrowed()), (places + 1, 1));
    assert_eq!(reach(&v, "/home/user/Documents"), Reach::Read);
    assert_eq!(reach(&v, "/home/user/Documents/Pictures/a.png"), Reach::Read);
    // Nothing beside it.
    assert_eq!(reach(&v, "/home/user/Documents2"), Reach::None);
    assert_eq!(reach(&v, "/home/user/Pictures/a.png"), Reach::None);
    assert_eq!(reach(&v, "/home/user"), Reach::Through);
    assert!(shows(&v, &["home", "user"], "Documents") && !shows(&v, &["home", "user"], "Pictures"));
    // A file alone.
    assert!(v.borrow(&paths::components("/home/user/page.html").unwrap(), None, 2));
    assert_eq!(reach(&v, "/home/user/page.html"), Reach::Read);
    assert_eq!(reach(&v, "/home/user/page.htm"), Reach::None);
}

#[test]
fn what_the_views_own_places_reach_is_not_borrowed() {
    let mut v = network();
    for path in
        ["/system/share", "/home/user/.cache/browser", "/home/user/.cache/browser/x", "/dev/null", "/tmp/browser"]
    {
        let comps = paths::components(path).unwrap();
        assert!(!v.would_borrow(&comps) && !v.borrow(&comps, None, 1), "{path}");
    }
    assert_eq!(v, network());
    // Nor taken back: it is the view's for good.
    assert!(!v.take_back(1));
    assert_eq!(reach(&v, "/home/user/.cache/browser/x"), Reach::Write);
}

#[test]
fn each_loan_adds_a_place_of_its_own() {
    // One inside a borrowed place, and the same place again, are
    // borrowed too, each loan's own.
    let mut v = network();
    let documents = paths::components("/home/user/Documents").unwrap();
    let pictures = paths::components("/home/user/Documents/Pictures").unwrap();
    assert!(v.borrow(&documents, None, 1) && v.would_borrow(&pictures) && v.borrow(&pictures, None, 2));
    assert!(v.borrow(&documents, None, 3));
    assert_eq!(v.borrowed(), 3);
    // Each takes back its own, and what another lent stays.
    assert!(v.take_back(1));
    assert_eq!(reach(&v, "/home/user/Documents/page.html"), Reach::Read);
    assert!(v.take_back(3));
    assert_eq!(reach(&v, "/home/user/Documents/page.html"), Reach::None);
    assert_eq!(reach(&v, "/home/user/Documents"), Reach::Through);
    assert_eq!(reach(&v, "/home/user/Documents/Pictures/a.png"), Reach::Read);
    assert!(v.take_back(2));
    assert_eq!(v, network());
}

#[test]
fn a_borrowed_place_is_taken_back() {
    let mut v = network();
    assert!(v.borrow(&paths::components("/home/user/Documents").unwrap(), None, 7));
    assert!(v.borrow(&paths::components("/home/user/page.html").unwrap(), None, 8));
    // Another loan's number takes back nothing.
    assert!(!v.take_back(9));
    assert!(v.take_back(7));
    assert_eq!(reach(&v, "/home/user/Documents/Pictures/a.png"), Reach::None);
    assert!(!shows(&v, &["home", "user"], "Documents"));
    // The other stays; and once taken back, a place is gone.
    assert_eq!(reach(&v, "/home/user/page.html"), Reach::Read);
    assert!(!v.take_back(7));
    assert!(v.take_back(8));
    assert_eq!(v, network());
    assert_eq!(reach(&v, "/home/user/page.html"), Reach::None);
}

#[test]
fn borrowing_reaches_nothing_less_and_taking_back_nothing_more() {
    // Around each place the view has, borrowed places holding it,
    // inside it, or beside it: nothing is reached less wholly after
    // each is borrowed, nor more wholly after each is taken back, in
    // either order; at last the view is as it was.
    let places = ["/home/user/.cache", "/home/user/Documents", "/home", "/tmp", "/home/user/.cache/other"];
    for (i, first) in places.iter().enumerate() {
        for second in places {
            let mut v = network();
            let mut steps = Vec::from([v.clone()]);
            assert!(v.borrow(&paths::components(first).unwrap(), None, 1), "{first}");
            steps.push(v.clone());
            assert!(v.borrow(&paths::components(second).unwrap(), None, 2), "{second}");
            steps.push(v.clone());
            assert!(v.take_back(if i % 2 == 0 { 1 } else { 2 }));
            steps.push(v.clone());
            assert!(v.take_back(if i % 2 == 0 { 2 } else { 1 }));
            steps.push(v.clone());
            for path in AROUND {
                let reaches: Vec<Reach> = steps.iter().map(|s| reach(s, path)).collect();
                let grew = reaches[0] <= reaches[1] && reaches[1] <= reaches[2];
                let shrank = reaches[2] >= reaches[3] && reaches[3] >= reaches[4];
                assert!(grew && shrank, "{first}, {second}: {path}: {reaches:?}");
            }
            // What the view could change it still changes.
            for s in &steps {
                assert_eq!(reach(s, "/home/user/.cache/browser/x"), Reach::Write, "{first}, {second}");
                assert_eq!(reach(s, "/dev/null"), Reach::Write, "{first}, {second}");
            }
            assert_eq!(v, network(), "{first}, {second}");
        }
    }
}

#[test]
fn confining_again_keeps_what_was_borrowed() {
    let mut v = network();
    assert!(v.borrow(&paths::components("/home/user/Documents").unwrap(), None, 1));
    // Narrower than its own places: what it borrowed stays, borrowed.
    assert!(v.confine(view(&["/system", "/dev", "+/home/user/.cache/browser"])));
    assert_eq!(reach(&v, "/home/user/Documents/page.html"), Reach::Read);
    assert_eq!(reach(&v, "/tmp/browser/x"), Reach::None);
    assert_eq!(reach(&v, "/dev/null"), Reach::Read);
    assert_eq!(v.borrowed(), 1);
    // A borrowed place named is not made its own: such a view is wider
    // than its own places, and refused, as is one that reaches into it.
    for wider in [&["/system", "/home/user/Documents"][..], &["/home/user/Documents/Pictures"], &["/home/user"]] {
        let before = v.clone();
        assert!(!v.confine(view(wider)), "{wider:?}");
        assert_eq!(v, before, "{wider:?}");
    }
    // And taken back, it is gone, the view as it was confined.
    assert!(v.take_back(1));
    assert_eq!(v, view(&["/system", "/dev", "+/home/user/.cache/browser"]));
}

/// A place that links lead on from comes with where they lead, counts
/// once, and goes with it.
#[test]
fn links_lead_to_places_of_their_own() {
    let comps = |path| paths::components(path).unwrap();
    let mut v = view(&["+/home/user/link"]);
    v.lead(&comps("/home/user/files"), true);
    assert_eq!((v.len(), v.borrowed()), (1, 0));
    assert_eq!(reach(&v, "/home/user/files/a"), Reach::Write);
    assert!(v.borrow(&comps("/home/user/page"), Some(&comps("/tmp/page")), 1));
    assert_eq!((v.len(), v.borrowed()), (2, 1));
    assert_eq!((reach(&v, "/home/user/page"), reach(&v, "/tmp/page/a")), (Reach::Read, Reach::Read));
    // One that the view reaches already may lead where it does not.
    assert!(v.borrow(&comps("/home/user/files/out"), Some(&comps("/tmp/out")), 2));
    assert_eq!((v.len(), reach(&v, "/tmp/out")), (2, Reach::Read));
    assert!(!v.borrow(&comps("/home/user/files/a"), Some(&comps("/home/user/files/b")), 3));
    assert!(v.take_back(1) && v.take_back(2) && !v.take_back(3));
    assert_eq!((reach(&v, "/home/user/page"), reach(&v, "/tmp/page")), (Reach::None, Reach::None));
    assert_eq!((v.len(), reach(&v, "/tmp/out"), reach(&v, "/home/user/files")), (1, Reach::None, Reach::Write));
    // Confined again, it is not led where it could not go.
    let mut narrower = view(&["/home/user/link/x"]);
    narrower.lead(&comps("/home/user/files/x"), false);
    assert!(v.confine(narrower));
    let mut wider = view(&["/home/user/link/x"]);
    wider.lead(&comps("/home/alice"), false);
    assert!(!v.confine(wider));
}
