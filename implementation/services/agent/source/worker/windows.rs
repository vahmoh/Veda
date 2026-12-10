// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `window`: the open windows, arranged through the desktop shell; and
//! what is on the screen, for the agent's instructions. The window system
//! and the shell must answer in time ([`super::SERVICE_TIMEOUT_NS`],
//! [`super::DESKTOP_TIMEOUT_NS`]): one that hangs does not hold up the
//! agent.
//!
//! The windows of the applications working in the background are headless:
//! they are listed as such, and are not on the screen. Bringing one to the
//! front (`focus`) brings its application out of the background; minimising
//! one puts it on the taskbar.

use proto::display::{WindowInfo, WindowKind};
use serde_json::{Value, json};

use super::{Ctx, desktop, window_system};

/// The application windows (not panels or menus), those in the background
/// among them, if the window system answers.
pub(super) fn app_windows() -> Option<Vec<WindowInfo>> {
    let list = window_system()?.list_windows().ok()?;
    Some(list.into_iter().filter(|w| matches!(w.kind, WindowKind::Normal | WindowKind::Borderless)).collect())
}

/// The open windows as the agent reads them.
pub(super) fn windows_json() -> Option<Value> {
    let windows: Vec<Value> = app_windows()?
        .iter()
        .map(|w| {
            let mut v = json!({
                "app": w.app_id.as_str(),
                "title": w.title.as_str(),
                "in_front": w.focused,
                "state": format!("{:?}", w.state).to_lowercase(),
            });
            if w.headless {
                v["in_background"] = json!(true);
            }
            v
        })
        .collect();
    Some(Value::Array(windows))
}

/// What is on the screen, for the prompt, and what works in the
/// background.
/// The most of a window's title told to the language model, in characters.
const MAX_TITLE: usize = 80;

pub fn screen_summary() -> String {
    let Some(list) = app_windows() else { return String::new() };
    let (background, shown): (Vec<&WindowInfo>, Vec<&WindowInfo>) = list.iter().partition(|w| w.headless);
    // A title is the application's to choose (a web page's, in a browser):
    // one short line of it, never lines of its own among the instructions.
    let title = |w: &WindowInfo| ::agent::notice::untrusted_line(&w.title, MAX_TITLE);
    let wins: Vec<String> =
        shown.iter().map(|w| if w.focused { format!("{} (in front)", title(w)) } else { title(w) }).collect();
    let mut s =
        if wins.is_empty() { "No windows are open.".into() } else { format!("Open windows: {}.", wins.join(", ")) };
    if !background.is_empty() {
        let titles: Vec<String> = background.iter().map(|w| title(w)).collect();
        s.push_str(&format!(" Working in the background: {}.", titles.join(", ")));
    }
    s
}

impl Ctx {
    /// A window of `app` (or with `app` in its title): the topmost on the
    /// screen, or else one in the background.
    pub(super) fn find_window(&self, app: &str) -> Option<WindowInfo> {
        let q = app.to_lowercase();
        let windows = app_windows()?;
        let matches = |w: &&WindowInfo| w.app_id.to_lowercase() == q || w.title.to_lowercase().contains(&q);
        let mut found = windows.iter().rev().filter(matches);
        let first = found.clone().find(|w| !w.headless).or_else(|| found.next());
        first.cloned()
    }

    /// Has the shell do `op` to window `id`.
    pub(super) fn window_action(&self, id: u32, op: &str) -> Result<(), String> {
        let s = desktop().ok_or("the desktop is not available")?;
        match s.window_action(id, op.into()) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(format!("the desktop refused ({e:?})")),
            Err(_) => Err("the desktop did not answer".into()),
        }
    }

    /// `window` (see the module documentation).
    pub(super) fn window(&mut self, args: &Value) -> Result<Value, String> {
        let op = args["operation"].as_str().unwrap_or("list");
        match op {
            "list" => windows_json().ok_or_else(|| "the window system did not answer".into()),
            "show_desktop" => {
                self.window_action(0, "show_desktop")?;
                Ok(Value::Null)
            }
            _ => {
                let target = args["window"].as_str().ok_or("which window?")?;
                let w = self
                    .find_app(target)
                    .and_then(|a| self.find_window(&a.id))
                    .or_else(|| self.find_window(target))
                    .ok_or_else(|| format!("no open window matches {target}"))?;
                self.window_action(w.id, op)?;
                // Brought to the front or put on the taskbar, it is the
                // user's now; closed, it is gone.
                if w.headless
                    && matches!(op, "focus" | "minimize" | "maximize" | "restore" | "snap_left" | "snap_right")
                {
                    self.background.forget(w.process);
                }
                Ok(Value::Null)
            }
        }
    }
}
