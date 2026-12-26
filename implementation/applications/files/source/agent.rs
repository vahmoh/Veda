// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Files for the voice agent: what the window shows (the folder and its
//! items, the selection, how they are listed, open dialogs) and what it does
//! (showing folders, opening, selecting and filtering items, making folders,
//! renaming, moving, copying, packing into an archive, writing checksums,
//! moving to the Trash, restoring from it and emptying it), through the
//! same operations as the mouse and the keyboard.
//!
//! Renaming, moving, copying and deleting wait for the user's consent, so
//! they may run minutes after the agent asked for them. They name their
//! items by full path (a bare name would mean whichever folder is shown by
//! then), every item is looked up again when the action runs, and they only
//! change items in the home folder or in `/tmp`. Deleting moves items to the
//! Trash; only emptying the Trash (or deleting items in it) destroys them,
//! and that is asked every time. They put nothing where the user could not
//! (the Trash, the system image): the same checks as the mouse's refuse it.
//!
//! Packing and checksums make one new file, in the home folder or in
//! `/tmp`, under a name nothing has, and change nothing else: they run at
//! once, as making a folder does. They too name their items by full path.
//!
//! The operations run on Files' operations thread, as the user's do: an
//! action waits for its operation a few seconds, and an operation that
//! takes longer goes on, the state saying how far it is.

use files::format::{format_time, human_size};
use files::kind::{EDITOR, FileKind, default_app, file_kind, kind_name};
use files::path::{extension, file_name, file_stem, is_within, join, parent, resolve};
use files::{home, trash};
use ui::agent::{
    self, Action, AppAgentInfo, Risk, Value, arg_bool, arg_list, arg_opt_list, arg_opt_str, arg_path, arg_str, clip,
    json, show_path,
};

use crate::ops::{Finished, Outcome};
use crate::{Dialog, Entry, Files, Props, Rename, SortKey, ViewMode, items, location, space_text};

/// The most items of a folder (or of a list in a result) the agent gets at
/// once.
const MAX_ITEMS: usize = 60;
/// The other place, besides the home folder, where the agent may change
/// items.
const TMP: &str = "/tmp";
/// The most of a list of checksums in a result (bytes): some forty
/// files' lines.
const MAX_SUMS: usize = 4000;
/// How long an action waits for the file operation it started.
const OPERATION_WAIT_NS: u64 = 8_000_000_000;

pub fn info() -> AppAgentInfo {
    agent::info(
        "The file manager: it shows the folders and files of the computer and opens them, makes folders, and \
         renames, moves, copies and deletes files and folders, packs them into a .zip archive and writes their \
         SHA-256 checksums. Deleted items go to the Trash, from where they can be restored until the Trash is \
         emptied.",
        vec![
            Action::new("open_folder", "Shows a folder (given a file, shows its folder with the file selected)")
                .param(
                    "path",
                    "string",
                    "The folder, such as ~/Pictures, ~ for the home folder, /tmp, or Trash for what was deleted",
                    true,
                )
                .foreground()
                .build(),
            Action::new(
                "go",
                "Goes back or forward through the folders shown before, or up to the folder containing this one",
            )
            .choice("to", "Where to go", true, &["back", "forward", "up"])
            .build(),
            Action::new(
                "open",
                "Opens an item: a folder is shown, a file opens in its app (pictures in Photos, text in the Text \
                 Editor, music in Music); programs are not started",
            )
            .param("item", "string", "A name in the folder shown, or a path", true)
            .param("in_text_editor", "boolean", "Open the file in the Text Editor, whatever its type", false)
            .foreground()
            .build(),
            Action::new("select", "Selects items of the folder shown by name, or all of them, or none")
                .param("names", "string", "Names of items in the folder shown, one per line (none if not given)", false)
                .param("all", "boolean", "Select every item shown instead", false)
                .build(),
            Action::new(
                "search",
                "Shows only the items of the folder shown whose names contain a text (subfolders are not searched)",
            )
            .param("text", "string", "Part of a name; empty shows every item again", true)
            .build(),
            Action::new("view", "Changes how the items are listed")
                .choice("layout", "A detailed list, or icons with thumbnails of pictures", false, &["list", "icons"])
                .choice(
                    "sort_by",
                    "What to sort by: names and types go A to Z, sizes and dates largest and newest first, unless \
                     'order' says otherwise",
                    false,
                    &["name", "size", "type", "date"],
                )
                .choice("order", "The sort order", false, &["ascending", "descending"])
                .param("show_hidden", "boolean", "Also show hidden items (names starting with a dot)", false)
                .foreground()
                .build(),
            Action::new("new_folder", "Makes a new folder and selects it")
                .param("name", "string", "The folder's name", true)
                .param("in", "string", "The folder to make it in (the folder shown by default)", false)
                .build(),
            Action::new(
                "properties",
                "Shows an item's properties and returns them: its type, size (for a folder, of everything in it) \
                 and when it was changed",
            )
            .param("item", "string", "A name in the folder shown, or a path (the folder shown if not given)", false)
            .build(),
            Action::new("rename", "Renames a file or folder")
                .param("path", "string", "The item's full path, such as ~/Documents/notes.txt", true)
                .param("new_name", "string", "The new name alone, such as ideas.txt (nothing is ever replaced)", true)
                .risk(Risk::Sensitive)
                .build(),
            Action::new("move", "Moves items into another folder")
                .param("paths", "string", "The items' full paths, one per line", true)
                .param(
                    "to",
                    "string",
                    "The folder, such as ~/Documents; an item whose name is taken there gets a new one, such as \
                     \"notes (2).txt\"",
                    true,
                )
                .risk(Risk::Sensitive)
                .build(),
            Action::new("copy", "Copies items into another folder")
                .param("paths", "string", "The items' full paths, one per line", true)
                .param(
                    "to",
                    "string",
                    "The folder, such as ~/Documents; a copy whose name is taken there gets a new one, such as \
                     \"notes (2).txt\"",
                    true,
                )
                .risk(Risk::Sensitive)
                .build(),
            Action::new(
                "pack",
                "Packs files and folders into a new .zip archive (a folder with all that is in it); nothing is ever \
                 replaced",
            )
            .param("paths", "string", "The items' full paths, one per line", true)
            .param(
                "name",
                "string",
                "The archive's name, such as hello-0.1.0.zip (after the one item, or Archive.zip, if not given)",
                false,
            )
            .param("in", "string", "The folder to make it in (the first item's folder by default)", false)
            .build(),
            Action::new(
                "checksums",
                "Writes the SHA-256 checksums of files to a new list called SHA256SUMS in their folder, as sha256sum \
                 writes and checks them, and gives the list",
            )
            .param(
                "paths",
                "string",
                "The full paths of items of one folder, one per line (of a folder among them: every file in it)",
                true,
            )
            .build(),
            Action::new("delete", "Moves files or folders to the Trash")
                .param(
                    "paths",
                    "string",
                    "The items' full paths, one per line. A folder goes with everything in it; restore brings them \
                     back until the Trash is emptied.",
                    true,
                )
                .risk(Risk::Sensitive)
                .build(),
            Action::new("restore", "Puts items in the Trash back where they were deleted from (the Trash is shown)")
                .param(
                    "names",
                    "string",
                    "The items' names as the Trash lists them, or the paths they were deleted from, one per line",
                    true,
                )
                .build(),
            Action::new(
                "empty_trash",
                "Deletes the named items in the Trash for good, or everything in it if none are named",
            )
            .param(
                "names",
                "string",
                "The items' names as the Trash lists them, one per line; if not given, the whole Trash is emptied. \
                 Nothing deleted so can be restored.",
                false,
            )
            .risk(Risk::Destructive)
            .build(),
        ],
    )
}

/// How an item's size reads in the list ("1.2 MiB", "3 items").
fn size_text(e: &Entry) -> String {
    match (e.is_dir, e.size) {
        (true, 0) => "empty".into(),
        (true, n) => items(n as usize),
        (false, n) => human_size(n),
    }
}

/// The names of the selected items, in the order shown.
fn selected_names(f: &Files) -> Vec<&str> {
    let mut names: Vec<&str> =
        f.view.iter().map(|&i| f.entries[i].name.as_str()).filter(|n| f.selected.contains(*n)).collect();
    // Selected items the search hides come last.
    for n in &f.selected {
        if !names.contains(&n.as_str()) {
            names.push(n);
        }
    }
    names.truncate(MAX_ITEMS);
    names
}

fn sort_name(key: SortKey) -> &'static str {
    match key {
        SortKey::Name => "name",
        SortKey::Size => "size",
        SortKey::Kind => "type",
        SortKey::Modified => "date",
    }
}

/// What the Properties dialog says.
fn properties(p: &Props) -> Value {
    json!({
        "name": p.name.as_str(),
        "path": show_path(&p.path),
        "kind": p.kind.as_str(),
        "link_to": p.leads_to.as_deref(),
        "size": p.size.as_str(),
        "contains": p.contents.as_deref(),
        "modified": p.modified.as_str(),
        "read_only": p.read_only,
    })
}

/// A folder as the agent hears of it: `~/Documents`, or `Trash` and
/// `Trash/Trips` for the Trash and a folder in it.
fn place(path: &str) -> String {
    match path.strip_prefix(trash::files()) {
        Some("") => "Trash".into(),
        Some(rest) if rest.starts_with('/') => format!("Trash{rest}"),
        _ => show_path(path),
    }
}

/// The dialog in front of the window.
fn dialog(d: &Dialog) -> Value {
    match d {
        Dialog::ConfirmDelete { paths, .. } => json!({
            "asks_to_delete_for_good": paths.iter().take(MAX_ITEMS).map(|p| place(p)).collect::<Vec<_>>(),
        }),
        Dialog::ConfirmEmpty(n) => json!({ "asks_to_empty_trash": format!("{} in the Trash", items(*n)) }),
        Dialog::NoRoomInTrash(paths) => json!({
            "asks_to_delete_for_good": paths.iter().take(MAX_ITEMS).map(|p| show_path(p)).collect::<Vec<_>>(),
            "because": "there is not enough free space to keep them in the Trash",
        }),
        Dialog::Error { title, message } => json!({ "error": title.as_str(), "message": clip(message, 600).0 }),
        Dialog::Properties(p) => json!({ "properties": properties(p) }),
        Dialog::OpenUnknown(path) => json!({ "no_app_for": show_path(path) }),
    }
}

pub fn state(f: &Files) -> Value {
    let trash_root = f.trash_root();
    let listed: Vec<Value> = f
        .view
        .iter()
        .take(MAX_ITEMS)
        .map(|&i| {
            let e = &f.entries[i];
            let name = e.shown_name();
            let mut item = json!({
                "name": name,
                "kind": kind_name(name, e.is_dir, e.program),
                "size": size_text(e),
            });
            if !trash_root {
                item["modified"] = json!(format_time(e.modified));
            } else {
                // The Trash lists what was deleted, from where and when.
                if name != e.name {
                    item["name_in_trash"] = json!(e.name.as_str());
                }
                item["deleted_from"] = json!(if e.origin.is_some() { location(e) } else { "not known".into() });
                item["deleted"] = json!(format_time(e.deleted));
            }
            item
        })
        .collect();
    let mut v = json!({
        "folder": place(&f.cwd),
        "items": listed,
        "item_count": f.view.len(),
        "selected": selected_names(f),
        "layout": if f.mode == ViewMode::List { "list" } else { "icons" },
        "sort_by": sort_name(f.sort),
        "order": if f.ascending { "ascending" } else { "descending" },
        "show_hidden": f.show_hidden,
        "can_go_back": !f.back.is_empty(),
        "can_go_forward": !f.forward.is_empty(),
    });
    if f.view.len() > MAX_ITEMS {
        v["items_cut_short"] = json!(true);
    }
    if !f.search.is_empty() {
        v["search"] = json!(f.search.as_str());
    }
    if let Some(e) = &f.list_error {
        v["error"] = json!(e.as_str());
    }
    if f.read_only() {
        v["read_only"] = json!(true);
    }
    if !trash_root {
        let n = f.trash_count();
        if n > 0 {
            v["in_trash"] = json!(items(n));
        }
    }
    if let Some(p) = f.worker.as_ref().and_then(|w| w.progress()) {
        v["working_on"] = json!({
            "doing": p.verb,
            "items_done": p.done,
            "of": p.total,
            "current": p.current.as_str(),
            "waiting_after_it": p.queued,
        });
    }
    if let Some(s) = &f.space {
        v["free_space"] = json!(space_text(s));
    }
    if let Some((paths, cut)) = &f.clipboard {
        let paths: Vec<String> = paths.iter().take(MAX_ITEMS).map(|p| show_path(p)).collect();
        v["clipboard"] = json!({ "paths": paths, "cut": *cut });
    }
    if let Some(r) = &f.rename {
        v["renaming"] = json!(r.original.as_str());
    }
    if let Some(d) = &f.dialog {
        v["dialog"] = json!(dialog(d));
    }
    v
}

/// A path in an action the user approves. Bare names are refused: they
/// would mean whichever folder is shown when the user answers. (As
/// `ui::agent::arg_path` resolves one argument, for an item of a list.)
fn explicit_path(p: &str, shown: &str) -> Result<String, String> {
    let p = p.trim();
    if !p.contains('/') && !p.starts_with('~') {
        return Err(format!("give the full path of \u{201c}{p}\u{201d}, such as {}", show_path(&join(shown, p))));
    }
    let path = resolve(home(), p);
    if is_within(&path, "/home/.private") {
        return Err("that location is private".into());
    }
    Ok(path)
}

/// Whether the agent may rename, move or delete `path`: items in the home
/// folder or in `/tmp`, not those folders themselves.
fn changeable(path: &str) -> bool {
    (is_within(path, home()) && path != home()) || (is_within(path, TMP) && path != TMP)
}

/// Whether the agent may move or copy items into the folder `dir`.
fn destination_allowed(dir: &str) -> bool {
    is_within(dir, home()) || is_within(dir, TMP)
}

/// Refuses what cannot be the name of one item.
fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("the name is empty".into());
    }
    if name.contains('/') || name == "." || name == ".." {
        return Err(format!("\u{201c}{name}\u{201d} is not a valid name: names cannot contain \u{201c}/\u{201d}"));
    }
    Ok(())
}

impl Files {
    /// The item of the current folder called `name`: exactly, else ignoring
    /// case, else ignoring case and extension (when only one item matches).
    fn find_name(&self, name: &str) -> Option<String> {
        if name.is_empty() {
            return None;
        }
        if let Some(e) = self.entries.iter().find(|e| e.name == name) {
            return Some(e.name.clone());
        }
        let lower = name.to_lowercase();
        let only = |found: Vec<&Entry>| if found.len() == 1 { Some(found[0].name.clone()) } else { None };
        only(self.entries.iter().filter(|e| e.name.to_lowercase() == lower).collect())
            .or_else(|| only(self.entries.iter().filter(|e| file_stem(&e.name).to_lowercase() == lower).collect()))
    }

    /// The name in the Trash (which is shown) of the item `wanted` names:
    /// its name there, the name it was deleted with (ignoring case, then
    /// also the extension), or the path it was deleted from. Of several
    /// items deleted with one name, the latest.
    fn trash_item(&self, wanted: &str) -> Result<String, String> {
        let w = wanted.trim();
        if let Some(e) = self.entries.iter().find(|e| e.name == w) {
            return Ok(e.name.clone());
        }
        let latest = |found: Vec<&Entry>| found.into_iter().max_by_key(|e| e.deleted).map(|e| e.name.clone());
        let lower = w.to_lowercase();
        let by_path = (w.contains('/') || w.starts_with('~')).then(|| resolve(home(), w));
        latest(self.entries.iter().filter(|e| e.origin.is_some() && e.origin == by_path).collect())
            .or_else(|| latest(self.entries.iter().filter(|e| e.shown_name().to_lowercase() == lower).collect()))
            .or_else(|| {
                let found: Vec<&Entry> =
                    self.entries.iter().filter(|e| file_stem(e.shown_name()).to_lowercase() == lower).collect();
                if found.len() == 1 { Some(found[0].name.clone()) } else { None }
            })
            .ok_or_else(|| format!("there is nothing called \u{201c}{w}\u{201d} in the Trash"))
    }

    /// The item an action names: a name in the current folder, or a path. It
    /// must exist.
    fn item_arg(&self, args: &Value, key: &str) -> Result<String, String> {
        let s = arg_str(args, key)?.trim();
        if s.contains('/') || s.starts_with('~') {
            let path = arg_path(args, key)?;
            return if self.fs.has_item(&path) { Ok(path) } else { Err(format!("there is no {}", show_path(&path))) };
        }
        self.find_name(s)
            .map(|n| self.path_of(&n))
            .ok_or_else(|| format!("there is nothing called \u{201c}{s}\u{201d} in {}", show_path(&self.cwd)))
    }

    /// An item an approved action works on: named by full path and still
    /// there; an item the action `changes` must also be the agent's to
    /// change.
    fn target(&self, p: &str, changes: bool) -> Result<String, String> {
        let path = explicit_path(p, &self.cwd)?;
        if changes && !changeable(&path) {
            return Err(format!(
                "{} cannot be changed: only items in the home folder or in /tmp can",
                show_path(&path)
            ));
        }
        if !self.fs.has_item(&path) {
            return Err(format!("there is no {} (nothing was changed)", show_path(&path)));
        }
        Ok(path)
    }

    /// The items of an approved action (see [`Files::target`]), one per
    /// line.
    fn targets(&self, args: &Value, key: &str, changes: bool) -> Result<Vec<String>, String> {
        let list =
            arg_list(args, key).map_err(|_| format!("which items? give their full paths in '{key}', one per line"))?;
        let mut paths = Vec::new();
        for p in &list {
            let path = self.target(p, changes)?;
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        Ok(paths)
    }

    /// The items an action reads to make a new file of (see
    /// [`Files::target`]): at least one, none of them in the Trash.
    fn sources(&self, args: &Value) -> Result<Vec<String>, String> {
        let paths = self.targets(args, "paths", false)?;
        if let Some(p) = paths.iter().find(|p| trash::contains(p)) {
            return Err(format!("{} is in the Trash: restore it first", place(p)));
        }
        if paths.is_empty() {
            return Err("which items? give their full paths in 'paths', one per line".into());
        }
        Ok(paths)
    }

    /// Shows the folder `dest`, where `what` is about to be made, if the
    /// agent may make it there.
    fn show_made_in(&mut self, dest: &str, what: &str) -> Result<(), String> {
        if !self.fs.is_dir(dest) {
            return Err(format!("there is no folder {}", show_path(dest)));
        }
        if !destination_allowed(dest) {
            return Err(format!("{what} can only be made in a folder in the home folder or in /tmp"));
        }
        if dest != self.cwd {
            self.show_folder(dest)?;
        }
        Ok(())
    }

    /// An error the last operation reported in a dialog becomes the agent's
    /// answer instead (the agent tells the user).
    fn failed(&mut self) -> Result<(), String> {
        match self.dialog.take() {
            Some(Dialog::Error { title, message }) => Err(format!("{title}: {}", message.replace('\n', "; "))),
            other => {
                self.dialog = other;
                Ok(())
            }
        }
    }

    /// Shows the folder `path` (a file: its folder, with the file selected).
    fn show_folder(&mut self, path: &str) -> Result<(), String> {
        if self.navigate(path, true) {
            return Ok(());
        }
        self.failed()?;
        Err(format!("{} could not be shown", show_path(path)))
    }

    /// Waits a while for the operation `id` started, and takes what the
    /// operations' thread finished: the operation's outcome, or `None` while
    /// it goes on.
    fn await_job(&mut self, id: u64) -> Option<Finished> {
        let done = self.worker.as_ref().is_some_and(|w| w.wait_for(id, runtime::time::now_ns() + OPERATION_WAIT_NS));
        let finished = self.collect_jobs();
        if !done {
            return None;
        }
        finished.into_iter().find(|f| f.id == id)
    }

    /// The answer for an operation that is still going on.
    fn still_working(&self, what: &str) -> Value {
        let mut v = json!({ "started": what, "still_working": true });
        if let Some(p) = self.worker.as_ref().and_then(|w| w.progress()) {
            v["items_done"] = json!(p.done);
            v["of"] = json!(p.total);
        }
        v["note"] = json!("it goes on in Files, which shows how far it is; the state says when it is done");
        v
    }

    /// Where the window is now, for results.
    fn location(&self) -> Value {
        let mut v = json!({ "showing": place(&self.cwd), "items": self.view.len() });
        let selected = selected_names(self);
        if !selected.is_empty() {
            v["selected"] = selected.into();
        }
        v
    }

    /// Selects the items called `names` with the cursor on the first, first
    /// showing hidden items or clearing the search if they hide any of them.
    fn select_names(&mut self, names: &[String]) {
        if names.iter().any(|n| n.starts_with('.')) {
            self.show_hidden = true;
        }
        let q = self.search.to_lowercase();
        if names.iter().any(|n| !n.to_lowercase().contains(&q)) {
            self.search.clear();
        }
        self.rebuild_view();
        self.selected = names.iter().cloned().collect();
        self.cursor = names.first().and_then(|n| self.view_index(n));
        self.anchor = self.cursor;
        self.reveal_cursor = true;
    }

    pub(crate) fn agent_invoke(&mut self, action: &str, args: &Value) -> Result<Value, String> {
        // Messages the agent's change would leave behind are closed first
        // (the agent acts for the user, who asked for something else).
        if matches!(self.dialog, Some(Dialog::Error { .. } | Dialog::Properties(_) | Dialog::OpenUnknown(_))) {
            self.dialog = None;
        }
        // The agent works with the folder as it is now, not as last listed.
        self.refresh();
        match action {
            "open_folder" => {
                // "Trash" (and "Trash/Trips") is the Trash; ~/Trash would be
                // a folder of that name.
                let raw = arg_str(args, "path")?.trim();
                let in_trash = raw.get(..5).is_some_and(|w| w.eq_ignore_ascii_case("trash"))
                    && (raw.len() == 5 || raw.as_bytes()[5] == b'/');
                let path = if in_trash {
                    let _ = trash::ensure(&self.fs);
                    resolve(trash::files(), raw[5..].trim_start_matches('/'))
                } else {
                    arg_path(args, "path")?
                };
                if !self.fs.has_item(&path) {
                    return Err(format!("there is no {}", place(&path)));
                }
                self.show_folder(&path)?;
                Ok(self.location())
            }
            "go" => {
                match arg_str(args, "to")? {
                    "back" if self.back.is_empty() => return Err("there is no folder to go back to".into()),
                    "back" => self.go_back(),
                    "forward" if self.forward.is_empty() => return Err("there is no folder to go forward to".into()),
                    "forward" => self.go_forward(),
                    "up" if self.cwd == "/" => {
                        return Err("this is the top of the computer: no folder contains it".into());
                    }
                    "up" if self.trash_root() => {
                        return Err("the Trash is a place of its own: no folder contains it".into());
                    }
                    "up" => self.go_up(),
                    other => return Err(format!("'to' cannot be {other}: say back, forward or up")),
                }
                self.failed()?;
                Ok(self.location())
            }
            "open" => {
                let path = self.item_arg(args, "item")?;
                let in_editor = arg_bool(args, "in_text_editor").unwrap_or(false);
                // An item of the folder shown is selected first, as by a
                // double click.
                if parent(&path) == self.cwd {
                    self.select_name(file_name(&path));
                }
                if self.is_folder(&path) {
                    if in_editor {
                        return Err(format!("{} is a folder", show_path(&path)));
                    }
                    self.show_folder(&path)?;
                    return Ok(self.location());
                }
                if in_editor {
                    self.launch(EDITOR.exe, vec![path.clone()]);
                    self.failed()?;
                    return Ok(json!({ "opened": show_path(&path), "with": EDITOR.id }));
                }
                // A program would start, and a program can do anything:
                // opening is routine, starting programs is not.
                let program = self.fs.stat(&path).is_ok_and(|st| file_kind(&path, st.executable) == FileKind::Program);
                if default_app(&path).is_none() && program {
                    return Err(format!(
                        "{} is a program, which Files does not start for the agent (applications open with open_app)",
                        show_path(&path)
                    ));
                }
                self.open_file(&path);
                if matches!(self.dialog, Some(Dialog::OpenUnknown(_))) {
                    self.dialog = None;
                    let ext = extension(&path);
                    let what = if ext.is_empty() { "this file".to_string() } else { format!(".{ext} files") };
                    return Err(format!(
                        "Veda has no app for {what}; if it is text, it can be opened with in_text_editor"
                    ));
                }
                self.failed()?;
                Ok(match default_app(&path) {
                    Some(app) => json!({ "opened": show_path(&path), "with": app.id }),
                    // An application's manifest.
                    None => json!({ "started": show_path(&path) }),
                })
            }
            "select" => {
                if arg_bool(args, "all") == Some(true) {
                    self.select_all();
                    return Ok(json!({ "selected": self.selected.len() }));
                }
                let mut names: Vec<String> = Vec::new();
                for wanted in arg_opt_list(args, "names")? {
                    let found = match self.find_name(&wanted) {
                        Some(n) => vec![n],
                        None => {
                            // Several names on one line, separated by commas.
                            let parts: Vec<Option<String>> =
                                wanted.split(',').map(|p| self.find_name(p.trim())).collect();
                            if parts.len() < 2 || parts.iter().any(Option::is_none) {
                                return Err(format!(
                                    "there is nothing called \u{201c}{wanted}\u{201d} in {}",
                                    show_path(&self.cwd)
                                ));
                            }
                            parts.into_iter().flatten().collect()
                        }
                    };
                    for n in found {
                        if !names.contains(&n) {
                            names.push(n);
                        }
                    }
                }
                self.select_names(&names);
                Ok(json!({ "selected": names }))
            }
            "search" => {
                self.search = arg_opt_str(args, "text").unwrap_or("").trim().to_string();
                self.rebuild_view();
                self.reset_scroll = true;
                let names: Vec<&str> =
                    self.view.iter().take(MAX_ITEMS).map(|&i| self.entries[i].name.as_str()).collect();
                Ok(json!({ "search": self.search.as_str(), "matches": self.view.len(), "names": names }))
            }
            "view" => {
                if let Some(layout) = arg_opt_str(args, "layout") {
                    self.mode = match layout {
                        "list" => ViewMode::List,
                        "icons" | "grid" => ViewMode::Grid,
                        other => return Err(format!("'layout' cannot be {other}: say list or icons")),
                    };
                    self.reveal_cursor = true;
                }
                if let Some(by) = arg_opt_str(args, "sort_by") {
                    let key = match by {
                        "name" => SortKey::Name,
                        "size" => SortKey::Size,
                        "type" | "kind" => SortKey::Kind,
                        "date" | "modified" => SortKey::Modified,
                        other => return Err(format!("'sort_by' cannot be {other}: say name, size, type or date")),
                    };
                    // As a click on a column heading does.
                    self.sort = key;
                    self.ascending = matches!(key, SortKey::Name | SortKey::Kind);
                }
                if let Some(order) = arg_opt_str(args, "order") {
                    self.ascending = match order {
                        "ascending" => true,
                        "descending" => false,
                        other => return Err(format!("'order' cannot be {other}: say ascending or descending")),
                    };
                }
                if let Some(hidden) = arg_bool(args, "show_hidden") {
                    self.show_hidden = hidden;
                }
                self.rebuild_view();
                Ok(json!({
                    "layout": if self.mode == ViewMode::List { "list" } else { "icons" },
                    "sort_by": sort_name(self.sort),
                    "order": if self.ascending { "ascending" } else { "descending" },
                    "show_hidden": self.show_hidden,
                }))
            }
            "new_folder" => {
                let name = arg_str(args, "name")?.trim();
                check_name(name)?;
                if arg_opt_str(args, "in").is_some() {
                    let dir = arg_path(args, "in")?;
                    if !self.fs.is_dir(&dir) {
                        return Err(format!("there is no folder {}", show_path(&dir)));
                    }
                    self.show_folder(&dir)?;
                }
                // Where the user could make one (not in the Trash, nor in
                // the system image).
                if !self.ensure_changeable("Can't create folder") {
                    self.failed()?;
                    return Err(format!("no folder can be made in {}", place(&self.cwd)));
                }
                let path = self.path_of(name);
                if self.fs.has_item(&path) {
                    return Err(format!(
                        "there is already an item called \u{201c}{name}\u{201d} in {}",
                        show_path(&self.cwd)
                    ));
                }
                self.rename = None;
                if !self.make_folder(name) {
                    self.failed()?;
                    return Err(format!("{} could not be made", show_path(&path)));
                }
                Ok(json!({ "created": show_path(&path) }))
            }
            "properties" => {
                let path = match arg_opt_str(args, "item") {
                    Some(_) => self.item_arg(args, "item")?,
                    None => self.cwd.clone(),
                };
                self.show_properties(&path);
                // A folder's size is measured first.
                if let Some(Dialog::Properties(Props { measuring: Some(job), .. })) = &self.dialog {
                    let job = *job;
                    self.await_job(job);
                }
                match &self.dialog {
                    Some(Dialog::Properties(p)) => Ok(properties(p)),
                    _ => Err(format!("the properties of {} could not be read", show_path(&path))),
                }
            }
            "rename" => {
                let path = self.target(arg_str(args, "path")?, true)?;
                let new = arg_str(args, "new_name")?.trim();
                check_name(new)?;
                let (dir, old) = (parent(&path).to_string(), file_name(&path).to_string());
                if new == old {
                    return Err(format!("it is already called {new}"));
                }
                let renamed = join(&dir, new);
                if self.fs.has_item(&renamed) {
                    return Err(format!(
                        "there is already an item called \u{201c}{new}\u{201d} in {}",
                        show_path(&dir)
                    ));
                }
                // Renamed where it is, as the user would: its folder is shown.
                if dir != self.cwd {
                    self.show_folder(&dir)?;
                }
                self.rename = Some(Rename { original: old, text: new.to_string(), focused: true, is_left: false });
                self.commit_rename();
                self.failed()?;
                Ok(json!({ "renamed": show_path(&path), "now": show_path(&renamed) }))
            }
            "move" | "copy" => {
                let cut = action == "move";
                let verb = if cut { "moved" } else { "copied" };
                let paths = self.targets(args, "paths", cut)?;
                let dest = arg_path(args, "to")?;
                if !self.fs.is_dir(&dest) {
                    return Err(format!("there is no folder {}", show_path(&dest)));
                }
                if !destination_allowed(&dest) {
                    return Err(format!("items can only be {verb} into folders in the home folder or in /tmp"));
                }
                if let Some(p) = paths.iter().find(|p| is_within(&dest, p)) {
                    return Err(format!("{} cannot be {verb} into itself", show_path(p)));
                }
                if cut
                    && matches!(&self.dialog, Some(Dialog::ConfirmDelete { paths: asked, .. }) if asked.iter().any(|p| paths.contains(p)))
                {
                    self.dialog = None;
                }
                // As the user would: the folder is shown and the items are
                // pasted into it, where Files lets the user paste.
                if dest != self.cwd {
                    self.show_folder(&dest)?;
                }
                let Some(job) = self.paste_paths(&paths, cut) else {
                    self.failed()?;
                    return Err(format!("nothing can be {verb} into {}", place(&dest)));
                };
                let Some(done) = self.await_job(job) else {
                    return Ok(self.still_working(&format!(
                        "{} {}",
                        if cut { "moving" } else { "copying" },
                        items(paths.len())
                    )));
                };
                let problems = self.failed().err();
                let arrived = match done.outcome {
                    Outcome::Transferred { arrived, .. } => arrived,
                    _ => Vec::new(),
                };
                if arrived.is_empty() {
                    return Err(problems.unwrap_or_else(|| format!("nothing could be {verb}")));
                }
                let arrived: Vec<String> = arrived.iter().take(MAX_ITEMS).map(|n| show_path(&join(&dest, n))).collect();
                let mut v = json!({ (verb): arrived });
                if let Some(p) = problems {
                    v["problems"] = p.into();
                }
                if done.cancelled {
                    v["stopped"] = json!("the user stopped it before every item was done");
                }
                Ok(v)
            }
            "pack" => {
                let paths = self.sources(args)?;
                let dest = match arg_opt_str(args, "in") {
                    Some(_) => arg_path(args, "in")?,
                    None => parent(&paths[0]).to_string(),
                };
                let name = arg_opt_str(args, "name").map(str::trim);
                if let Some(name) = name {
                    check_name(name)?;
                }
                self.show_made_in(&dest, "an archive")?;
                let Some((job, archive)) = self.pack_paths(&paths, name) else {
                    self.failed()?;
                    return Err(format!("no archive can be made in {}", place(&dest)));
                };
                let Some(done) = self.await_job(job) else {
                    return Ok(self.still_working(&format!(
                        "packing {} into {}",
                        items(paths.len()),
                        show_path(&archive)
                    )));
                };
                let problems = self.failed().err();
                match done.outcome {
                    Outcome::Packed { result: Ok(packed), .. } => {
                        let mut v = json!({ "packed": show_path(&archive), "holds": items(packed.items as usize) });
                        if let Ok(st) = self.fs.stat(&archive) {
                            v["size"] = human_size(st.size).into();
                        }
                        Ok(v)
                    }
                    _ if done.cancelled => Err("the user stopped it: no archive was made".into()),
                    _ => Err(problems.unwrap_or_else(|| "the archive could not be made".into())),
                }
            }
            "checksums" => {
                let paths = self.sources(args)?;
                let dest = parent(&paths[0]).to_string();
                if let Some(p) = paths.iter().find(|p| parent(p) != dest) {
                    return Err(format!(
                        "{} is not in {}: a list holds the checksums of one folder's items",
                        show_path(p),
                        show_path(&dest)
                    ));
                }
                self.show_made_in(&dest, "a list of checksums")?;
                let Some((job, list)) = self.sum_paths(&paths) else {
                    self.failed()?;
                    return Err(format!("no list can be written in {}", place(&dest)));
                };
                let Some(done) = self.await_job(job) else {
                    return Ok(self.still_working(&format!("working out the checksums of {}", items(paths.len()))));
                };
                let problems = self.failed().err();
                match done.outcome {
                    Outcome::Summed { result: Ok((text, read)), .. } => {
                        let (shown, cut) = clip(&text, MAX_SUMS);
                        let mut v = json!({ "written": show_path(&list), "files": read.items, "checksums": shown });
                        if cut {
                            v["checksums_cut_short"] = json!(true);
                        }
                        Ok(v)
                    }
                    _ if done.cancelled => Err("the user stopped it: no list was written".into()),
                    _ => Err(problems.unwrap_or_else(|| "the checksums could not be written".into())),
                }
            }
            "delete" => {
                let paths = self.targets(args, "paths", true)?;
                if let Some(p) = paths.iter().find(|p| trash::contains(p)) {
                    return Err(format!("{} is in the Trash already: empty_trash deletes it for good", place(p)));
                }
                // Folder by folder, as the user would: each folder is shown
                // and its items moved to the Trash there.
                let mut groups: Vec<(String, Vec<String>)> = Vec::new();
                for p in paths {
                    let dir = parent(&p).to_string();
                    match groups.iter_mut().find(|(d, _)| *d == dir) {
                        Some((_, group)) => group.push(p),
                        None => groups.push((dir, vec![p])),
                    }
                }
                let (mut moved, mut problems) = (Vec::new(), Vec::new());
                for (dir, group) in groups {
                    if dir != self.cwd
                        && let Err(e) = self.show_folder(&dir)
                    {
                        problems.push(e);
                        continue;
                    }
                    // A confirmation the user has open for these items is
                    // answered by this.
                    if matches!(&self.dialog, Some(Dialog::ConfirmDelete { paths: asked, .. }) if asked.iter().any(|p| group.contains(p)))
                    {
                        self.dialog = None;
                    }
                    let Some(job) = self.move_to_trash(group.clone()) else {
                        self.failed()?;
                        continue;
                    };
                    let Some(done) = self.await_job(job) else {
                        return Ok(self.still_working(&format!("moving {} to the Trash", items(group.len()))));
                    };
                    if let Outcome::Trashed { moved: went, no_room, .. } = &done.outcome {
                        moved.extend(went.iter().map(|(_, origin)| show_path(origin)));
                        if !no_room.is_empty() {
                            let left: Vec<String> = no_room.iter().map(|p| show_path(p)).collect();
                            problems.push(format!(
                                "there is not enough free space to keep {} in the Trash: the user is asked whether \
                                 to delete it for good instead",
                                left.join(", ")
                            ));
                        }
                    }
                    if let Err(e) = self.failed() {
                        problems.push(e);
                    }
                }
                if moved.is_empty() {
                    return Err(problems.join("; "));
                }
                let mut v = json!({ "moved_to_trash": moved });
                if !problems.is_empty() {
                    v["problems"] = json!(problems.join("; "));
                }
                Ok(v)
            }
            "restore" => {
                let wanted = arg_list(args, "names")
                    .map_err(|_| "which items? give their names as the Trash lists them, one per line".to_string())?;
                // As the user would: the Trash is shown and the items
                // restored from there.
                self.show_folder(trash::files())?;
                let mut names = Vec::new();
                for w in &wanted {
                    let name = self.trash_item(w)?;
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
                let count = names.len();
                let Some(job) = self.restore_names(names) else {
                    self.failed()?;
                    return Err("nothing could be restored".into());
                };
                let Some(done) = self.await_job(job) else {
                    return Ok(self.still_working(&format!("restoring {}", items(count))));
                };
                let problems = self.failed().err();
                let restored = match done.outcome {
                    Outcome::Restored { restored, .. } => restored,
                    _ => Vec::new(),
                };
                if restored.is_empty() {
                    return Err(problems.unwrap_or_else(|| "nothing could be restored".into()));
                }
                let restored: Vec<String> = restored.iter().map(|p| show_path(p)).collect();
                let mut v = json!({ "restored": restored });
                if let Some(p) = problems {
                    v["problems"] = p.into();
                }
                Ok(v)
            }
            "empty_trash" => {
                let wanted = arg_opt_list(args, "names")?;
                self.show_folder(trash::files())?;
                if wanted.is_empty() {
                    let n = self.entries.len();
                    if n == 0 {
                        return Err("the Trash is empty already".into());
                    }
                    if matches!(self.dialog, Some(Dialog::ConfirmEmpty(_))) {
                        self.dialog = None;
                    }
                    let Some(job) = self.empty_trash() else {
                        self.failed()?;
                        return Err("the Trash could not be emptied".into());
                    };
                    if self.await_job(job).is_none() {
                        return Ok(self.still_working("emptying the Trash"));
                    }
                    self.failed()?;
                    return Ok(json!({ "emptied": format!("{} deleted for good", items(n)) }));
                }
                let mut paths = Vec::new();
                for w in &wanted {
                    let path = join(trash::files(), &self.trash_item(w)?);
                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                }
                let names: Vec<String> = paths.iter().map(|p| self.original_name(p)).collect();
                if matches!(&self.dialog, Some(Dialog::ConfirmDelete { paths: asked, .. }) if asked.iter().any(|p| paths.contains(p)))
                {
                    self.dialog = None;
                }
                let Some(job) = self.delete(paths.clone()) else {
                    self.failed()?;
                    return Err("nothing could be deleted".into());
                };
                let Some(done) = self.await_job(job) else {
                    return Ok(self.still_working(&format!("deleting {} for good", items(paths.len()))));
                };
                let problems = self.failed().err();
                let deleted = match done.outcome {
                    Outcome::Deleted { paths, .. } => paths,
                    _ => Vec::new(),
                };
                let gone: Vec<String> =
                    paths.iter().zip(names).filter(|(p, _)| deleted.contains(p)).map(|(_, n)| n).collect();
                if gone.is_empty() {
                    return Err(problems.unwrap_or_else(|| "nothing could be deleted".into()));
                }
                let mut v = json!({ "deleted_for_good": gone });
                if let Some(p) = problems {
                    v["problems"] = p.into();
                }
                Ok(v)
            }
            other => Err(format!("Files has no action called {other}")),
        }
    }
}
