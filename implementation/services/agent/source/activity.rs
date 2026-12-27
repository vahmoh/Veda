// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the agent does, in plain words: each function the language model
//! calls becomes a step the interface shows as it runs ([`crate::feed`]),
//! so that the user sees the work, not only hears its outcome.
//!
//! A step reads like an item on a list of things to do ("Open Photos",
//! "Write word_count.rs", "Set the volume to 40%"): a few words that are
//! true before, while and after it runs, with what it acts on beside it.
//! The words are written here; what they name comes from the call's
//! arguments, which the language model chose from whatever it was told (a
//! document, a web page): every such value is kept to one short line
//! without the notices' marker ([`notice::untrusted_line`]), so that
//! nothing in a call can pass for more than a name on the user's screen.
//!
//! A step may show what came of it ([`outcome`]): a sum and what it comes
//! to, what was remembered, the desktop's new picture. Those words too are
//! kept to a line, and an application's are shown as the application's.
//!
//! [`find_app`] is how an application named in a call is found among the
//! installed ones, for the step's application here and for the call itself
//! in the worker.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use proto::agent::{Shown, part};
use proto::init::AppInfo;
use serde_json::Value;

use crate::notice;
use crate::tools::names;

/// The most of a name, and of a step's detail, the interface is given.
const MAX_NAME: usize = 60;
const MAX_DETAIL: usize = 160;
/// The most of what a step shows of its outcome.
const MAX_SHOWN: usize = 120;
/// Under what was remembered: where it is.
pub const KEPT_HERE: &str = "Kept on this computer";

/// How a call shows in the conversation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Described {
    /// What it does ("Open Photos").
    pub title: String,
    /// What it acts on ("~/Documents/notes.txt"), if that says more.
    pub detail: String,
    /// The application it works in (its id), or empty.
    pub app: String,
    /// The part of the system that does it ([`part`]), where no
    /// application does and one is worth naming; else empty.
    pub part: String,
}

/// Whether a call shows as a step: all but the end of the conversation,
/// which is nothing done for the user.
pub fn shown(name: &str) -> bool {
    name != names::END_CONVERSATION
}

/// Finds an installed application by its id or name, as a call names it:
/// exactly (whatever the case), else by a name that holds what was asked
/// for or is held in it ("the editor" for Text Editor).
pub fn find_app<'a>(apps: &'a [AppInfo], query: &str) -> Option<&'a AppInfo> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    apps.iter()
        .find(|a| a.id.to_lowercase() == q || a.name.to_lowercase() == q)
        .or_else(|| apps.iter().find(|a| a.name.to_lowercase().contains(&q) || q.contains(&a.name.to_lowercase())))
}

/// A name from a call's arguments, as the interface may show it.
fn name(v: &Value) -> String {
    notice::untrusted_line(v.as_str().unwrap_or(""), MAX_NAME)
}

/// The last part of a path: the file or folder it names.
fn leaf(path: &str) -> String {
    let path = path.trim().trim_end_matches('/');
    let leaf = path.rsplit('/').next().unwrap_or(path);
    notice::untrusted_line(if leaf.is_empty() || leaf == "~" { "the home folder" } else { leaf }, MAX_NAME)
}

/// An action's name as words: `new_document` reads "New document".
pub fn humanize(identifier: &str) -> String {
    let words = identifier.replace(['_', '-'], " ");
    let mut chars = words.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// What an application's action acts on, if its arguments name it: the
/// first of the arguments that usually do.
fn subject(arguments: &Value) -> String {
    const TELLING: [&str; 10] =
        ["path", "file", "name", "title", "query", "url", "track", "picture", "command", "expression"];
    let Some(args) = arguments.as_object() else { return String::new() };
    TELLING
        .iter()
        .filter_map(|k| args.get(*k))
        .find_map(|v| match v {
            Value::String(s) if !s.trim().is_empty() => Some(notice::untrusted_line(s, MAX_DETAIL)),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .unwrap_or_default()
}

/// How the call of function `name` with `args` shows in the conversation.
/// `apps` are the installed applications, among which the one the call
/// names is looked up.
pub fn describe(name: &str, args: &Value, apps: &[AppInfo]) -> Described {
    let part = match name {
        names::FILES | names::LOOK_AT_PICTURES => part::FILES,
        names::VOLUME | names::WIFI | names::BLUETOOTH | names::WALLPAPER => part::SETTINGS,
        names::TIMER => part::TIMER,
        names::MEMORY => part::MEMORY,
        _ => "",
    };
    Described { part: part.into(), ..words(name, args, apps) }
}

/// What a call of function `name` that ended well shows under its step:
/// `result` is what it gave the language model.
pub fn outcome(name: &str, args: &Value, result: &Value) -> Shown {
    let op = args["operation"].as_str().unwrap_or("");
    let line = |v: &Value| notice::untrusted_line(v.as_str().unwrap_or(""), MAX_SHOWN);
    match (name, op) {
        // An application says what it came to in its own few words
        // (`summary` in what it answers): a sum, a conversion.
        (names::USE_APP, _) => match line(&result["summary"]) {
            text if text.is_empty() => Shown::Nothing {},
            text => Shown::Words { text, note: String::new() },
        },
        (names::MEMORY, "remember" | "update") if !result["remembered"].is_null() || !result["updated"].is_null() => {
            match line(&args["text"]) {
                text if text.is_empty() => Shown::Nothing {},
                text => Shown::Words { text, note: KEPT_HERE.into() },
            }
        }
        (names::WALLPAPER, "set" | "next") => match line(&result["wallpaper"]) {
            name if name.is_empty() => Shown::Nothing {},
            name => Shown::Wallpaper { name },
        },
        _ => Shown::Nothing {},
    }
}

/// The words of [`describe`], and the application.
fn words(name: &str, args: &Value, apps: &[AppInfo]) -> Described {
    let op = args["operation"].as_str().unwrap_or("");
    let path = args["path"].as_str().unwrap_or("");
    let shown_path = notice::untrusted_line(path, MAX_DETAIL);
    let plain = |title: &str| Described { title: title.into(), ..Described::default() };
    let with = |title: String, detail: String| Described { title, detail, ..Described::default() };
    let on_file = |verb: &str| with(format!("{verb} {}", leaf(path)), shown_path.clone());
    // The application a call names: its id and its name, or what the call
    // says where none is installed by that name.
    let app = || {
        let asked = args["app"].as_str().unwrap_or("");
        match find_app(apps, asked) {
            Some(a) => (a.id.clone(), notice::untrusted_line(&a.name, MAX_NAME)),
            None => (String::new(), self::name(&args["app"])),
        }
    };
    match name {
        names::GET_STATUS => plain("Check the computer"),
        names::LIST_APPS => plain("Look at the applications"),
        // An application the interface can show says its name there: the
        // step says what is done in it.
        names::OPEN_APP => {
            let (id, app) = app();
            let file = args["file"].as_str().unwrap_or("");
            let title = if id.is_empty() { format!("Open {app}") } else { String::from("Open") };
            Described { title, detail: notice::untrusted_line(file, MAX_DETAIL), app: id, part: String::new() }
        }
        names::APP_ACTIONS => {
            let (id, app) = app();
            let title =
                if id.is_empty() { format!("See what {app} can do") } else { String::from("See what it can do") };
            Described { title, detail: String::new(), app: id, part: String::new() }
        }
        names::READ_APP => {
            let (id, app) = app();
            let title = if id.is_empty() { format!("Read {app}") } else { String::from("Read what it shows") };
            Described { title, detail: String::new(), app: id, part: String::new() }
        }
        names::USE_APP => {
            let (id, app) = app();
            let action = humanize(&self::name(&args["action"]));
            let title = match (id.is_empty(), action.is_empty()) {
                (_, true) => format!("Use {app}"),
                (true, false) => format!("{app}: {action}"),
                (false, false) => action,
            };
            let arguments = match &args["arguments"] {
                Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
                other => other.clone(),
            };
            Described { title, detail: subject(&arguments), app: id, part: String::new() }
        }
        names::WINDOW => {
            let window = self::name(&args["window"]);
            let named = |verb: &str| {
                plain(&if window.is_empty() { format!("{verb} a window") } else { format!("{verb} {window}") })
            };
            match op {
                "list" => plain("Look at the windows"),
                "focus" => named("Show"),
                "minimize" => named("Minimise"),
                "maximize" => named("Maximise"),
                "restore" => named("Restore"),
                "close" => named("Close"),
                "snap_left" | "snap_right" => named("Snap"),
                "show_desktop" => plain("Show the desktop"),
                _ => plain("Arrange the windows"),
            }
        }
        names::FILES => match op {
            "list" => on_file("Look in"),
            "find" => {
                let what = self::name(&args["text"]);
                let folder = if path.is_empty() { String::from("the home folder") } else { leaf(path) };
                with(format!("Search {folder} for \u{201c}{what}\u{201d}"), shown_path)
            }
            "info" => on_file("Check"),
            "read" => on_file("Read"),
            "write" => on_file("Write"),
            "append" => on_file("Add to"),
            "create_folder" => on_file("Create the folder"),
            "copy" | "move" | "rename" => {
                let verb = humanize(op);
                let to = notice::untrusted_line(args["to"].as_str().unwrap_or(""), MAX_DETAIL);
                let detail = if to.is_empty() { shown_path } else { format!("{shown_path} \u{2192} {to}") };
                with(format!("{verb} {}", leaf(path)), detail)
            }
            "delete" => with(format!("Move {} to the Trash", leaf(path)), shown_path),
            "list_trash" => plain("Look in the Trash"),
            "restore" => with(format!("Restore {}", leaf(path)), shown_path),
            "empty_trash" => plain("Empty the Trash"),
            _ => plain("Work with files"),
        },
        names::LOOK_AT_PICTURES => {
            let named: Vec<&str> =
                args["pictures"].as_str().unwrap_or("").lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            match named[..] {
                [] => plain("Look at pictures"),
                [one] => with(format!("Look at {}", leaf(one)), notice::untrusted_line(one, MAX_DETAIL)),
                _ => plain(&format!("Look at {} pictures", named.len())),
            }
        }
        names::VOLUME => match (args["level"].as_i64(), args["change"].as_i64(), args["mute"].as_bool()) {
            (Some(level), _, _) => plain(&format!("Set the volume to {}%", level.clamp(0, 100))),
            (None, Some(change), _) if change < 0 => plain("Turn the volume down"),
            (None, Some(_), _) => plain("Turn the volume up"),
            (None, None, Some(true)) => plain("Mute the sound"),
            (None, None, Some(false)) => plain("Unmute the sound"),
            (None, None, None) => plain("Check the volume"),
        },
        names::WIFI => match op {
            "scan" => plain("Look for Wi-Fi networks"),
            "connect" => plain(&format!("Join {}", self::name(&args["network"]))),
            "disconnect" => plain("Disconnect from Wi-Fi"),
            "on" => plain("Turn Wi-Fi on"),
            "off" => plain("Turn Wi-Fi off"),
            _ => plain("Check Wi-Fi"),
        },
        names::BLUETOOTH => {
            let device = self::name(&args["device"]);
            match op {
                "scan" => plain("Look for Bluetooth devices"),
                "connect" => plain(&format!("Connect {device}")),
                "disconnect" => plain(&format!("Disconnect {device}")),
                "pair" => plain(&format!("Pair with {device}")),
                "on" => plain("Turn Bluetooth on"),
                "off" => plain("Turn Bluetooth off"),
                _ => plain("Check Bluetooth"),
            }
        }
        names::WALLPAPER => match op {
            "list" => plain("Look at the wallpapers"),
            "set" => with("Set the wallpaper".into(), leaf(args["picture"].as_str().unwrap_or(""))),
            _ => plain("Change the wallpaper"),
        },
        names::NOTIFY => {
            with("Post a notification".into(), notice::untrusted_line(args["title"].as_str().unwrap_or(""), MAX_DETAIL))
        }
        names::TIMER => match op {
            "set" => {
                let label = self::name(&args["label"]);
                let when = match (args["seconds"].as_u64(), args["at"].as_str()) {
                    (Some(s), _) => format!("in {}", duration(s)),
                    (None, Some(at)) => format!("at {}", notice::untrusted_line(at, 8)),
                    (None, None) => String::new(),
                };
                let detail = [label, when].into_iter().filter(|p| !p.is_empty()).collect::<alloc::vec::Vec<_>>();
                with("Set a timer".into(), detail.join(", "))
            }
            "cancel" => plain("Cancel a timer"),
            _ => plain("Check the timers"),
        },
        names::MEMORY => {
            let text = notice::untrusted_line(args["text"].as_str().unwrap_or(""), MAX_DETAIL);
            match op {
                "remember" => with("Remember".into(), text),
                "update" => with("Update".into(), text),
                "forget" => with("Forget".into(), text),
                "forget_all" => plain("Forget everything"),
                "pause" => plain("Pause learning"),
                "resume" => plain("Learn again"),
                _ => with("Recall".into(), text),
            }
        }
        names::SYSTEM => match op {
            "lock" => plain("Lock the screen"),
            "restart" => plain("Restart the computer"),
            "shutdown" => plain("Shut down the computer"),
            "agentic_mode" => plain("Switch to Agentic Mode"),
            "desktop_mode" => plain("Switch to Desktop Mode"),
            _ => plain("Check the system"),
        },
        names::TASKS => match op {
            "end" => plain(&format!("End {}", self::name(&args["name"]))),
            _ => plain("Look at the running programs"),
        },
        other => plain(&humanize(&notice::untrusted_line(other, MAX_NAME))),
    }
}

/// Why a step failed, as the interface may show it: one short line.
pub fn failure(error: &str) -> String {
    let line = notice::untrusted_line(error, MAX_DETAIL);
    if line.is_empty() { String::from("It did not work") } else { humanize(&line) }
}

/// A number of seconds as people say it: "45 seconds", "5 minutes", "2 hours".
fn duration(seconds: u64) -> String {
    let (n, unit) = match seconds {
        s if s < 90 => (s, "second"),
        s if s < 5400 => ((s + 30) / 60, "minute"),
        s => ((s + 1800) / 3600, "hour"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/agent/activity/tests.rs"]
mod tests;
