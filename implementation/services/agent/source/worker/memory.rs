// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `memory`: what the agent remembers about the user
//! (`agent::memory::calls`). A call is made definite before it is
//! classified ([`Ctx::pin_memory`]): a request to forget names its
//! memories by id, one to remember or update carries what would be kept,
//! what it changes, the user's words before it and whether it is to be
//! asked about first (words from outside the system had reached the agent
//! in this conversation, and it is not in the user's own words). Allowed,
//! it runs as it was asked about.

use agent::memory::{Moment, calls};
use serde_json::Value;

use super::Ctx;

/// Now, in seconds since 1970.
fn unix_now() -> u64 {
    runtime::time::unix_time_ns() / 1_000_000_000
}

impl Ctx {
    /// `memory`: remember, update, search, forget, forget everything, pause
    /// or resume learning. What changes is stored at once.
    pub(super) fn memory(&self, args: &Value) -> Result<Value, String> {
        let today = super::today();
        let mut sh = self.shared.lock();
        let said = sh.memory.last_said().to_string();
        let r = calls::run(&mut sh.memory, args, &Moment { now: unix_now(), today: &today, said: &said });
        // A search changes only what was used, kept at the next save.
        if r.is_ok() && args["operation"].as_str() != Some("search") {
            sh.save_memory();
        }
        r
    }

    /// A memory call made definite before it is classified (see the module
    /// documentation); `outside` if words from outside the system had
    /// reached the agent in this conversation.
    pub(super) fn pin_memory(&self, args: &Value, outside: bool) -> Result<Option<Value>, String> {
        let today = super::today();
        let sh = self.shared.lock();
        let at = Moment { now: unix_now(), today: &today, said: sh.memory.last_said() };
        calls::pin(&sh.memory, args, outside, &at)
    }
}
