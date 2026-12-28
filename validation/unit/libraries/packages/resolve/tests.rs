// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `packages::resolve`.

use alloc::vec;

use super::*;
use crate::Digest;
use crate::tests::{With, manifest};

/// A repository's offers.
fn offers(labels: &[Manifest]) -> Vec<Offer> {
    labels
        .iter()
        .map(|m| Offer {
            manifest: m.clone(),
            file: alloc::format!("{}-{}.vpkg", m.name, m.version),
            size: 10,
            sha256: Digest::of(m.label().as_bytes()),
            unpacked: 20,
        })
        .collect()
}

fn installed(m: Manifest, repository: &str) -> database::Installed {
    database::Installed {
        manifest: m,
        repository: repository.to_string(),
        sha256: Digest::default(),
        installed: 0,
        files: Vec::new(),
    }
}

fn reqs(texts: &[&str]) -> Vec<Requirement> {
    texts.iter().map(|t| Requirement::parse(t).unwrap()).collect()
}

fn names(texts: &[&str]) -> Vec<Name> {
    texts.iter().map(|t| Name::parse(t).unwrap()).collect()
}

/// A world to resolve against repositories (each a list of offers) and
/// what is installed (each from a repository by its place, or none).
struct Case {
    repositories: Vec<Vec<Offer>>,
    installed: Vec<(database::Installed, Option<usize>)>,
    system: Vec<Provision>,
}

impl Case {
    fn new(repositories: Vec<Vec<Offer>>) -> Case {
        Case { repositories, installed: Vec::new(), system: vec![Provision::parse("veda (= 0.1.0)").unwrap()] }
    }

    fn with_installed(mut self, m: Manifest, from: Option<usize>) -> Case {
        self.installed.push((installed(m, "main"), from));
        self
    }

    fn problem<'a>(&'a self, world: &'a [Requirement], removing: &'a [Name], upgrade: Upgrade<'a>) -> Problem<'a> {
        let available = self
            .repositories
            .iter()
            .enumerate()
            .flat_map(|(repository, list)| list.iter().map(move |offer| Available { offer, repository }))
            .collect();
        let installed =
            self.installed.iter().map(|(package, repository)| Installed { package, repository: *repository }).collect();
        Problem {
            system: &self.system,
            installed,
            available,
            world,
            removing,
            upgrade,
            architecture: Architecture::Amd64,
        }
    }

    /// The solution, as labels with where each came from: `hello 1.0
    /// (installed)` or `hello 2.0 (1)`, the repository's place.
    fn solve(&self, world: &[&str], removing: &[&str], upgrade: Upgrade) -> Result<Vec<String>, Error> {
        let (world, removing) = (reqs(world), names(removing));
        let problem = self.problem(&world, &removing, upgrade);
        let solution = resolve(&problem)?;
        Ok(solution
            .chosen
            .values()
            .map(|c| match *c {
                Choice::Installed(i) => {
                    alloc::format!("{} (installed)", problem.installed[i].package.manifest.label())
                }
                Choice::Available(j) => {
                    let a = problem.available[j];
                    alloc::format!("{} ({})", a.offer.manifest.label(), a.repository)
                }
            })
            .collect())
    }
}

#[test]
fn the_newest_versions_and_their_dependencies_are_chosen() {
    let case = Case::new(vec![offers(&[
        manifest("hello 1.0"),
        manifest("hello 2.0").depends("libgreet (>= 2)").depends("veda (>= 0.1)"),
        manifest("libgreet 1.5"),
        manifest("libgreet 2.1"),
        manifest("libgreet 3.0~rc1"),
        manifest("unrelated 1.0"),
    ])]);
    assert_eq!(case.solve(&["hello"], &[], Upgrade::Nothing).unwrap(), ["hello 2.0 (0)", "libgreet 3.0~rc1 (0)"]);
    assert_eq!(
        case.solve(&["hello", "libgreet (< 3~)"], &[], Upgrade::Nothing).unwrap(),
        ["hello 2.0 (0)", "libgreet 2.1 (0)"]
    );
    // Going back: the newest hello needs a libgreet that cannot be had,
    // so the one before is chosen.
    assert_eq!(
        case.solve(&["hello", "libgreet (< 2)"], &[], Upgrade::Nothing).unwrap(),
        ["hello 1.0 (0)", "libgreet 1.5 (0)"]
    );
    assert_eq!(case.solve(&[], &[], Upgrade::Nothing).unwrap(), Vec::<String>::new());
}

#[test]
fn installed_versions_stay_until_upgraded() {
    let case =
        Case::new(vec![offers(&[manifest("hello 1.0"), manifest("hello 2.0").depends("lib"), manifest("lib 2.0")])])
            .with_installed(manifest("hello 1.0").depends("lib"), Some(0))
            .with_installed(manifest("lib 1.0"), Some(0));
    assert_eq!(
        case.solve(&["hello"], &[], Upgrade::Nothing).unwrap(),
        ["hello 1.0 (installed)", "lib 1.0 (installed)"]
    );
    assert_eq!(case.solve(&["hello"], &[], Upgrade::Everything).unwrap(), ["hello 2.0 (0)", "lib 2.0 (0)"]);
    let hello = names(&["hello"]);
    assert_eq!(case.solve(&["hello"], &[], Upgrade::Only(&hello)).unwrap(), ["hello 2.0 (0)", "lib 1.0 (installed)"]);
    // Asking for a version the installed one does not meet moves it,
    // down as readily as up.
    assert_eq!(
        case.solve(&["hello", "lib (>= 2)"], &[], Upgrade::Nothing).unwrap(),
        ["hello 1.0 (installed)", "lib 2.0 (0)"]
    );
    // What nothing needs goes.
    assert_eq!(case.solve(&["lib"], &[], Upgrade::Nothing).unwrap(), ["lib 1.0 (installed)"]);
}

#[test]
fn packages_move_only_within_their_repository() {
    // "other" offers a higher hello than main, which hello came from:
    // it is not taken over, unless it is installed anew.
    let case = Case::new(vec![offers(&[manifest("hello 2.0")]), offers(&[manifest("hello 9.0")])])
        .with_installed(manifest("hello 1.0"), Some(0));
    assert_eq!(case.solve(&["hello"], &[], Upgrade::Everything).unwrap(), ["hello 2.0 (0)"]);
    let fresh = Case::new(vec![offers(&[manifest("hello 2.0")]), offers(&[manifest("hello 9.0")])]);
    assert_eq!(fresh.solve(&["hello"], &[], Upgrade::Nothing).unwrap(), ["hello 9.0 (1)"]);
    // The same version in two repositories: the first one's.
    let same = Case::new(vec![offers(&[manifest("hello 2.0")]), offers(&[manifest("hello 2.0")])]);
    assert_eq!(same.solve(&["hello"], &[], Upgrade::Nothing).unwrap(), ["hello 2.0 (0)"]);
    // One whose repository is gone keeps its version.
    let held = Case::new(vec![offers(&[manifest("hello 2.0")])]).with_installed(manifest("hello 1.0"), None);
    assert_eq!(held.solve(&["hello"], &[], Upgrade::Everything).unwrap(), ["hello 1.0 (installed)"]);
}

#[test]
fn providers_and_conflicts_are_weighed() {
    let case = Case::new(vec![offers(&[
        manifest("app 1.0").depends("editor (>= 1)"),
        manifest("vim 9.0").provides("editor (= 1.0)").conflicts("nano"),
        manifest("nano 7.0").provides("editor (= 1.0)"),
        manifest("bare 1.0").provides("editor"),
    ])]);
    // Providers by name, nano before vim; "bare" provides no version.
    assert_eq!(case.solve(&["app"], &[], Upgrade::Nothing).unwrap(), ["app 1.0 (0)", "nano 7.0 (0)"]);
    assert_eq!(case.solve(&["app", "vim"], &[], Upgrade::Nothing).unwrap(), ["app 1.0 (0)", "vim 9.0 (0)"]);
    let e = case.solve(&["vim", "nano"], &[], Upgrade::Nothing).unwrap_err();
    assert_eq!(e.to_string(), "nano is asked for, but vim 9.0 conflicts with nano 7.0");
    // An installed provider is preferred.
    let installed =
        Case::new(vec![offers(&[manifest("app 1.0").depends("editor"), manifest("nano 7.0").provides("editor")])])
            .with_installed(manifest("vim 9.0").provides("editor"), None);
    assert_eq!(installed.solve(&["app"], &[], Upgrade::Nothing).unwrap(), ["app 1.0 (0)", "vim 9.0 (installed)"]);
}

#[test]
fn failures_say_why() {
    let case = Case::new(vec![offers(&[
        manifest("hello 1.0").depends("libgreet (>= 2)"),
        manifest("libgreet 1.4"),
        manifest("clash 1.0").conflicts("veda (< 1)"),
        manifest("app 1.0").depends("hello"),
        manifest("big 1.0").any().provides("data"),
        manifest("a 1.0"),
        manifest("b 1.0").depends("a (>= 2)"),
        manifest("newer 1.0").depends("veda (>= 2)"),
    ])])
    .with_installed(manifest("old 1.0"), None);
    for (world, removing, why) in [
        (&["nothing"][..], &[][..], "nothing is asked for, but no repository has it"),
        (&["hello"], &[], "hello 1.0 needs libgreet (>= 2), but there is libgreet 1.4 alone"),
        (&["libgreet (>= 3)"], &[], "libgreet (>= 3) is asked for, but there is libgreet 1.4 alone"),
        (&["clash"], &[], "clash is asked for, but clash 1.0 conflicts with veda (= 0.1.0), which the system has"),
        (&["app"], &["libgreet"], "hello 1.0 needs libgreet (>= 2), but libgreet is being removed"),
        (&["a", "b"], &[], "b 1.0 needs a (>= 2), but a 1.0 is to be installed (as a is asked for)"),
        (&["newer"], &[], "newer 1.0 needs veda (>= 2), but the system has veda (= 0.1.0)"),
    ] {
        let e = case.solve(world, removing, Upgrade::Nothing).unwrap_err();
        assert_eq!(e.to_string(), why, "{world:?}");
    }
}

#[test]
fn other_architectures_are_not_installed() {
    let mut arm = manifest("tool 1.0");
    arm.architecture = Architecture::Any;
    let case = Case::new(vec![offers(&[arm])]);
    assert_eq!(case.solve(&["tool"], &[], Upgrade::Nothing).unwrap(), ["tool 1.0 (0)"]);
    let problem_offers = offers(&[manifest("tool 1.0")]);
    let world = reqs(&["tool"]);
    let problem = Problem {
        system: &[],
        installed: Vec::new(),
        available: problem_offers.iter().map(|offer| Available { offer, repository: 0 }).collect(),
        world: &world,
        removing: &[],
        upgrade: Upgrade::Nothing,
        architecture: Architecture::Any,
    };
    let e = resolve(&problem).unwrap_err();
    assert_eq!(e.to_string(), "tool is asked for, but the repositories have it for other architectures alone");
}

#[test]
fn hard_problems_end() {
    // A chain of choices that only the last can settle: each package
    // comes in two versions, the newer of which needs the newer next
    // one; the last's newer version cannot be had. Backtracking is
    // exponential here, and bounded.
    let mut list = Vec::new();
    const N: usize = 40;
    for i in 0..N {
        let next = alloc::format!("p{} (>= 2)", i + 1);
        let mut newer = manifest(&alloc::format!("p{i} 2.0"));
        let older = manifest(&alloc::format!("p{i} 1.0")).depends(&alloc::format!("p{}", i + 1));
        if i + 1 < N {
            newer = newer.depends(&next);
        } else {
            newer = newer.depends("missing");
        }
        list.push(newer);
        list.push(older);
    }
    list.push(manifest(&alloc::format!("p{N} 1.0")).depends("missing"));
    let world: Vec<String> = (0..N).map(|i| alloc::format!("p{i}")).collect();
    let world: Vec<&str> = world.iter().map(String::as_str).collect();
    let case = Case::new(vec![offers(&list)]);
    let e = case.solve(&world, &[], Upgrade::Nothing).unwrap_err();
    assert!(matches!(e, Error::TooHard | Error::Unsatisfiable(_)), "{e}");
}

/// An index can make each choice dear without making many: the
/// search counts what it compares, not only what it chooses.
#[test]
fn a_search_is_bounded_by_what_it_compares() {
    // A chain of packages, each conflicting with fifty names nobody
    // has; every choice is compared with all those made before it.
    const N: usize = 60;
    let mut list = Vec::new();
    for i in 0..N {
        let mut m = manifest(&alloc::format!("p{i} 1.0"));
        if i + 1 < N {
            m = m.depends(&alloc::format!("p{}", i + 1));
        }
        for c in 0..50 {
            m = m.conflicts(&alloc::format!("nobody{c}"));
        }
        list.push(m);
    }
    let case = Case::new(vec![offers(&list)]);
    let world = reqs(&["p0"]);
    let problem = case.problem(&world, &[], Upgrade::Nothing);
    // It resolves, in as many choices as it has packages; with fewer
    // comparisons allowed than those choices take, it is too hard.
    assert_eq!(resolve(&problem).unwrap().chosen.len(), N);
    assert_eq!(resolve_within(&problem, 10_000).unwrap_err(), Error::TooHard);
    assert!(resolve_within(&problem, 1_000_000).is_ok());
}

#[test]
fn ties_go_to_the_first_repository_whatever_the_order_given() {
    let (later, first) = (offers(&[manifest("hello 2.0")]), offers(&[manifest("hello 2.0")]));
    let world = reqs(&["hello"]);
    let problem = Problem {
        system: &[],
        installed: Vec::new(),
        available: vec![Available { offer: &later[0], repository: 1 }, Available { offer: &first[0], repository: 0 }],
        world: &world,
        removing: &[],
        upgrade: Upgrade::Nothing,
        architecture: Architecture::Amd64,
    };
    assert_eq!(resolve(&problem).unwrap().chosen.values().collect::<Vec<_>>(), [&Choice::Available(1)]);
}

#[test]
fn resolving_is_deterministic() {
    let case = Case::new(vec![offers(&[
        manifest("a 1.0").depends("x"),
        manifest("b 1.0").depends("x"),
        manifest("x1 1.0").provides("x"),
        manifest("x2 1.0").provides("x"),
    ])]);
    let first = case.solve(&["b", "a"], &[], Upgrade::Nothing).unwrap();
    for _ in 0..5 {
        assert_eq!(case.solve(&["b", "a"], &[], Upgrade::Nothing).unwrap(), first);
    }
    assert_eq!(first, ["a 1.0 (0)", "b 1.0 (0)", "x1 1.0 (0)"]);
}
