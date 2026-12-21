// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! When the agent must ask the user first.
//!
//! * [`Risk::Routine`] actions run without asking.
//! * [`Risk::Sensitive`] actions ask, unless the user chose "always allow"
//!   for that action ([`Permissions`]).
//! * [`Risk::Destructive`] actions always ask, but for one kind: a
//!   command line in the Terminal that only compiles and runs a folder's
//!   own programs, in a folder the user trusts ([`Permissions::trusts`]).
//!   The user names those folders in Settings; nothing the language
//!   model can call changes them.
//!
//! The decision is the agent service's, enforced before anything runs; the
//! language model cannot skip it.
//!
//! The permissions are stored with the agent's other state; what is read
//! back is checked like anything read from a file ([`known_key`]): only a
//! sensitive action the agent knows of can be allowed for good.

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use proto::agent::AppAgentInfo;
use serde_json::{Value, json};

use crate::files;
use crate::tools::{self, Risk};

/// The most folders the user may trust.
pub const MAX_TRUSTED: usize = 16;
/// The longest path of one (bytes).
const MAX_TRUSTED_PATH: usize = 512;
/// The one call whose work in a trusted folder is not asked about: a
/// command line in the system's Terminal, which says where the line
/// builds and which programs it starts. No other application is taken at
/// its word for that.
const PROJECT_WORK: (&str, &str) = ("terminal", "run_risky_command");

/// Whether `path` is absolute and written out in full: no empty part, no
/// `.` or `..`, no control character, and no `/` at its end. Only such
/// paths are compared with one another here.
pub fn whole_path(path: &str) -> bool {
    path.strip_prefix('/').is_some_and(|rest| {
        !rest.is_empty()
            && rest.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
            && !rest.chars().any(char::is_control)
    })
}

/// Whether the user may trust the folder at `path`: a [whole
/// path](whole_path) inside the home folder, which is not itself one.
pub fn trustable(path: &str) -> bool {
    path.len() <= MAX_TRUSTED_PATH
        && whole_path(path)
        && path != files::HOME
        && ::files::path::is_within(path, files::HOME)
}

/// The permission key of an action: `"files.write"`, `"editor.save"`.
pub fn key(app: &str, action: &str) -> String {
    alloc::format!("{app}.{action}")
}

/// Who acts for the system functions in permission keys
/// (`system.files.write`).
pub const SYSTEM: &str = "system";

/// Whether `key` names an action that can be allowed for good: a sensitive
/// operation of a system function, or a sensitive action that an
/// application (in `apps`, what each offers) describes.
pub fn known_key(key: &str, apps: &BTreeMap<String, AppAgentInfo>) -> bool {
    let Some((app, action)) = key.split_once('.') else { return false };
    if app == SYSTEM {
        return action.split_once('.').is_some_and(|(name, op)| tools::may_always_allow(name, op));
    }
    // An application's id may have dots of its own (`org.example.notes`):
    // the key is its id, a dot and the action's name.
    apps.iter().filter(|(id, _)| !reserved(id)).any(|(id, info)| {
        let action = key.strip_prefix(id.as_str()).and_then(|rest| rest.strip_prefix('.'));
        action.is_some_and(|action| info.actions.iter().any(|a| a.name == action && a.risk == Risk::Sensitive))
    })
}

/// Whether the application id `id` is one no application's actions are kept
/// under: [`SYSTEM`] itself or a name within it (`system.files`). Its
/// permission keys would be the system functions' own (`system.files` and
/// `write` make `system.files.write`), so that allowing the one for good
/// would allow the other; the agent offers nothing of such an application.
pub fn reserved(id: &str) -> bool {
    id.strip_prefix(SYSTEM).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// How often one process may offer the agent its abilities
/// (`register_app`). An application registers once, and again only after
/// the agent service restarted; any program may register, and each
/// registration costs the agent a question to the program and may rewrite
/// the catalogue of applications, so a process registering again and again
/// is refused for the rest of a window. Processes are told apart by their
/// id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationLimit {
    max: u32,
    window_ns: u64,
    /// By process: when its window began, and its registrations in it.
    seen: BTreeMap<u64, (u64, u32)>,
}

impl RegistrationLimit {
    /// At most `max` registrations of one process in `window_ns`.
    pub fn new(max: u32, window_ns: u64) -> RegistrationLimit {
        RegistrationLimit { max, window_ns, seen: BTreeMap::new() }
    }

    /// Whether process `koid` may register at `now` (counted if so).
    pub fn admit(&mut self, koid: u64, now: u64) -> bool {
        // Windows that are over are forgotten, which bounds what is kept.
        let window = self.window_ns;
        self.seen.retain(|_, (start, _)| now.saturating_sub(*start) < window);
        let (_, count) = self.seen.entry(koid).or_insert((now, 0));
        if *count >= self.max {
            return false;
        }
        *count += 1;
        true
    }
}

/// Actions the user always allows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Permissions {
    /// Key to label ("Files: replace files").
    always: BTreeMap<String, String>,
    /// The folders the user trusts ([`trustable`] paths, in order).
    trusted: Vec<String>,
}

impl Permissions {
    pub fn new() -> Permissions {
        Permissions::default()
    }

    /// Whether running the action needs the user's approval.
    pub fn needs_approval(&self, key: &str, risk: Risk) -> bool {
        match risk {
            Risk::Routine => false,
            Risk::Sensitive => !self.always.contains_key(key),
            Risk::Destructive => true,
        }
    }

    /// Remembers "always allow" (only sensitive actions can be).
    pub fn allow_always(&mut self, key: &str, label: &str, risk: Risk) -> bool {
        if risk != Risk::Sensitive || key.is_empty() || key.len() > 120 {
            return false;
        }
        self.always.insert(key.to_string(), label.chars().take(120).collect());
        true
    }

    pub fn revoke(&mut self, key: &str) -> bool {
        self.always.remove(key).is_some()
    }

    /// (key, label) of every permission.
    pub fn list(&self) -> Vec<(String, String)> {
        self.always.iter().map(|(k, l)| (k.clone(), l.clone())).collect()
    }

    /// The folders the user trusts.
    pub fn trusted(&self) -> &[String] {
        &self.trusted
    }

    /// Trusts the folder at `path`; false for one that cannot be trusted
    /// ([`trustable`]) or with [`MAX_TRUSTED`] trusted already.
    pub fn trust(&mut self, path: &str) -> bool {
        if !trustable(path) {
            return false;
        }
        match self.trusted.binary_search_by(|t| t.as_str().cmp(path)) {
            Ok(_) => true,
            Err(_) if self.trusted.len() >= MAX_TRUSTED => false,
            Err(at) => {
                self.trusted.insert(at, path.to_string());
                true
            }
        }
    }

    /// No longer trusts the folder at `path`; false if it was not.
    pub fn distrust(&mut self, path: &str) -> bool {
        let before = self.trusted.len();
        self.trusted.retain(|t| t != path);
        self.trusted.len() != before
    }

    /// Whether the call with permission key `key` need not be asked
    /// about, although it is destructive: it is a command line in the
    /// Terminal whose `work` (where it builds, the programs it starts) is
    /// all in folders the user trusts. A call that says nothing of where
    /// it works is never such.
    pub fn trusts(&self, key: &str, work: &[String]) -> bool {
        key == self::key(PROJECT_WORK.0, PROJECT_WORK.1)
            && !work.is_empty()
            && work
                .iter()
                .all(|place| whole_path(place) && self.trusted.iter().any(|t| ::files::path::is_within(place, t)))
    }

    /// The permissions as stored: indented JSON.
    pub fn to_json(&self) -> String {
        let items: Vec<Value> =
            self.always.iter().map(|(k, l)| json!({ "key": k.as_str(), "label": l.as_str() })).collect();
        // Strings always serialize.
        serde_json::to_string_pretty(&json!({ "always": items, "trusted": self.trusted })).unwrap_or_default()
    }

    /// Reads stored permissions, keeping those whose key `known` accepts
    /// (see [`known_key`]).
    pub fn from_json(text: &str, known: &dyn Fn(&str) -> bool) -> Permissions {
        let mut p = Permissions::new();
        if let Ok(v) = serde_json::from_str::<Value>(text)
            && let Some(items) = v["always"].as_array()
        {
            for i in items {
                if let Some(k) = i["key"].as_str().filter(|k| known(k)) {
                    p.allow_always(k, i["label"].as_str().unwrap_or(k), Risk::Sensitive);
                }
            }
        }
        if let Ok(v) = serde_json::from_str::<Value>(text)
            && let Some(folders) = v["trusted"].as_array()
        {
            for folder in folders.iter().filter_map(Value::as_str) {
                p.trust(folder);
            }
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    fn no_application_shares_the_system_functions_permissions() {
        use proto::agent::ActionSpec;
        assert!(reserved("system") && reserved("system.files") && reserved("system.files.more"));
        assert!(!reserved("systems") && !reserved("files") && !reserved("org.system.files"));
        let action = |name: &str| ActionSpec {
            previews: false,
            name: name.into(),
            description: String::new(),
            params: alloc::vec![],
            risk: Risk::Sensitive,
            presentation: proto::agent::Presentation::Background,
        };
        let info =
            |name: &str| AppAgentInfo { summary: String::new(), actions: alloc::vec![action(name)], has_state: false };
        let mut apps = BTreeMap::new();
        apps.insert("system.files".to_string(), info("erase"));
        apps.insert("org.example.notes".to_string(), info("send"));
        // An application's action is not allowed for good under the
        // system's name, whatever it calls itself; one with dots in its id
        // is, under its own.
        assert!(!known_key("system.files.erase", &apps));
        assert!(known_key("org.example.notes.send", &apps));
        assert!(!known_key("org.example.notes.other", &apps) && !known_key("org.example", &apps));
        assert_eq!(key("org.example.notes", "send"), "org.example.notes.send");
    }

    #[test]
    fn decides_by_risk_and_permission() {
        let mut p = Permissions::new();
        let k = key("files", "write");
        assert!(!p.needs_approval(&k, Risk::Routine));
        assert!(p.needs_approval(&k, Risk::Sensitive));
        assert!(p.needs_approval(&k, Risk::Destructive));
        assert!(p.allow_always(&k, "Files: replace files", Risk::Sensitive));
        assert!(!p.needs_approval(&k, Risk::Sensitive));
        // Destructive actions can never be allowed for good.
        assert!(!p.allow_always("files.delete", "x", Risk::Destructive));
        assert!(p.needs_approval("files.delete", Risk::Destructive));
        let back = Permissions::from_json(&p.to_json(), &|_| true);
        assert_eq!(back, p);
        assert!(p.revoke(&k));
        assert!(p.needs_approval(&k, Risk::Sensitive));
        assert_eq!(Permissions::from_json("nonsense", &|_| true), Permissions::new());
    }

    #[test]
    fn work_in_a_trusted_folder_is_not_asked_about() {
        let run = key("terminal", "run_risky_command");
        let work = |places: &[&str]| places.iter().map(|p| p.to_string()).collect::<Vec<String>>();
        let wc = "/home/user/Projects/wc";
        let mut p = Permissions::new();
        assert!(!p.trusts(&run, &work(&[wc])));
        assert!(p.trust(wc) && p.trust(wc));
        assert_eq!(p.trusted(), [wc]);
        // The folder itself and what is in it, however deep.
        assert!(p.trusts(&run, &work(&[wc])));
        assert!(p.trusts(&run, &work(&[wc, "/home/user/Projects/wc/wc", "/home/user/Projects/wc/build/tests/all"])));
        // One place outside it, a folder whose name only starts like it,
        // the folder above it.
        assert!(!p.trusts(&run, &work(&[wc, "/home/user/Downloads/tool"])));
        assert!(!p.trusts(&run, &work(&["/home/user/Projects/wc-old/wc"])));
        assert!(!p.trusts(&run, &work(&["/home/user/Projects"])));
        // Nothing said of where it works, or not in full.
        assert!(!p.trusts(&run, &[]));
        assert!(!p.trusts(&run, &work(&["/home/user/Projects/wc/../../Downloads/tool"])));
        assert!(!p.trusts(&run, &work(&["Projects/wc/wc"])));
        // No other call, whatever it says: not the Terminal's standing
        // consent, not another application's, not a system function.
        for other in [key("terminal", "run_command"), key("editor", "run_risky_command"), "system.files.delete".into()]
        {
            assert!(!p.trusts(&other, &work(&[wc])), "{other}");
        }
        // It is kept, and read back.
        assert_eq!(Permissions::from_json(&p.to_json(), &|_| true), p);
        assert!(p.distrust(wc) && !p.distrust(wc));
        assert!(!p.trusts(&run, &work(&[wc])));
    }

    #[test]
    fn only_a_folder_in_the_home_folder_can_be_trusted() {
        let mut p = Permissions::new();
        let long = format!("/home/user/{}", "x".repeat(MAX_TRUSTED_PATH));
        for folder in [
            "/home/user",
            "/home",
            "/",
            "/tmp/build",
            "/system/bin",
            "/home/other/wc",
            "/home/.private/agent",
            "/home/user/../other",
            "/home/user/Projects/",
            "/home/user//Projects",
            "Projects/wc",
            "~/Projects/wc",
            "",
            long.as_str(),
        ] {
            assert!(!p.trust(folder), "{folder}");
        }
        // What is read from the file is checked the same way, and no more
        // are kept than may be trusted.
        let planted = r#"{"trusted": ["/", "/home/user", "/home/user/a", 7, "/home/user/a", "/tmp"]}"#;
        assert_eq!(Permissions::from_json(planted, &|_| true).trusted(), ["/home/user/a"]);
        for i in 0..MAX_TRUSTED {
            assert!(p.trust(&format!("/home/user/p{i:02}")));
        }
        assert!(!p.trust("/home/user/one-more"));
        assert_eq!(p.trusted().len(), MAX_TRUSTED);
    }

    #[test]
    fn a_process_registering_again_and_again_is_refused() {
        const MIN: u64 = 60_000_000_000;
        let mut l = RegistrationLimit::new(3, MIN);
        assert!(l.admit(7, 0) && l.admit(7, 1) && l.admit(7, 2));
        assert!(!l.admit(7, 3) && !l.admit(7, MIN - 1));
        // Others are not held up, and a new window starts afresh.
        assert!(l.admit(8, 4));
        assert!(l.admit(7, MIN) && l.admit(7, MIN + 1));
        // Over windows are forgotten.
        assert!(l.admit(9, 10 * MIN));
        assert_eq!(l.seen.len(), 1);
    }

    #[test]
    fn only_known_sensitive_actions_are_read_back() {
        use proto::agent::ActionSpec;
        let action = |name: &str, risk| ActionSpec {
            previews: false,
            name: name.into(),
            description: String::new(),
            params: alloc::vec![],
            risk,
            presentation: proto::agent::Presentation::Background,
        };
        let mut apps = BTreeMap::new();
        apps.insert(
            "terminal".to_string(),
            AppAgentInfo {
                summary: String::new(),
                actions: alloc::vec![action("run_command", Risk::Sensitive), action("clear", Risk::Routine)],
                has_state: true,
            },
        );
        apps.insert(
            "task-manager".to_string(),
            AppAgentInfo {
                summary: String::new(),
                actions: alloc::vec![action("end_task", Risk::Destructive)],
                has_state: true,
            },
        );
        assert!(known_key("terminal.run_command", &apps));
        assert!(known_key("system.files.write", &apps) && known_key("system.wifi.off", &apps));
        for k in [
            "terminal.clear",
            "task-manager.end_task",
            "editor.save",
            "system.files.empty_trash",
            "system.system.shutdown",
            "system.memory.forget_all",
            "system.nonsense.write",
            "system.files",
            "nonsense",
            "",
        ] {
            assert!(!known_key(k, &apps), "{k}");
        }
        // A planted file allows nothing it should not.
        let planted = r#"{"always":[{"key":"terminal.run_command","label":"Terminal"},
            {"key":"task-manager.end_task","label":"End tasks"},{"key":"system.files.empty_trash","label":"Empty"},
            {"key":"anything.at_all","label":"x"}]}"#;
        let p = Permissions::from_json(planted, &|k| known_key(k, &apps));
        assert_eq!(p.list(), alloc::vec![("terminal.run_command".to_string(), "Terminal".to_string())]);
    }
}
