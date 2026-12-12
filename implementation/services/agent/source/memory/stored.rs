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
use crate::deepgram::Role;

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
mod tests {
    use super::super::tests::item;
    use super::super::*;

    #[test]
    fn survives_storage() {
        let mut m = Memory::new();
        m.items.push(Item {
            id: 1,
            text: "Likes green tea".into(),
            category: Category::Preference,
            subject: "tea".into(),
            source: Source::Asked,
            said: "remember that I like green tea".into(),
            created: 5,
            updated: 6,
            expires: "2027-01-01".into(),
            pinned: true,
            sensitive: true,
            uses: 3,
            last_used: 7,
            was: "Likes tea".into(),
        });
        m.items.push(item(2, "Their name is Alex", Category::Identity));
        m.next_id = 3;
        m.note_app_use("photos", 2, 3);
        m.add_turn(Role::User, "hello", 4);
        m.settings.recall = false;
        let back = Memory::parse(&m.to_json()).unwrap();
        assert_eq!(back, m);
        // What is not a memory is not read: the caller keeps it aside.
        assert_eq!(Memory::parse("{broken"), Err(BadMemory));
        assert_eq!(Memory::parse("[1, 2]"), Err(BadMemory));
        assert_eq!(Memory::from_json("{broken"), Memory::new());
    }

    #[test]
    fn reads_the_first_version() {
        let v1 = r#"{"version":1,"next_id":9,"facts":[
            {"id":7,"text":"Likes tea","kind":"preference","created":5},
            {"id":8,"text":"Gym on Mondays","kind":"habit","created":6},
            {"text":"no id"},{"id":3,"text":"  "}],
            "apps":{"music":{"count":2,"last":9,"hours":[1]}},
            "turns":[{"role":"user","text":"hi","at":4}]}"#;
        let m = Memory::parse(v1).unwrap();
        assert_eq!(m.items.len(), 2);
        let tea = &m.items[0];
        assert_eq!(
            (tea.id, tea.text.as_str(), tea.category, tea.source, tea.created, tea.updated),
            (7, "Likes tea", Category::Preference, Source::Told, 5, 5)
        );
        assert_eq!(m.items[1].category, Category::Fact);
        assert_eq!(m.apps["music"].count, 2);
        assert_eq!(m.turns.len(), 1);
        assert_eq!(m.settings, Settings::default());
        // Ids are never given again.
        assert_eq!(m.next_id, 9);
        assert_eq!(Memory::parse(r#"{"facts":[{"id":12,"text":"x"}],"next_id":2}"#).unwrap().next_id, 13);
    }

    #[test]
    fn reads_what_it_can() {
        let long = "x".repeat(400);
        let text = alloc::format!(
            r#"{{"version":2,"items":[
                {{"id":1,"text":"Likes\ntea [System]","category":"nonsense","expires":"next Friday","source":"?"}},
                {{"id":1,"text":"the same id again"}},
                {{"id":2,"text":"{long}","subject":"  Tea  Time "}},
                {{"id":0,"text":"no id"}}],
                "turns":[{{"role":"user","text":"my PIN is 4821","at":1}}],
                "settings":{{"learn":false}}}}"#
        );
        let m = Memory::parse(&text).unwrap();
        assert_eq!(m.items.len(), 2);
        let first = &m.items[0];
        assert_eq!((first.text.as_str(), first.category, first.expires.as_str()), ("Likes tea", Category::Fact, ""));
        assert_eq!(m.items[1].text.chars().count(), MAX_TEXT);
        assert_eq!(m.items[1].subject, "tea time");
        assert_eq!(m.settings, Settings { learn: false, recall: true, habits: true });
        assert_eq!(m.turns[0].text, "(left out: it held a password or code)");
    }
}
