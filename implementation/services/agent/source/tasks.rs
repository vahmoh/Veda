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
#[path = "../../../../verification/unit/services/agent/tasks/tests.rs"]
mod tests;
