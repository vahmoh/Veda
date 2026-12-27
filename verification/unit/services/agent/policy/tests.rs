// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::policy`.

use super::*;
use alloc::format;

#[test]
fn no_application_shares_the_system_functions_permissions() {
    use proto::agent::ActionSpec;
    assert!(reserved("system") && reserved("system.files") && reserved("system.files.more"));
    assert!(!reserved("systems") && !reserved("files") && !reserved("org.system.files"));
    let action = |name: &str| ActionSpec {
        previews: false,
        name: name.into(),
        description: String::new(),
        params: alloc::vec![],
        risk: Risk::Sensitive,
        presentation: proto::agent::Presentation::Background,
    };
    let info =
        |name: &str| AppAgentInfo { summary: String::new(), actions: alloc::vec![action(name)], has_state: false };
    let mut apps = BTreeMap::new();
    apps.insert("system.files".to_string(), info("erase"));
    apps.insert("org.example.notes".to_string(), info("send"));
    // An application's action is not allowed for good under the
    // system's name, whatever it calls itself; one with dots in its id
    // is, under its own.
    assert!(!known_key("system.files.erase", &apps));
    assert!(known_key("org.example.notes.send", &apps));
    assert!(!known_key("org.example.notes.other", &apps) && !known_key("org.example", &apps));
    assert_eq!(key("org.example.notes", "send"), "org.example.notes.send");
}

#[test]
fn decides_by_risk_and_permission() {
    let mut p = Permissions::new();
    let k = key("files", "write");
    assert!(!p.needs_approval(&k, Risk::Routine));
    assert!(p.needs_approval(&k, Risk::Sensitive));
    assert!(p.needs_approval(&k, Risk::Destructive));
    assert!(p.allow_always(&k, "Files: replace files", Risk::Sensitive));
    assert!(!p.needs_approval(&k, Risk::Sensitive));
    // Destructive actions can never be allowed for good.
    assert!(!p.allow_always("files.delete", "x", Risk::Destructive));
    assert!(p.needs_approval("files.delete", Risk::Destructive));
    let back = Permissions::from_json(&p.to_json(), &|_| true);
    assert_eq!(back, p);
    assert!(p.revoke(&k));
    assert!(p.needs_approval(&k, Risk::Sensitive));
    assert_eq!(Permissions::from_json("nonsense", &|_| true), Permissions::new());
}

#[test]
fn work_in_a_trusted_folder_is_not_asked_about() {
    let run = key("terminal", "run_command");
    let work = |places: &[&str]| places.iter().map(|p| p.to_string()).collect::<Vec<String>>();
    let wc = "/home/user/Projects/wc";
    let mut p = Permissions::new();
    assert!(!p.trusts(&run, &work(&[wc])));
    assert!(p.trust(wc) && p.trust(wc));
    assert_eq!(p.trusted(), [wc]);
    // The folder itself and what is in it, however deep.
    assert!(p.trusts(&run, &work(&[wc])));
    assert!(p.trusts(&run, &work(&[wc, "/home/user/Projects/wc/wc", "/home/user/Projects/wc/build/tests/all"])));
    // One place outside it, a folder whose name only starts like it,
    // the folder above it.
    assert!(!p.trusts(&run, &work(&[wc, "/home/user/Downloads/tool"])));
    assert!(!p.trusts(&run, &work(&["/home/user/Projects/wc-old/wc"])));
    assert!(!p.trusts(&run, &work(&["/home/user/Projects"])));
    // Nothing said of where it works, or not in full.
    assert!(!p.trusts(&run, &[]));
    assert!(!p.trusts(&run, &work(&["/home/user/Projects/wc/../../Downloads/tool"])));
    assert!(!p.trusts(&run, &work(&["Projects/wc/wc"])));
    // No other call, whatever it says: not another of the Terminal's,
    // not another application's, not a system function.
    for other in [key("terminal", "interrupt"), key("editor", "run_command"), "system.files.delete".into()] {
        assert!(!p.trusts(&other, &work(&[wc])), "{other}");
    }
    // It is kept, and read back.
    assert_eq!(Permissions::from_json(&p.to_json(), &|_| true), p);
    assert!(p.distrust(wc) && !p.distrust(wc));
    assert!(!p.trusts(&run, &work(&[wc])));
}

#[test]
fn only_a_folder_in_the_home_folder_can_be_trusted() {
    let mut p = Permissions::new();
    let long = format!("/home/user/{}", "x".repeat(MAX_TRUSTED_PATH));
    for folder in [
        "/home/user",
        "/home",
        "/",
        "/tmp/build",
        "/system/bin",
        "/home/other/wc",
        "/home/.private/agent",
        "/home/user/../other",
        "/home/user/Projects/",
        "/home/user//Projects",
        "Projects/wc",
        "~/Projects/wc",
        "",
        long.as_str(),
    ] {
        assert!(!p.trust(folder), "{folder}");
    }
    // What is read from the file is checked the same way, and no more
    // are kept than may be trusted.
    let planted = r#"{"trusted": ["/", "/home/user", "/home/user/a", 7, "/home/user/a", "/tmp"]}"#;
    assert_eq!(Permissions::from_json(planted, &|_| true).trusted(), ["/home/user/a"]);
    for i in 0..MAX_TRUSTED {
        assert!(p.trust(&format!("/home/user/p{i:02}")));
    }
    assert!(!p.trust("/home/user/one-more"));
    assert_eq!(p.trusted().len(), MAX_TRUSTED);
}

#[test]
fn a_process_registering_again_and_again_is_refused() {
    const MIN: u64 = 60_000_000_000;
    let mut l = RegistrationLimit::new(3, MIN);
    assert!(l.admit(7, 0) && l.admit(7, 1) && l.admit(7, 2));
    assert!(!l.admit(7, 3) && !l.admit(7, MIN - 1));
    // Others are not held up, and a new window starts afresh.
    assert!(l.admit(8, 4));
    assert!(l.admit(7, MIN) && l.admit(7, MIN + 1));
    // Over windows are forgotten.
    assert!(l.admit(9, 10 * MIN));
    assert_eq!(l.seen.len(), 1);
}

#[test]
fn only_known_sensitive_actions_are_read_back() {
    use proto::agent::ActionSpec;
    let action = |name: &str, risk| ActionSpec {
        previews: false,
        name: name.into(),
        description: String::new(),
        params: alloc::vec![],
        risk,
        presentation: proto::agent::Presentation::Background,
    };
    let mut apps = BTreeMap::new();
    apps.insert(
        "terminal".to_string(),
        AppAgentInfo {
            summary: String::new(),
            actions: alloc::vec![action("run_command", Risk::Sensitive), action("clear", Risk::Routine)],
            has_state: true,
        },
    );
    apps.insert(
        "task-manager".to_string(),
        AppAgentInfo {
            summary: String::new(),
            actions: alloc::vec![action("end_task", Risk::Destructive)],
            has_state: true,
        },
    );
    assert!(known_key("terminal.run_command", &apps));
    assert!(known_key("system.files.write", &apps) && known_key("system.wifi.off", &apps));
    for k in [
        "terminal.clear",
        "task-manager.end_task",
        "editor.save",
        "system.files.empty_trash",
        "system.system.shutdown",
        "system.memory.forget_all",
        "system.nonsense.write",
        "system.files",
        "nonsense",
        "",
    ] {
        assert!(!known_key(k, &apps), "{k}");
    }
    // A planted file allows nothing it should not.
    let planted = r#"{"always":[{"key":"terminal.run_command","label":"Terminal"},
            {"key":"task-manager.end_task","label":"End tasks"},{"key":"system.files.empty_trash","label":"Empty"},
            {"key":"anything.at_all","label":"x"}]}"#;
    let p = Permissions::from_json(planted, &|k| known_key(k, &apps));
    assert_eq!(p.list(), alloc::vec![("terminal.run_command".to_string(), "Terminal".to_string())]);
}
