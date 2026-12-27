// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::tasks`.

use super::*;
use serde_json::json;

#[test]
fn a_program_to_end_is_named_exactly() {
    let task = |koid, name: &str, is_app| TaskInfo {
        koid,
        name: name.into(),
        state: 0,
        threads: 1,
        memory: 0,
        cpu_ns: 0,
        is_app,
    };
    let tasks = [task(3, "compositor", false), task(40, "editor", true), task(41, "paint", true)];
    let ends = |args: Value| to_end(&tasks, &args).map(|t| t.koid);
    assert_eq!(ends(json!({ "name": "Paint" })), Ok(41));
    assert_eq!(ends(json!({ "id": 40 })), Ok(40));
    assert_eq!(ends(json!({ "name": "editor", "id": 40 })), Ok(40));
    // Another of the name, started since the user was asked about one.
    assert!(ends(json!({ "name": "editor", "id": 39 })).unwrap_err().contains("editor"));
    assert!(ends(json!({ "name": "edit" })).is_err());
    assert!(ends(json!({ "name": "compositor" })).is_err() && ends(json!({ "id": 3 })).is_err());
    // Nothing named is nothing ended, though one application runs alone.
    assert!(to_end(&tasks[..2], &json!({})).unwrap_err().contains("which program"));
    let twice = [task(40, "editor", true), task(52, "editor", true)];
    assert!(to_end(&twice, &json!({ "name": "editor" })).unwrap_err().contains("40, 52"));
    assert_eq!(to_end(&twice, &json!({ "name": "editor", "id": 52 })).map(|t| t.koid), Ok(52));
}
