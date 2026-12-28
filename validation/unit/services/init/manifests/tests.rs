// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `init::manifests`.

use alloc::vec;

use ipc::Encode;

use super::*;

fn none(_: &str) -> bool {
    false
}

#[test]
fn a_system_manifest_says_what_it_gives() {
    let manifest = "# The editor\nname=Text Editor\nexe=/system/bin/editor\nicon=document\n\
                    category=Productivity\ndescription=Write and edit text documents\npinned=true\n";
    let app = system("editor", manifest);
    let expected = AppInfo {
        id: "editor".into(),
        name: "Text Editor".into(),
        exe: "/system/bin/editor".into(),
        icon: "document".into(),
        category: "Productivity".into(),
        description: "Write and edit text documents".into(),
        pinned: true,
        taskbar: false,
    };
    assert_eq!(app, expected);
    // What it leaves out is the id's.
    let bare = system("music", "");
    assert_eq!(
        (bare.name.as_str(), bare.exe.as_str(), bare.icon.as_str(), bare.category.as_str()),
        ("music", "/system/bin/music", "music", "Applications")
    );
}

#[test]
fn a_package_s_application_runs_an_installed_program() {
    let app = packaged("abacus", "name=Abacus\nicon=calculator\npinned=true\ntaskbar=true\n", none).unwrap();
    assert_eq!((app.name.as_str(), app.exe.as_str()), ("Abacus", "/home/packages/bin/abacus"));
    assert!(!app.pinned && !app.taskbar, "a package puts nothing in the pinned grid or on the taskbar");
    // Or the system's, or another of the packages' files.
    for exe in ["/system/bin/editor", "/home/packages/libexec/abacus/main"] {
        assert_eq!(packaged("abacus", &format!("exe={exe}"), none).unwrap().exe, exe);
    }
}

#[test]
fn a_package_s_application_takes_no_name_of_the_system() {
    let names = ["terminal", "settings", "shell", "pkg"];
    let taken = |id: &str| names.contains(&id);
    for id in names {
        assert_eq!(packaged(id, "name=Terminal", taken), Err(Refusal::Taken), "{id}");
    }
    let long = "x".repeat(MAX_ID + 1);
    for id in ["", "Terminal", "-x", ".x", "a b", "a/b", "a_b", "é", long.as_str()] {
        assert_eq!(packaged(id, "", none), Err(Refusal::Id), "{id}");
    }
    let longest = "x".repeat(MAX_ID);
    for id in ["x", "abacus", "gtk+", "python3.15", "a-b", "0ad", longest.as_str()] {
        assert!(packaged(id, "", none).is_ok(), "{id}");
    }
}

#[test]
fn a_package_s_application_runs_nothing_from_elsewhere() {
    let long = format!("/home/packages/{}", "x".repeat(MAX_EXE));
    for exe in [
        "bin/abacus",
        "/home/user/abacus",
        "/tmp/abacus",
        "/home/packages",
        "/home/packages/",
        "/home/packagesx/abacus",
        "/home/packages/../user/abacus",
        "/home/packages/./bin/abacus",
        "/home/packages//bin/abacus",
        "/home/packages/bin/abacus/",
        "/system",
        "/system/../home/user/abacus",
        "/home/packages/bin/a\u{7}b",
        long.as_str(),
    ] {
        assert_eq!(packaged("abacus", &format!("exe={exe}"), none), Err(Refusal::Exe), "{exe}");
    }
}

#[test]
fn a_package_s_application_shows_as_plain_text_and_briefly() {
    let manifest = format!(
        "name=Ab\u{1b}]0;acus\u{7}\ndescription={}\ncategory={}\nicon=\u{7}\n",
        "é".repeat(MAX_DESCRIPTION),
        "c".repeat(MAX_NAME + 1)
    );
    let app = packaged("abacus", &manifest, none).unwrap();
    assert_eq!(app.name, "Ab]0;acus");
    assert_eq!(app.description, "é".repeat(MAX_DESCRIPTION / 2));
    assert_eq!(app.category, "c".repeat(MAX_NAME));
    assert_eq!(app.icon, "");
    // A name that says nothing is the id.
    assert_eq!(packaged("abacus", "name=\u{7}", none).unwrap().name, "abacus");
}

#[test]
fn programs_are_found_where_they_are() {
    assert_eq!(program("/system/bin/editor"), Some(Program::System("bin/editor")));
    assert_eq!(program("/home/packages/bin/abacus"), Some(Program::Packages("/home/packages/bin/abacus")));
    for elsewhere in ["", "editor", "/home/user/editor", "/system", "/system/", "/system/bin/../editor"] {
        assert_eq!(program(elsewhere), None, "{elsewhere}");
    }
}

#[test]
fn manifests_are_named_for_their_application() {
    assert_eq!(manifest_id("abacus.app"), Some("abacus"));
    for other in [".app", "abacus", "abacus.app.txt", "abacus.APP"] {
        assert_eq!(manifest_id(other), None, "{other}");
    }
}

#[test]
fn the_system_s_applications_come_first() {
    let app = |id: &str, name: &str| AppInfo { name: name.into(), ..system(id, "") };
    let system_apps = vec![app("files", "Files"), app("terminal", "Terminal")];
    let packaged_apps =
        vec![app("zz", "Files"), app("abacus", "Abacus"), app("terminal", "Terminal"), app("term", "Terminal")];
    let all = merge(&system_apps, packaged_apps);
    let ids: Vec<&str> = all.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["abacus", "files", "zz", "terminal", "term"]);
    let many = (0..MAX_PACKAGED + 5).map(|i| app(&format!("app{i}"), "App")).collect();
    assert_eq!(merge(&system_apps, many).len(), system_apps.len() + MAX_PACKAGED);
}

#[test]
fn every_application_fits_one_message() {
    // More of the system's than any image has, and as many of the
    // packages' as are listed, each with every value at its longest.
    let system_apps: Vec<AppInfo> = (0..32)
        .map(|i| AppInfo {
            name: format!("Application {i:>20}"),
            category: "Accessories".into(),
            description: "d".repeat(128),
            ..system(&format!("application{i:>8}"), "")
        })
        .collect();
    let exe = format!("/home/packages/bin/{}", "x".repeat(MAX_EXE - "/home/packages/bin/".len()));
    let long = "w".repeat(2 * MAX_DESCRIPTION);
    let manifest = format!("name={long}\nexe={exe}\nicon={long}\ncategory={long}\ndescription={long}\n");
    let packaged_apps = (0..MAX_PACKAGED).map(|i| packaged(&format!("{i:0>64}"), &manifest, none).unwrap()).collect();
    let all = merge(&system_apps, packaged_apps);
    assert_eq!(all.len(), 32 + MAX_PACKAGED);
    let mut e = ipc::Encoder::new();
    all.encode(&mut e);
    assert!(e.bytes.len() + ipc::HEADER_LEN < abi::CHANNEL_MAX_BYTES, "{} bytes", e.bytes.len());
}
