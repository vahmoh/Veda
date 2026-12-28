// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetoothd::rights`.

use super::*;
use alloc::string::String;

fn who(name: &str, service: bool) -> ClientIdentity {
    ClientIdentity { koid: 7, name: String::from(name), service, app: !service, ..Default::default() }
}

#[test]
fn the_user_s_tools_do_everything_and_the_agent_never_confirms() {
    let settings = Rights::of(&who("settings", false));
    assert!(settings.change && settings.answer && settings.inspect && !settings.service);
    let agent = Rights::of(&who("agent", true));
    assert!(agent.change && !agent.answer && !agent.inspect && agent.service);
    let shell = Rights::of(&who("shell", true));
    assert!(shell.change && !shell.answer);
    // An application of the same name as a service is not it.
    let fake = Rights::of(&who("agent", false));
    assert_eq!(fake, Rights::default());
    let music = Rights::of(&who("music", false));
    assert_eq!(music, Rights::default());
}

#[test]
fn services_keep_a_share() {
    assert!(room(false, 47, 64, 16));
    assert!(!room(false, 48, 64, 16));
    assert!(room(true, 63, 64, 16));
    assert!(!room(true, 64, 64, 16));
}
