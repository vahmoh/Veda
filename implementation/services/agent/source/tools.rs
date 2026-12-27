// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The functions the language model may call, and how much each can affect
//! the user.
//!
//! The list is fixed for a conversation, and applications are reached
//! through it: `use_app` runs any action an application offers (its
//! actions are listed in the prompt and by `app_actions`), so applications
//! started later, or written later, need no new functions. An application
//! that is not open runs its actions in the background unless they are for
//! the user to see, or the call asks to show it (`show`; see
//! [`crate::background`]).
//!
//! [`definitions`] gives the list of functions. What a call is given is
//! read first ([`checked_call`], [`checked_args`]), and one with arguments
//! that are missing or make no sense is refused before anything is asked or
//! done. [`risk`] classifies a call of a system function (its [`Risk`], the
//! protocol's); actions of applications carry their own risk, in what an
//! application says it offers, which [`sanitize`] bounds before anything
//! uses it.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

pub use proto::agent::Risk;
use proto::agent::{ActionSpec, AppAgentInfo, ParamSpec, Presentation, Preview};
use serde::Serialize;
use serde_json::{Value, json};

use crate::notice;

/// A parameter for [`function`].
pub struct P<'a> {
    pub name: &'a str,
    pub kind: &'a str,
    pub description: &'a str,
    pub required: bool,
    pub choices: &'a [&'a str],
}

/// A required parameter.
pub const fn req<'a>(name: &'a str, kind: &'a str, description: &'a str) -> P<'a> {
    P { name, kind, description, required: true, choices: &[] }
}

/// An optional parameter.
pub const fn opt<'a>(name: &'a str, kind: &'a str, description: &'a str) -> P<'a> {
    P { name, kind, description, required: false, choices: &[] }
}

/// A string parameter with fixed choices.
pub const fn choice<'a>(name: &'a str, description: &'a str, required: bool, choices: &'a [&'a str]) -> P<'a> {
    P { name, kind: "string", description, required, choices }
}

/// The JSON schema of a list of parameters.
pub fn schema(params: &[P]) -> Value {
    let mut props = serde_json::Map::new();
    let mut required = Vec::new();
    for p in params {
        let kind = match p.kind {
            "integer" | "number" | "boolean" | "object" | "array" => p.kind,
            _ => "string",
        };
        let mut s = json!({ "type": kind, "description": p.description });
        // Lists are lists of text (file names, paths).
        if kind == "array" {
            s["items"] = json!({ "type": "string" });
        }
        if !p.choices.is_empty() {
            s["enum"] = json!(p.choices.iter().map(|c| Value::from(*c)).collect::<Vec<_>>());
        }
        props.insert(p.name.into(), s);
        if p.required {
            required.push(Value::from(p.name));
        }
    }
    json!({ "type": "object", "properties": props, "required": required })
}

/// One function definition.
pub fn function(name: &str, description: &str, params: &[P]) -> Value {
    json!({ "name": name, "description": description, "parameters": schema(params) })
}

/// Names of the system functions.
pub mod names {
    pub const GET_STATUS: &str = "get_status";
    pub const LIST_APPS: &str = "list_apps";
    pub const OPEN_APP: &str = "open_app";
    pub const APP_ACTIONS: &str = "app_actions";
    pub const USE_APP: &str = "use_app";
    pub const READ_APP: &str = "read_app";
    pub const WINDOW: &str = "window";
    pub const FILES: &str = "files";
    pub const LOOK_AT_PICTURES: &str = "look_at_pictures";
    pub const VOLUME: &str = "volume";
    pub const WIFI: &str = "wifi";
    pub const BLUETOOTH: &str = "bluetooth";
    pub const WALLPAPER: &str = "wallpaper";
    pub const NOTIFY: &str = "notify";
    pub const TIMER: &str = "timer";
    pub const MEMORY: &str = "memory";
    pub const SYSTEM: &str = "system";
    pub const TASKS: &str = "tasks";
    pub const END_CONVERSATION: &str = "end_conversation";
}

/// The functions as a model is offered them: all of them, but for what
/// only a model that `sees` can use.
pub fn offered(sees: bool) -> Vec<Value> {
    let mut all = definitions();
    all.retain(|d| sees || d["name"] != names::LOOK_AT_PICTURES);
    all
}

/// The functions offered to the language model.
pub fn definitions() -> Vec<Value> {
    use names::*;
    alloc::vec![
        // First, where a small language model finds it: listed last, the
        // default one asked the memory function to "end_conversation"
        // instead, every time, so that the conversation went on.
        function(
            END_CONVERSATION,
            "Ends the conversation after your reply, when the user says goodbye or clearly has finished. You stay \
             available: the user wakes you by saying your name.",
            &[]
        ),
        function(
            GET_STATUS,
            "The current date and time, the open windows and which one is in front, volume, network/Wi-Fi status, and \
             Bluetooth (the device the sound plays on).",
            &[]
        ),
        function(LIST_APPS, "The installed applications, whether they are running, and what each can do.", &[]),
        function(
            OPEN_APP,
            "Opens an application on the screen, or brings it to the front if it is already open (from the background \
             too). Optionally opens a file in it.",
            &[
                req("app", "string", "Application id or name, e.g. \"editor\" or \"Music\""),
                opt("file", "string", "A file to open, e.g. \"~/Documents/notes.txt\"")
            ]
        ),
        function(
            APP_ACTIONS,
            "Lists the actions an application offers, with their parameters (starts the app in the background if \
             needed).",
            &[req("app", "string", "Application id or name")]
        ),
        function(
            USE_APP,
            "Runs an action of an application (see the application list in your instructions or app_actions). Starts \
             the app if needed, in the background unless the action is for the user to see or show is set.",
            &[
                req("app", "string", "Application id or name"),
                req("action", "string", "The action's name"),
                opt("arguments", "object", "The action's arguments as an object"),
                opt(
                    "show",
                    "boolean",
                    "true when the user wants to see the application (they asked to open it, see it or watch it \
                     work): it comes to the front. Otherwise it may work in the background, which the user can \
                     watch in your window"
                ),
            ]
        ),
        function(
            READ_APP,
            "Describes what an open application shows right now (document, selection, playing track, page...), \
             also one working in the background.",
            &[req("app", "string", "Application id or name")]
        ),
        function(
            WINDOW,
            "Arranges windows: lists them, brings one to the front, minimises, maximises, restores, closes, snaps it to half of the screen, or shows the desktop.",
            &[
                choice(
                    "operation",
                    "What to do",
                    true,
                    &[
                        "list",
                        "focus",
                        "minimize",
                        "maximize",
                        "restore",
                        "close",
                        "snap_left",
                        "snap_right",
                        "show_desktop"
                    ]
                ),
                opt("window", "string", "The window's application or title (not needed for list and show_desktop)"),
            ]
        ),
        function(
            FILES,
            "Works with the user's files under ~ (the home folder: Documents, Pictures, Music, Videos, Desktop). Paths may start with ~. \
             delete moves items to the Trash, from where restore puts them back until empty_trash deletes them for good.",
            &[
                choice(
                    "operation",
                    "What to do",
                    true,
                    &[
                        "list",
                        "find",
                        "info",
                        "read",
                        "write",
                        "append",
                        "create_folder",
                        "copy",
                        "move",
                        "rename",
                        "delete",
                        "list_trash",
                        "restore",
                        "empty_trash"
                    ]
                ),
                opt(
                    "path",
                    "string",
                    "The file or folder (for find: the folder to search, default ~; for restore: where the item was \
                     deleted from, or its name in the Trash; not needed for list_trash and empty_trash)"
                ),
                opt(
                    "to",
                    "string",
                    "Destination for copy, move and rename: a new path, or a folder to put the item in (a bare \
                     name renames it where it is); nothing that exists is replaced"
                ),
                opt("text", "string", "Content for write and append; what to look for with find"),
            ]
        ),
        function(
            LOOK_AT_PICTURES,
            "Shows you pictures among the user's files (PNG, JPEG, BMP or QOI), so that you see them yourself: to \
             describe, compare or choose among them, or to read what is written in one. Up to 8 at once; one alone \
             is shown larger. The user's own are in the Photos application, where they see them as you do: \
             show_library there, and read_app says their names.",
            &[req("pictures", "string", "Their paths, one per line, e.g. \"~/Pictures/Lighthouse.jpg\"")]
        ),
        function(
            VOLUME,
            "Changes or reports the sound volume.",
            &[
                opt("level", "integer", "Volume 0-100"),
                opt("change", "integer", "Change by this many points, e.g. 10 or -10"),
                opt("mute", "boolean", "Mute or unmute")
            ]
        ),
        function(
            WIFI,
            "Wi-Fi: status, networks in range, joining or leaving a network, turning the radio on or off.",
            &[
                choice("operation", "What to do", true, &["status", "scan", "connect", "disconnect", "on", "off"]),
                opt("network", "string", "Network name for connect"),
                opt("password", "string", "Password for connect, if the user gave one"),
            ]
        ),
        function(
            BLUETOOTH,
            "Bluetooth: status, the paired devices and those nearby (scan), connecting or disconnecting a paired \
             device (connected headphones and speakers play the computer's sound), pairing with a device the user \
             has put in pairing mode, turning Bluetooth on or off. A pairing that shows a code is confirmed by the \
             user in Settings.",
            &[
                choice(
                    "operation",
                    "What to do",
                    true,
                    &["status", "scan", "connect", "disconnect", "pair", "on", "off"]
                ),
                opt("device", "string", "The device's name, for connect, disconnect and pair"),
            ]
        ),
        function(
            WALLPAPER,
            "Changes the desktop wallpaper: sets the picture the user names, switches to the next, or lists what \
             there is, when they ask.",
            &[
                choice("operation", "What to do", true, &["list", "set", "next"]),
                opt("picture", "string", "For set: the picture's name as the user says it, e.g. \"dunes\", or a path")
            ]
        ),
        function(
            NOTIFY,
            "Shows a notification on the screen (for things the user should see later, not for normal replies).",
            &[req("title", "string", "Short title"), req("text", "string", "The message")]
        ),
        function(
            TIMER,
            "Timers and reminders: when one is due you will be told and should tell the user.",
            &[
                choice("operation", "What to do", true, &["set", "list", "cancel"]),
                opt("seconds", "integer", "For set: due in this many seconds"),
                opt("at", "string", "For set: due at this local time today or tomorrow, \"HH:MM\" (24-hour)"),
                opt("label", "string", "What it is for"),
                opt("id", "integer", "For cancel"),
            ]
        ),
        function(
            MEMORY,
            "Your long-term memory of the user. remember: keep one lasting thing the user plainly told you about \
             themselves or their life (who they are, the people in it, likes and dislikes, how they want things \
             done, plans), or asked you to remember, as a short note about them (\"Ships on Saturdays\", \"Sister \
             Anna lives in Leeds\"); never a guess, never what matters only to this conversation, never a \
             password, code or card number. When something you remember changes, update it by its id instead. \
             search: look up what you may know about the user, before you say you do not know something about \
             them. forget: by id, or by what it is about; forgetting several things at once, or \
             everything (forget_all), needs the user's approval. pause and resume: stop and start learning, when \
             the user asks.",
            &[
                choice(
                    "operation",
                    "What to do",
                    true,
                    &["remember", "update", "search", "forget", "forget_all", "pause", "resume"]
                ),
                opt(
                    "text",
                    "string",
                    "For remember and update: the memory, a short note about the user, without \"they\" or \"the \
                     user\". For search: what to look for. For forget: what it is about, if you have no id"
                ),
                choice(
                    "category",
                    "For remember and update: identity (who they are, their work, where they live), person (people \
                     and pets in their life), preference (likes and dislikes), instruction (how they want you to do \
                     things), plan (something coming up) or fact (anything else)",
                    false,
                    &["identity", "person", "preference", "instruction", "plan", "fact"]
                ),
                opt(
                    "subject",
                    "string",
                    "For remember: a short name for what it is about, the same as a memory it changes (\"home \
                     city\", \"coffee\", \"sister Anna\")"
                ),
                opt(
                    "expires",
                    "string",
                    "For a plan: its last day, \"YYYY-MM-DD\", worked out from what the user said, or your best \
                     guess. A plan needs it"
                ),
                opt("asked", "boolean", "For remember: true if the user asked you to remember it"),
                opt(
                    "sensitive",
                    "boolean",
                    "For remember: true if it is about health, beliefs, sexuality, money or the like"
                ),
                opt("id", "integer", "For update and forget: the memory's id"),
            ]
        ),
        function(
            SYSTEM,
            "System information, locking the screen (you stop listening until it is unlocked), restarting or shutting \
             down the computer, and switching between Agentic Mode (the screen is your conversation with the user \
             and what you do) and Desktop Mode (the traditional desktop, where you assist from your window).",
            &[choice(
                "operation",
                "What to do",
                true,
                &["info", "lock", "restart", "shutdown", "agentic_mode", "desktop_mode"]
            )]
        ),
        function(
            TASKS,
            "Running programs: list them with their memory and CPU use, or end one that misbehaves.",
            &[
                choice("operation", "What to do", true, &["list", "end"]),
                opt("name", "string", "For end: the program's name"),
                opt("id", "integer", "For end: the program's id from list, when several have the name")
            ]
        ),
    ]
}

/// The risk of a call of a system function (`exists` tells whether a path
/// exists, to tell creating a file from overwriting one). A call of the
/// memory function's `forget` is classified once it names its facts by id
/// ([`crate::memory::Memory::pin_forget`]).
pub fn risk(name: &str, args: &Value, exists: &dyn Fn(&str) -> bool) -> Risk {
    let op = args["operation"].as_str().unwrap_or("");
    match name {
        names::FILES => match op {
            // What is deleted can be restored from the Trash, until the
            // Trash is emptied.
            "delete" => Risk::Sensitive,
            "empty_trash" => Risk::Destructive,
            // Only writing replaces what is there: copies, moves and renames
            // never do (the file system refuses a destination that exists),
            // and moving back undoes them; none takes anything out of the
            // home folder, where alone it is kept
            // (`crate::files::destination`).
            "write" if args["path"].as_str().is_some_and(exists) => Risk::Sensitive,
            _ => Risk::Routine,
        },
        names::WIFI if matches!(op, "disconnect" | "off") => Risk::Sensitive,
        // A device paired may connect to the computer from then on.
        names::BLUETOOTH if matches!(op, "off" | "pair") => Risk::Sensitive,
        names::MEMORY if op == "forget_all" => Risk::Destructive,
        names::MEMORY if op == "forget" && forget_ids(args).len() > 1 => Risk::Destructive,
        // What the agent keeps after reading words from outside might be
        // theirs, not the user's (`reads_outside`); and learning again is
        // the user's to decide, as is stopping, unless their words asked
        // for it (`crate::memory::calls::pin`).
        names::MEMORY if matches!(op, "remember" | "update") && args["outside"].as_bool() == Some(true) => {
            Risk::Sensitive
        }
        names::MEMORY if op == "resume" => Risk::Sensitive,
        names::MEMORY if op == "pause" && args["asked"].as_bool() != Some(true) => Risk::Sensitive,
        names::SYSTEM if matches!(op, "restart" | "shutdown") => Risk::Destructive,
        names::TASKS if op == "end" => Risk::Destructive,
        _ => Risk::Routine,
    }
}

/// The ids of the facts a `forget` names.
pub fn forget_ids(args: &Value) -> Vec<u64> {
    match (args["id"].as_u64(), args["ids"].as_array()) {
        (Some(id), _) => alloc::vec![id],
        (None, Some(ids)) => ids.iter().filter_map(Value::as_u64).collect(),
        (None, None) => Vec::new(),
    }
}

/// Whether the user may allow an operation of a system function for good
/// ("always allow"): only sensitive ones can be, as destructive ones ask
/// every time and routine ones never ask. Judged as the riskiest form of
/// the call (the file it writes exists). Never what the memory keeps: each
/// such memory is the user's to allow.
pub fn may_always_allow(name: &str, operation: &str) -> bool {
    is_system(name)
        && name != names::MEMORY
        && risk(name, &json!({ "operation": operation, "path": "~" }), &|_| true) == Risk::Sensitive
}

/// Whether a call may run in a conversation in which the user has not
/// spoken yet (one that a due reminder or another notice started): nothing
/// that would wake the agent again by itself, so that what a notice says
/// cannot keep the agent waking up with its microphone open; and nothing
/// that teaches the memory, which keeps only what the user says.
pub fn allowed_unattended(name: &str, args: &Value) -> bool {
    let op = args["operation"].as_str().unwrap_or("");
    match name {
        names::TIMER => op != "set",
        names::MEMORY => !matches!(op, "remember" | "update" | "resume"),
        _ => true,
    }
}

/// Whether a call's result brings words from outside the system into the
/// conversation: what files, applications, networks and devices say, which
/// anyone may have written. A memory the agent keeps after such words asks
/// the user first ([`risk`]). A function this does not know may.
pub fn reads_outside(name: &str, args: &Value) -> bool {
    let op = args["operation"].as_str().unwrap_or("");
    match name {
        names::FILES => matches!(op, "read" | "list" | "find" | "info" | "list_trash"),
        // A picture may hold words, as a file does.
        names::LOOK_AT_PICTURES => true,
        names::WINDOW | names::TASKS | names::WALLPAPER => op == "list",
        names::WIFI | names::BLUETOOTH => matches!(op, "status" | "scan"),
        names::GET_STATUS | names::LIST_APPS | names::APP_ACTIONS | names::READ_APP | names::USE_APP => true,
        names::OPEN_APP
        | names::VOLUME
        | names::NOTIFY
        | names::TIMER
        | names::MEMORY
        | names::SYSTEM
        | names::END_CONVERSATION => false,
        _ => true,
    }
}

/// Whether a call may change something (anything but looking): what such
/// a call did matters to the conversation even after the user moved on.
/// An application's action may always change something.
pub fn changes_something(name: &str, args: &Value) -> bool {
    let op = args["operation"].as_str().unwrap_or("");
    match name {
        names::GET_STATUS | names::LIST_APPS | names::APP_ACTIONS | names::READ_APP => false,
        names::LOOK_AT_PICTURES => false,
        names::FILES => !matches!(op, "list" | "find" | "info" | "read" | "list_trash"),
        names::WINDOW => op != "list",
        names::VOLUME => ["level", "change", "mute"].iter().any(|k| !args[k].is_null()),
        names::WIFI => !matches!(op, "status" | "scan"),
        names::BLUETOOTH => !matches!(op, "status" | "scan"),
        names::WALLPAPER => op != "list",
        names::TIMER => op != "list",
        names::MEMORY => op != "search",
        // Switching modes changes what the screen shows, and nothing else.
        names::SYSTEM => op != "info",
        names::TASKS => op != "list",
        _ => true,
    }
}

/// How an action reads in an approval request: (action, detail).
pub fn describe(name: &str, args: &Value) -> (String, String) {
    let op = args["operation"].as_str().unwrap_or("");
    let path = args["path"].as_str().unwrap_or("");
    let quoted = |p: &str| alloc::format!("\u{201c}{}\u{201d}", p.rsplit('/').next().unwrap_or(p));
    match (name, op) {
        (names::FILES, "delete") => (
            alloc::format!("Move {} to the Trash", quoted(path)),
            alloc::format!("{path} can be restored from the Trash until it is emptied."),
        ),
        (names::FILES, "empty_trash") => {
            ("Empty the Trash".into(), "Everything in the Trash will be deleted for good.".into())
        }
        (names::FILES, "write") => (
            alloc::format!("Replace {}", quoted(path)),
            alloc::format!("The current contents of {path} will be overwritten."),
        ),
        (names::MEMORY, "forget") => {
            let facts: Vec<&str> =
                args["facts"].as_array().map(|f| f.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            (
                if facts.len() == 1 {
                    "Forget something it knows about you".into()
                } else {
                    alloc::format!("Forget {} things it knows about you", facts.len())
                },
                alloc::format!("It will forget: {}.", list(&facts, 400)),
            )
        }
        (names::WIFI, "off") => {
            ("Turn Wi-Fi off".into(), "The computer may lose its Internet connection, and the agent with it.".into())
        }
        (names::WIFI, "disconnect") => (
            "Disconnect from Wi-Fi".into(),
            "The computer may lose its Internet connection, and the agent with it.".into(),
        ),
        (names::BLUETOOTH, "off") => (
            "Turn Bluetooth off".into(),
            "Headphones and other Bluetooth devices disconnect; the sound moves to the speakers.".into(),
        ),
        (names::BLUETOOTH, "pair") => (
            alloc::format!("Pair with {}", quoted(args["device"].as_str().unwrap_or("a device"))),
            "Once paired, it may connect to this computer whenever it is nearby.".into(),
        ),
        (names::MEMORY, "forget_all") => {
            ("Forget everything".into(), "Everything the agent remembers about you will be erased.".into())
        }
        (names::MEMORY, "remember" | "update") => {
            let text = args["text"].as_str().unwrap_or("");
            let was = args["was"].as_str().unwrap_or("");
            let mut detail = if was.is_empty() || was == text {
                alloc::format!("It will remember: \u{201c}{text}\u{201d}.")
            } else {
                alloc::format!("\u{201c}{was}\u{201d} becomes \u{201c}{text}\u{201d}.")
            };
            if args["outside"].as_bool() == Some(true) {
                detail.push_str(
                    " It asks because it read words from a file or an application in this conversation, and these \
                     are not words you said.",
                );
            }
            let action =
                if was.is_empty() { "Remember something about you" } else { "Change something it knows about you" };
            (action.into(), detail)
        }
        (names::MEMORY, "resume") => {
            ("Learn about you again".into(), "It will remember what you tell it from now on.".into())
        }
        (names::MEMORY, "pause") => {
            ("Stop learning about you".into(), "It will keep nothing new about you until learning is on again.".into())
        }
        (names::SYSTEM, "restart") => {
            ("Restart the computer".into(), "Unsaved work in open applications will be lost.".into())
        }
        (names::SYSTEM, "shutdown") => {
            ("Shut down the computer".into(), "Unsaved work in open applications will be lost.".into())
        }
        (names::TASKS, "end") => (
            match (args["name"].as_str(), args["id"].as_u64()) {
                (Some(n), Some(id)) => alloc::format!("End {n} (id {id})"),
                (Some(n), None) => alloc::format!("End {n}"),
                (None, Some(id)) => alloc::format!("End program {id}"),
                (None, None) => "End a program".into(),
            },
            "The program stops at once; unsaved work in it is lost.".into(),
        ),
        _ => (name.replace('_', " "), args.to_string()),
    }
}

/// Items quoted and listed within about `max` characters, with a count of
/// those that do not fit.
fn list(items: &[&str], max: usize) -> String {
    let mut out = String::new();
    for (i, item) in items.iter().enumerate() {
        let quoted = format!("\u{201c}{item}\u{201d}");
        if i > 0 && out.chars().count() + quoted.chars().count() > max {
            out.push_str(&format!(" and {} more", items.len() - i));
            break;
        }
        if i > 0 {
            out.push_str("; ");
        }
        out.push_str(&quoted);
    }
    out
}

/// The arguments `args` of a call as its parameters (`schema`:
/// [`schema`], [`action_schema`]) declare them, each of its kind: what an
/// approval shows, and what the function or the application is then given.
/// Language models write a number as text now and then, or a list as lines,
/// and leave blank what they do not say: that is read as it is meant.
///
/// What cannot be read is refused, as are an argument there is none of and
/// a missing one that is required. Passed over, an argument stands for its
/// default, which may do more than the call says: empty the whole Trash,
/// say, for one item of it. (A function that takes no arguments does the
/// one thing it does, whatever it is given.)
pub fn checked_args(schema: &Value, args: &Value) -> Result<Value, String> {
    let nothing = serde_json::Map::new();
    let given = match args {
        Value::Null => &nothing,
        Value::Object(given) => given,
        _ => return Err("the arguments must be an object".into()),
    };
    let declared = schema["properties"].as_object().unwrap_or(&nothing);
    let mut kept = serde_json::Map::new();
    for (name, value) in given.iter().filter(|_| !declared.is_empty()) {
        let Some(param) = declared.get(name) else {
            let names: Vec<&str> = declared.keys().map(String::as_str).collect();
            return Err(format!("there is no argument called {name}; there are: {}", names.join(", ")));
        };
        match as_kind(param["type"].as_str().unwrap_or("string"), value) {
            Ok(Some(value)) => {
                kept.insert(name.clone(), value);
            }
            Ok(None) => {}
            Err(what) => return Err(format!("the argument {name} must be {what}")),
        }
    }
    let required = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str);
    for name in required {
        if !kept.contains_key(name) {
            let what = declared[name]["description"].as_str().unwrap_or("");
            return Err(format!("the argument {name} is missing: {what}"));
        }
    }
    Ok(Value::Object(kept))
}

/// `value` as an argument of the JSON schema type `kind`; none if it says
/// nothing (`null`, or blank text for anything but text). An error says
/// what it must be.
fn as_kind(kind: &str, value: &Value) -> Result<Option<Value>, &'static str> {
    let text = value.as_str().map(str::trim);
    if value.is_null() || (kind != "string" && text == Some("")) {
        return Ok(None);
    }
    // What the text says, as JSON would (a number, an object); a number in
    // other ways too (`+10`, `.5`).
    let parsed = || text.and_then(|t| serde_json::from_str::<Value>(t).ok());
    let said = || text.and_then(|t| t.parse::<f64>().ok()).filter(|f| f.is_finite()).map(Value::from);
    let number = || {
        if value.is_number() { Some(value.clone()) } else { parsed().filter(Value::is_number).or_else(said) }
    };
    let list =
        |items: &[Value]| -> Option<Vec<String>> { items.iter().map(|i| i.as_str().map(String::from)).collect() };
    let (read, what) = match kind {
        "integer" => (number().and_then(|n| whole(&n)), "a whole number"),
        "number" => (number(), "a number"),
        "boolean" => {
            let said = match text {
                Some("true" | "yes") => Some(true),
                Some("false" | "no") => Some(false),
                _ => value.as_bool(),
            };
            (said.map(Value::from), "true or false")
        }
        "object" => {
            (if value.is_object() { Some(value.clone()) } else { parsed().filter(Value::is_object) }, "an object")
        }
        "array" => {
            let items = match value {
                Value::Array(items) => list(items),
                _ => text.map(|t| t.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()),
            };
            (items.map(Value::from), "a list of text")
        }
        // A list of text is one item per line, as where an action takes
        // names or paths.
        _ => {
            let said = match value {
                Value::Array(items) => list(items).map(|items| items.join("\n")),
                Value::Number(n) => Some(n.to_string()),
                _ => value.as_str().map(String::from),
            };
            (said.map(Value::from), "text")
        }
    };
    read.map(Some).ok_or(what)
}

/// Number `n` as a whole one, if it is one (`3.0` is).
fn whole(n: &Value) -> Option<Value> {
    if n.is_i64() || n.is_u64() {
        return Some(n.clone());
    }
    // Doubles hold every whole number up to this one.
    const EXACT: f64 = 9_007_199_254_740_992.0;
    let f = n.as_f64().filter(|f| (-EXACT..=EXACT).contains(f))?;
    ((f as i64) as f64 == f).then(|| Value::from(f as i64))
}

/// What a call of a system function cannot do without, besides what its
/// parameters say, which are those of all its operations: of each list, one
/// argument.
fn needed(name: &str, operation: &str) -> &'static [&'static [&'static str]] {
    match (name, operation) {
        (names::FILES, "write" | "append") => &[&["path"], &["text"]],
        (names::FILES, "copy" | "move" | "rename") => &[&["path"], &["to"]],
        (names::FILES, "create_folder" | "delete" | "restore") => &[&["path"]],
        (names::WIFI, "connect") => &[&["network"]],
        (names::BLUETOOTH, "connect" | "disconnect" | "pair") => &[&["device"]],
        (names::TASKS, "end") => &[&["name", "id"]],
        _ => &[],
    }
}

/// The arguments `args` of a call of the system function `name`, read
/// ([`checked_args`]), with all that what it asks for needs.
pub fn checked_call(name: &str, args: &Value) -> Result<Value, String> {
    let Some(function) = definitions().into_iter().find(|d| d["name"].as_str() == Some(name)) else {
        return Err(format!("there is no function called {name}"));
    };
    let args = checked_args(&function["parameters"], args)?;
    let operation = args["operation"].as_str().unwrap_or("");
    match needed(name, operation).iter().find(|any| any.iter().all(|arg| args[*arg].is_null())) {
        Some(any) => Err(format!("{operation} needs {}", any.join(" or "))),
        None => Ok(args),
    }
}

/// Arguments of an application's action as they read in an approval
/// request: `name: value; …`, lists item by item, long values cut.
pub fn describe_args(args: &Value) -> String {
    /// The most of one argument shown.
    const MAX: usize = 160;
    let Some(m) = args.as_object() else { return String::new() };
    let parts: Vec<String> = m
        .iter()
        .map(|(k, v)| {
            // Lists (an array, or one item per line) show their items,
            // with a count of any that do not fit.
            let items: Vec<String> = match v {
                Value::Array(a) => a.iter().map(|x| x.as_str().map_or_else(|| x.to_string(), String::from)).collect(),
                Value::String(s) => s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect(),
                other => alloc::vec![other.to_string()],
            };
            let mut val = String::new();
            for (i, item) in items.iter().enumerate() {
                let sep = if i == 0 { "" } else { ", " };
                if val.chars().count() + sep.len() + item.chars().count() > MAX {
                    if i == 0 {
                        val = item.chars().take(MAX).collect::<String>() + "\u{2026}";
                    } else {
                        val.push_str(&format!(" and {} more", items.len() - i));
                    }
                    break;
                }
                val.push_str(sep);
                val.push_str(item);
            }
            format!("{k}: {val}")
        })
        .collect();
    parts.join("; ")
}

/// Limits of what an application may say about itself.
const MAX_ACTIONS: usize = 64;
const MAX_PARAMS: usize = 16;
const MAX_CHOICES: usize = 64;
const MAX_SUMMARY: usize = 600;
const MAX_DESCRIPTION: usize = 600;
const MAX_CHOICE: usize = 80;
const MAX_NAME: usize = 64;

/// A name of an action or parameter: a short word of letters, digits, `_`
/// and `-`.
fn is_identifier(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_NAME && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// What an application says it offers, made safe to use: any program can
/// register, and what it says reaches the user's approvals and the language
/// model. Texts become single lines of bounded length without the notices'
/// marker ([`notice::untrusted_line`]); actions and parameters keep only
/// plain names, each once, and their numbers are bounded.
pub fn sanitize(info: AppAgentInfo) -> AppAgentInfo {
    let mut actions: Vec<ActionSpec> = Vec::new();
    for a in info.actions {
        if actions.len() == MAX_ACTIONS {
            break;
        }
        if !is_identifier(&a.name) || actions.iter().any(|b| b.name == a.name) {
            continue;
        }
        let mut params: Vec<ParamSpec> = Vec::new();
        for p in a.params {
            if params.len() == MAX_PARAMS {
                break;
            }
            if !is_identifier(&p.name) || params.iter().any(|q| q.name == p.name) {
                continue;
            }
            params.push(ParamSpec {
                kind: if is_identifier(&p.kind) { p.kind } else { "string".into() },
                description: notice::untrusted_line(&p.description, MAX_DESCRIPTION),
                choices: p
                    .choices
                    .iter()
                    .take(MAX_CHOICES)
                    .map(|c| notice::untrusted_line(c, MAX_CHOICE))
                    .filter(|c| !c.is_empty())
                    .collect(),
                ..p
            });
        }
        actions.push(ActionSpec { description: notice::untrusted_line(&a.description, MAX_DESCRIPTION), params, ..a });
    }
    AppAgentInfo { summary: notice::untrusted_line(&info.summary, MAX_SUMMARY), actions, has_state: info.has_state }
}

/// The most of what a call would do that an application may have shown
/// (characters): what it runs or why it would not, and what it says will
/// happen.
const MAX_SHOWN: usize = 200;
const MAX_PREVIEW_TITLE: usize = 90;
/// The most places an application may say a call works in, and the
/// longest of them (bytes).
const MAX_WORK: usize = 16;
const MAX_WORK_PATH: usize = 512;

/// What an application says a call would do, made safe to show: single
/// lines of bounded length, as its other words ([`sanitize`]), and a risk
/// that is never less than `declared`, the action's own. Where it says
/// the call works is kept only if every place is an absolute path written
/// out in full ([`crate::policy::whole_path`]): what cannot be compared
/// with the folders the user trusts stands for no place at all.
pub fn sanitize_preview(preview: Preview, declared: Risk) -> Preview {
    let told = |p: &String| p.len() <= MAX_WORK_PATH && crate::policy::whole_path(p);
    let work = if preview.work.len() <= MAX_WORK && preview.work.iter().all(told) { preview.work } else { Vec::new() };
    Preview {
        title: notice::untrusted_line(&preview.title, MAX_PREVIEW_TITLE),
        shown: notice::untrusted_line(&preview.shown, MAX_SHOWN),
        beyond: preview.beyond,
        risk: preview.risk.max(declared),
        work,
        refused: notice::untrusted_line(&preview.refused, MAX_SHOWN),
    }
}

/// An application's actions for the language model (`app_actions`).
pub fn describe_actions(info: &AppAgentInfo) -> Value {
    let actions: Vec<Value> = info
        .actions
        .iter()
        .map(|a| {
            let mut v = json!({
                "name": a.name.as_str(),
                "description": a.description.as_str(),
                "parameters": action_schema(&a.params),
                "needs_approval": a.risk != Risk::Routine,
            });
            // What brings the application to the front for the user.
            if a.presentation == Presentation::Foreground {
                v["on_screen"] = json!(true);
            }
            v
        })
        .collect();
    json!({ "about": info.summary.as_str(), "actions": actions })
}

/// The JSON schema of an application action's parameters.
pub fn action_schema(params: &[ParamSpec]) -> Value {
    let p: Vec<P> = params
        .iter()
        .map(|p| P { name: &p.name, kind: &p.kind, description: &p.description, required: p.required, choices: &[] })
        .collect();
    let mut s = schema(&p);
    for p in params {
        if !p.choices.is_empty()
            && let Some(Value::Object(props)) = s.get_mut("properties")
            && let Some(prop) = props.get_mut(&p.name)
        {
            prop["enum"] = json!(p.choices.iter().map(|c| Value::from(c.as_str())).collect::<Vec<_>>());
        }
    }
    s
}

/// A one-line signature of an action for the prompt: `open_file(path, [line])`.
pub fn signature(name: &str, params: &[ParamSpec]) -> String {
    let args: Vec<String> =
        params.iter().map(|p| if p.required { p.name.clone() } else { alloc::format!("[{}]", p.name) }).collect();
    alloc::format!("{}({})", name, args.join(", "))
}

/// Whether `name` is one of the system functions.
pub fn is_system(name: &str) -> bool {
    definitions().iter().any(|d| d["name"].as_str() == Some(name))
}

/// What a call returns to the language model: whether it worked, then its
/// result or why it failed.
#[derive(Serialize)]
struct Outcome<'a> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
}

impl Outcome<'_> {
    fn text(&self) -> String {
        // Values and strings always serialize.
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// A string for the language model saying a call failed.
pub fn error(message: &str) -> String {
    Outcome { ok: false, result: None, error: Some(message) }.text()
}

/// A string for the language model with a successful result.
pub fn ok(result: Value) -> String {
    Outcome { ok: true, result: Some(&result).filter(|r| !r.is_null()), error: None }.text()
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/agent/tools/tests.rs"]
mod tests;
