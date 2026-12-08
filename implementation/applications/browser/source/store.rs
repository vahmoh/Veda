// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the browser keeps in files: its settings (`~/.config/browser`),
//! the pages visited, the bookmarks and the tabs to open again
//! (`~/.local/share/browser`), each written whole, in one step
//! (`apps_common::store`), a moment after it changes and as the browser
//! closes: a browser that stops without closing (the power went, it
//! crashed) loses no more than that moment's changes, its tabs no more
//! than its history. Whether it stopped that way while opening its tabs
//! again is kept too ([`Store::starting`]), so that tabs which cannot be
//! opened are not opened again at every start. The engine keeps cookies,
//! storage and the like beside them (`engine/`), its cache in
//! `~/.cache/browser`, and its temporary files in `/tmp/browser`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use apps_common::store;
use browser::bookmarks::Bookmarks;
use browser::history::History;
use browser::session::Session;
use browser::settings::Settings;
use proto::vfs;

/// The largest file read back (bytes): larger is no file of the browser's.
const MAX_FILE: usize = 16 << 20;
/// How long after a change the file is written (ns).
const SAVE_AFTER_NS: u64 = 2_000_000_000;
/// How long after it was written a file that pages change on their own
/// (the history, with their titles; the tabs to open again, with their
/// addresses) is written again at the soonest (ns): a page that changes
/// its title every second does not have the disk written every other
/// second for as long as it is open.
const SAVE_AGAIN_AFTER_NS: u64 = 30_000_000_000;

/// The home of the account the browser runs as (`HOME`, as `init` gives
/// it), where its settings, history and downloads are.
pub fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/home/user"), PathBuf::from)
}

pub fn config_dir() -> PathBuf {
    home().join(".config/browser")
}

pub fn data_dir() -> PathBuf {
    home().join(".local/share/browser")
}

/// The engine's: cookies, storage, icons.
pub fn engine_data_dir() -> PathBuf {
    data_dir().join("engine")
}

pub fn cache_dir() -> PathBuf {
    home().join(".cache/browser")
}

/// Where downloads go.
pub fn downloads_dir() -> PathBuf {
    home().join("Downloads")
}

/// The engine's temporary files, which go as the browser starts and
/// closes: the network process's own (its `TMPDIR`), and the files the user
/// chooses for pages to upload, copied there for it ([`upload_copy`]).
pub fn temporary_dir() -> PathBuf {
    PathBuf::from("/tmp/browser")
}

/// Empties the engine's temporary files (as a browser that stopped
/// without closing left them), and makes their folder again if `make`.
pub fn clear_temporary(make: bool) {
    let dir = temporary_dir();
    let _ = std::fs::remove_dir_all(&dir);
    if make && let Err(e) = std::fs::create_dir_all(&dir) {
        println!("browser: {}: {e}", dir.display());
    }
}

/// The file at `path`, which the user chose for a page to upload, copied
/// where the network process, which reads it, reaches it: sandboxed, it
/// reaches none of the user's files but the engine's own. The copy has
/// the file's name, in a folder of its own in the temporary files, and
/// the VFS makes it in one step, sharing the contents until either
/// changes, so that it takes neither time nor memory, however large.
pub fn upload_copy(path: &str) -> Result<String, String> {
    static COPIES: AtomicU64 = AtomicU64::new(0);
    let name = Path::new(path).file_name().ok_or("it is not a file")?;
    let dir = temporary_dir().join("uploads").join(COPIES.fetch_add(1, Ordering::Relaxed).to_string());
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let copy = dir.join(name).to_string_lossy().into_owned();
    let vfs = proto::connect(vfs::NAME).map(vfs::Client::new).map_err(|_| "the file system is not there")?;
    match vfs.copy_file(path.into(), copy.clone()) {
        Ok(Ok(())) => Ok(copy),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("the file system did not answer".into()),
    }
}

fn read(path: &Path) -> String {
    store::read(path, MAX_FILE).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

fn write(path: &Path, text: &str) {
    if let Err(e) = store::write(path, text.as_bytes()) {
        println!("browser: {}: {e}", path.display());
    }
}

/// What changed, to be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    Settings,
    History,
    Bookmarks,
    Session,
}

/// How many starts in a row may stop, without the browser closing, while
/// it opens its tabs again, before it starts without them.
pub const FAILED_STARTS: u32 = 2;
/// How long after it started the browser has started well (ns): what
/// stops it later is not its tabs opening again.
pub const STARTED_AFTER_NS: u64 = 20_000_000_000;

pub struct Store {
    pub settings: Settings,
    pub history: History,
    pub bookmarks: Bookmarks,
    /// The tabs to open again, as their file has them or is to.
    session: Session,
    /// When each ([`Kept`]) is to be written, if it changed since it was.
    due: [Option<u64>; 4],
    /// When each was last written.
    written: [Option<u64>; 4],
}

/// The file that says the browser is opening its tabs again: how many
/// starts in a row have, without one closing or starting well since.
fn starting_file() -> PathBuf {
    data_dir().join("starting")
}

fn running_file() -> PathBuf {
    data_dir().join("running")
}

impl Store {
    pub fn load() -> Store {
        Store {
            settings: Settings::parse(&read(&config_dir().join("settings"))),
            history: History::parse(&read(&data_dir().join("history"))),
            bookmarks: Bookmarks::parse(&read(&data_dir().join("bookmarks"))),
            session: Session::parse(&read(&data_dir().join("session"))),
            due: [None; 4],
            written: [None; 4],
        }
    }

    /// The browser opens its tabs again: how many starts in a row did
    /// before this one and stopped at it (none closed, or started well,
    /// since), this one counted from now on. At [`FAILED_STARTS`], the tabs
    /// are better left unopened.
    pub fn starting() -> u32 {
        let before = read(&starting_file()).trim().parse().unwrap_or(0u32);
        write(&starting_file(), &before.saturating_add(1).to_string());
        before
    }

    /// The browser started well, or closes: its next start opens its tabs
    /// again.
    pub fn started() {
        let _ = std::fs::remove_file(starting_file());
    }

    /// The browser runs from now on: whether it still did when it last
    /// stopped (it did not close: it failed, or the machine lost its power),
    /// so that the tabs it kept are not tabs the user left.
    pub fn running() -> bool {
        let stopped = running_file().exists();
        if !stopped {
            write(&running_file(), "");
        }
        stopped
    }

    /// The browser closes as it should.
    pub fn ended() {
        let _ = std::fs::remove_file(running_file());
    }

    /// `what` changed at `now`: it is written soon.
    pub fn changed(&mut self, what: Kept, now: u64) {
        let again = match what {
            Kept::History | Kept::Session => SAVE_AGAIN_AFTER_NS,
            Kept::Settings | Kept::Bookmarks => 0,
        };
        let at = (now + SAVE_AFTER_NS).max(self.written[what as usize].map_or(0, |w| w.saturating_add(again)));
        self.due[what as usize].get_or_insert(at);
    }

    /// When the next write is due.
    pub fn due(&self) -> Option<u64> {
        self.due.iter().flatten().min().copied()
    }

    /// Writes what changed and is due at `now`, or whatever changed if
    /// `all`.
    pub fn save(&mut self, now: u64, all: bool) {
        for what in [Kept::Settings, Kept::History, Kept::Bookmarks, Kept::Session] {
            let i = what as usize;
            if !self.due[i].is_some_and(|at| all || now >= at) {
                continue;
            }
            self.due[i] = None;
            self.written[i] = Some(now);
            match what {
                Kept::Settings => write(&config_dir().join("settings"), &self.settings.serialize()),
                Kept::History => write(&data_dir().join("history"), &self.history.serialize()),
                Kept::Bookmarks => write(&data_dir().join("bookmarks"), &self.bookmarks.serialize()),
                Kept::Session => write(&data_dir().join("session"), &self.session.serialize()),
            }
        }
    }

    /// The tabs to open again, as the browser last kept them.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The tabs to open again are `session` at `now`: written soon, if
    /// they are others than before.
    pub fn keep_session(&mut self, session: Session, now: u64) {
        if session != self.session {
            self.session = session;
            self.changed(Kept::Session, now);
        }
    }
}
