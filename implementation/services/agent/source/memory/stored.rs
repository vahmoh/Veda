// SPDX-FileCopyrightText: © 2026 Saeed Mohammadi Gahrooei
// SPDX-License-Identifier: GPL-3.0-only

//! The memory as stored: JSON in the agent's private directory
//! (`/home/.private/agent/memory.json`), version 2. What a memory does not
//! have (no subject, not pinned, never used) is left out, to keep the file
//! small: the home disk's snapshot is written whole at every save.
//!
//! Version 1, Veda's first memory, kept `facts`, each with a `kind` (fact,
//! preference or habit): they read as memories of the category fact (or
//! preference), told by the user.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use serde_json::{Map, Value, json};

use super::{
    AppUse, Category, Item, MAX_ITEMS, MAX_SAID, MAX_TEXT, MAX_TURNS, Memory, Settings, Source, Turn, date_of,
    one_line, subject_of, turn_text,
};
use crate::given::Role;

/// What is stored is not a memory: not JSON, or not an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadMemory;

impl fmt::Display for BadMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the memory file cannot be read")
    }
}

impl Memory {
    /// The memory as stored: compact JSON.
    pub fn to_json(&self) -> String {
        let items: Vec<Value> = self.items.iter().map(item_json).collect();
        let mut apps = Map::new();
        for (k, u) in &self.apps {
            let hours: Vec<Value> = u.hours.iter().map(|&h| Value::from(h)).collect();
            apps.insert(k.clone(), json!({ "count": u.count, "last": u.last, "hours": hours }));
        }
        let turns: Vec<Value> = self
            .turns
            .iter()
            .map(|t| json!({ "role": t.role.as_str(), "text": t.text.as_str(), "at": t.at }))
            .collect();
        let s = &self.settings;
        json!({
            "version": 2,
            "next_id": self.next_id,
            "items": items,
            "apps": apps,
            "turns": turns,
            "settings": { "learn": s.learn, "recall": s.recall, "habits": s.habits },
        })
        .to_string()
    }

    /// Reads stored memory, of either version. Entries that are not
    /// memories are skipped, as is a memory whose id came before; what is
    /// too long is cut. Fails only if `text` is not a JSON object, which
    /// the caller keeps aside rather than lose.
    pub fn parse(text: &str) -> Result<Memory, BadMemory> {
        let v: Value = serde_json::from_str(text).map_err(|_| BadMemory)?;
        if !v.is_object() {
            return Err(BadMemory);
        }
        let mut m = Memory::new();
        let entries = v["items"].as_array().or_else(|| v["facts"].as_array());
        for item in entries.into_iter().flatten().filter_map(read_item) {
            if m.items.len() >= MAX_ITEMS {
                break;
            }
            if m.item(item.id).is_none() {
                m.items.push(item);
            }
        }
        let max_id = m.items.iter().map(|i| i.id).max().unwrap_or(0);
        m.next_id = v["next_id"].as_u64().unwrap_or(1).max(max_id.saturating_add(1));
        if let Some(apps) = v["apps"].as_object() {
            for (k, a) in apps {
                let mut u = AppUse {
                    count: a["count"].as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32,
                    last: a["last"].as_u64().unwrap_or(0),
                    hours: [0; 24],
                };
                if let Some(h) = a["hours"].as_array() {
                    for (i, x) in h.iter().take(24).enumerate() {
                        u.hours[i] = x.as_u64().unwrap_or(0).min(u64::from(u16::MAX)) as u16;
                    }
                }
                m.apps.insert(k.to_string(), u);
            }
        }
        if let Some(turns) = v["turns"].as_array() {
            for t in turns.iter().rev().take(MAX_TURNS).rev() {
                if let (Some(role), Some(text)) = (t["role"].as_str().and_then(Role::parse), t["text"].as_str()) {
                    // The first version kept secrets said: not any more.
                    let text = turn_text(text);
                    if !text.is_empty() {
                        m.turns.push(Turn { role, text, at: t["at"].as_u64().unwrap_or(0) });
                    }
                }
            }
        }
        let s = &v["settings"];
        let on = |k: &str| s[k].as_bool().unwrap_or(true);
        m.settings = Settings { learn: on("learn"), recall: on("recall"), habits: on("habits") };
        Ok(m)
    }

    /// Reads stored memory, or starts afresh if it cannot be read.
    pub fn from_json(text: &str) -> Memory {
        Memory::parse(text).unwrap_or_else(|_| Memory::new())
    }
}

/// A memory as stored, without what it does not have.
fn item_json(i: &Item) -> Value {
    let mut o = Map::new();
    o.insert("id".into(), i.id.into());
    o.insert("text".into(), i.text.as_str().into());
    o.insert("category".into(), i.category.as_str().into());
    o.insert("source".into(), i.source.as_str().into());
    o.insert("created".into(), i.created.into());
    o.insert("updated".into(), i.updated.into());
    for (k, s) in [("subject", &i.subject), ("said", &i.said), ("expires", &i.expires), ("was", &i.was)] {
        if !s.is_empty() {
            o.insert(k.into(), s.as_str().into());
        }
    }
    for (k, b) in [("pinned", i.pinned), ("sensitive", i.sensitive)] {
        if b {
            o.insert(k.into(), true.into());
        }
    }
    if i.uses > 0 {
        o.insert("uses".into(), i.uses.into());
        o.insert("last_used".into(), i.last_used.into());
    }
    Value::Object(o)
}

/// A stored memory of either version, if it is one: it has an id and some
/// text.
fn read_item(v: &Value) -> Option<Item> {
    let id = v["id"].as_u64().filter(|&id| id > 0)?;
    let text = one_line(v["text"].as_str()?, MAX_TEXT);
    if text.is_empty() {
        return None;
    }
    let category = match (v["category"].as_str(), v["kind"].as_str()) {
        (Some(c), _) => Category::parse(c).unwrap_or_default(),
        (None, Some("preference")) => Category::Preference,
        _ => Category::Fact,
    };
    let created = v["created"].as_u64().unwrap_or(0);
    let text_of = |k: &str, max: usize| one_line(v[k].as_str().unwrap_or(""), max);
    Some(Item {
        id,
        text,
        category,
        subject: subject_of(v["subject"].as_str().unwrap_or("")),
        source: v["source"].as_str().and_then(Source::parse).unwrap_or_default(),
        said: text_of("said", MAX_SAID),
        created,
        updated: v["updated"].as_u64().unwrap_or(created),
        expires: date_of(v["expires"].as_str().unwrap_or("")),
        pinned: v["pinned"].as_bool().unwrap_or(false),
        sensitive: v["sensitive"].as_bool().unwrap_or(false),
        uses: v["uses"].as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32,
        last_used: v["last_used"].as_u64().unwrap_or(0),
        was: text_of("was", MAX_TEXT),
    })
}

#[cfg(test)]
#[path = "../../../../../verification/unit/services/agent/memory/stored/tests.rs"]
mod tests;
