// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `packages::manifest`.

use super::*;

const HELLO: &str = "\
# A test package.
name=hello
version=1.0-1
architecture=amd64
summary=Says hello
description=A program that says hello,
description=for trying packages out.
licence=GPL-3.0-only
homepage=https://www.vedaos.org
depends=libgreet (>= 1.2)
depends = veda (>= 0.1)
provides=greeter (= 1.0)
";

#[test]
fn manifests_are_written_as_lines() {
    let m = Manifest::from_text(HELLO).unwrap();
    assert_eq!(m.label(), "hello 1.0-1");
    assert_eq!(m.architecture, Architecture::Amd64);
    assert_eq!(m.description, "A program that says hello,\nfor trying packages out.");
    assert_eq!(m.depends.len(), 2);
    assert_eq!(m.depends[1].to_string(), "veda (>= 0.1)");
    assert_eq!(m.provides[0].to_string(), "greeter (= 1.0)");
    assert!(m.meets(&Requirement::parse("hello (>= 1)").unwrap()));
    assert!(m.meets(&Requirement::parse("greeter (= 1.0)").unwrap()));
    assert!(!m.meets(&Requirement::parse("greeter (>= 2)").unwrap()));
}

#[test]
fn manifests_travel_as_json() {
    let m = Manifest::from_text(HELLO).unwrap();
    let json = serde_json::to_string(&m).unwrap();
    assert!(json.starts_with("{\"name\":\"hello\",\"version\":\"1.0-1\",\"architecture\":\"amd64\""), "{json}");
    assert_eq!(serde_json::from_str::<Manifest>(&json).unwrap(), m);
    // Nothing unknown is passed over: a field that a newer format
    // added would change what the package means.
    let extra = json.replacen('{', "{\"scripts\":[],", 1);
    assert!(serde_json::from_str::<Manifest>(&extra).is_err());
    let missing = json.replace(",\"homepage\":\"https://www.vedaos.org\"", "");
    assert!(serde_json::from_str::<Manifest>(&missing).is_err());
}

#[test]
fn manifests_say_what_is_wrong() {
    for (change, why) in [
        ("name=hello\n", "is given twice"),
        ("colour=red\n", "no manifest has colour"),
        ("just words\n", "KEY=VALUE"),
        ("depends=libgreet >= 1\n", "constraints in parentheses"),
        ("provides=x (>= 1)\n", "names a version with ="),
        ("depends=hello\n", "names itself"),
    ] {
        let e = Manifest::from_text(&alloc::format!("{HELLO}{change}")).unwrap_err();
        assert!(e.to_string().contains(why), "{change}: {e}");
    }
    for (drop, why) in [
        ("name=hello\n", "gives no name"),
        ("version=1.0-1\n", "gives no version"),
        ("summary=Says hello\n", "gives no summary"),
        ("licence=GPL-3.0-only\n", "gives no licence"),
    ] {
        let e = Manifest::from_text(&HELLO.replace(drop, "")).unwrap_err();
        assert!(e.to_string().contains(why), "{drop}: {e}");
    }
    for (from, to, why) in [
        ("architecture=amd64", "architecture=arm", "not an architecture"),
        ("homepage=https://www.vedaos.org", "homepage=ftp://x", "web address"),
        ("summary=Says hello", "summary=", "summary is one line"),
        ("version=1.0-1", "version=one", "not a version"),
    ] {
        let e = Manifest::from_text(&HELLO.replace(from, to)).unwrap_err();
        assert!(e.to_string().contains(why), "{to}: {e}");
    }
    let mut m = Manifest::from_text(HELLO).unwrap();
    m.summary = String::from("two\nlines");
    assert!(m.validate().is_err());
    m.summary = "x".repeat(limits::SUMMARY + 1);
    assert!(m.validate().is_err());
}

#[test]
fn architectures_install_where_they_run() {
    assert!(Architecture::Amd64.installs_on(Architecture::Amd64));
    assert!(Architecture::Any.installs_on(Architecture::Amd64));
    assert!(Architecture::Any.installs_on(Architecture::Arm64));
    assert!(!Architecture::Amd64.installs_on(Architecture::Any));
    assert!(!Architecture::Amd64.installs_on(Architecture::Arm64));
    assert!(!Architecture::Arm64.installs_on(Architecture::Amd64));
    assert_eq!(Architecture::parse("any"), Some(Architecture::Any));
    assert_eq!(Architecture::parse("arm64"), Some(Architecture::Arm64));
    assert_eq!(Architecture::parse(Architecture::NATIVE.as_str()), Some(Architecture::NATIVE));
}
