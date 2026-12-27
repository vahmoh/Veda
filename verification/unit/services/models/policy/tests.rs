// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `models::policy`.

use super::*;

fn app(name: &str, admin: bool) -> ClientIdentity {
    ClientIdentity {
        koid: 7,
        name: name.into(),
        app: true,
        uid: FIRST_UID,
        home: "/home/ada".into(),
        admin,
        ..ClientIdentity::default()
    }
}

fn service(name: &str) -> ClientIdentity {
    ClientIdentity { koid: 3, name: name.into(), service: true, ..ClientIdentity::default() }
}

#[test]
fn an_administrator_manages_the_models_from_settings_or_the_terminal() {
    assert!(manages(&app("settings", true)));
    assert!(manages(&app("terminal", true)));
    assert!(!manages(&app("settings", false)));
    assert!(!manages(&app("browser", true)));
    // A service that calls itself Settings is not Settings; nor does
    // the agent fetch gigabytes because a model told it to.
    assert!(!manages(&ClientIdentity { service: true, ..app("settings", true) }));
    assert!(!manages(&service("agent")));
    // What the kernel command line asked for is the owner's choice.
    assert!(manages(&ClientIdentity { requested: true, ..app("modeltest", false) }));
}

#[test]
fn the_agent_and_the_terminal_talk_with_a_model() {
    assert!(talks(&service("agent")));
    assert!(talks(&app("terminal", false)));
    assert!(talks(&app("settings", true)));
    assert!(!talks(&app("settings", false)));
    assert!(!talks(&app("browser", true)));
    assert!(!talks(&service("compute")));
    // An application that calls itself the agent is not the agent,
    // and nobody talks before anyone is signed in.
    assert!(!talks(&app("agent", false)));
    assert!(!talks(&ClientIdentity { uid: 0, ..app("terminal", false) }));
}
