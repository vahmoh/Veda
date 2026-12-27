// SPDX-FileCopyrightText: © 2026 Saeed Mohammadi Gahrooei
// SPDX-License-Identifier: GPL-3.0-only

//! What Settings sees and changes of the memory: the `agent` protocol's
//! memory methods, as the service serves them.

use alloc::vec::Vec;
use core::cmp::Reverse;

use ipc::{Encode, Encoder};
use proto::agent::{AgentError, HabitItem, MemoryEdit, MemoryItem, MemoryOverview};

use super::{Category, Item, Memory, Moment, Refusal};

/// A memory as Settings shows it.
fn shown(i: &Item) -> MemoryItem {
    MemoryItem {
        id: i.id,
        text: i.text.clone(),
        category: i.category.as_str().into(),
        subject: i.subject.clone(),
        source: i.source.as_str().into(),
        said: i.said.clone(),
        created: i.created,
        updated: i.updated,
        expires: i.expires.clone(),
        pinned: i.pinned,
        sensitive: i.sensitive,
        was: i.was.clone(),
    }
}

/// The most applications the overview lists.
pub const MAX_HABITS_SHOWN: usize = 24;
/// The most bytes of memories one overview carries: with the rest of it,
/// well within a message (`abi::CHANNEL_MAX_BYTES`).
const ITEMS_BUDGET: usize = 48 * 1024;

/// What the memory holds, and its settings: the memories with ids below
/// `before` (0: from the latest), the latest first, as many as fit in one
/// message; the applications opened most, the most first.
pub fn overview(m: &Memory, before: u64) -> MemoryOverview {
    let mut below: Vec<&Item> = m.items.iter().filter(|i| before == 0 || i.id < before).collect();
    below.sort_by_key(|i| Reverse(i.id));
    let mut items = Vec::new();
    let mut bytes = 0;
    for i in below {
        let item = shown(i);
        let mut e = Encoder::new();
        item.clone().encode(&mut e);
        bytes += e.bytes.len();
        if bytes > ITEMS_BUDGET {
            break;
        }
        items.push(item);
    }
    let mut apps: Vec<HabitItem> =
        m.apps.iter().map(|(app, u)| HabitItem { app: app.clone(), count: u.count, hours: u.hours.to_vec() }).collect();
    apps.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.app.cmp(&b.app)));
    apps.truncate(MAX_HABITS_SHOWN);
    MemoryOverview {
        items,
        total: u32::try_from(m.items.len()).unwrap_or(u32::MAX),
        learn: m.settings.learn,
        recall: m.settings.recall,
        habits: m.settings.habits,
        apps,
        turns: u32::try_from(m.turns.len()).unwrap_or(u32::MAX),
    }
}

/// The user's edit ([`Memory::edit`]), refused as the protocol says:
/// `Secret` if it holds a secret, `NotFound` if the memory is gone, `Full`
/// if every memory kept is pinned, `BadConfig` if it is empty, its
/// category unknown or its date past.
pub fn edit(m: &mut Memory, e: &MemoryEdit, at: &Moment) -> Result<u64, AgentError> {
    let category = Category::parse(&e.category).ok_or(AgentError::BadConfig)?;
    m.edit(e.id, &e.text, category, &e.expires, e.pinned, at).map_err(|r| match r {
        Refusal::Secret(_) => AgentError::Secret,
        Refusal::NotFound => AgentError::NotFound,
        Refusal::Full => AgentError::Full,
        Refusal::Paused | Refusal::Empty | Refusal::Sensitive | Refusal::Past | Refusal::Undated => {
            AgentError::BadConfig
        }
    })
}

#[cfg(test)]
#[path = "../../../../../verification/unit/services/agent/memory/admin/tests.rs"]
mod tests;
