// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Which running program a call to end one means.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use proto::init::TaskInfo;
use serde_json::Value;

/// The application among `tasks` that the arguments `args` of a call to end
/// one name: by its name, exactly, by its process, or by both; where several
/// have the name, by its process alone. A system service is none: it is not
/// the agent's to stop.
pub fn to_end<'a>(tasks: &'a [TaskInfo], args: &Value) -> Result<&'a TaskInfo, String> {
    let name = args["name"].as_str().map(str::to_lowercase);
    let id = args["id"].as_u64();
    if name.is_none() && id.is_none() {
        return Err("which program? give its name or its id".into());
    }
    let named: Vec<&TaskInfo> = tasks
        .iter()
        .filter(|t| t.is_app)
        .filter(|t| name.as_ref().is_none_or(|n| t.name.to_lowercase() == *n))
        .filter(|t| id.is_none_or(|i| t.koid == i))
        .collect();
    match (named.as_slice(), &name) {
        ([one], _) => Ok(one),
        ([], Some(name)) => Err(format!("no running application is called {name}")),
        ([], None) => Err("no running application has that id".into()),
        (several, _) => {
            let ids: Vec<String> = several.iter().map(|t| t.koid.to_string()).collect();
            Err(format!("several are running (ids {}); say which by its id", ids.join(", ")))
        }
    }
}

#[cfg(test)]
mod tests {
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
}
