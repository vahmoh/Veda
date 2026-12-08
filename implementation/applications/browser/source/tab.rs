// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A tab: its page (an engine view, once it has one) and what the browser
//! shows of it, kept as the engine tells it ([`Tab::apply`]).

use browser::url;
use gfx::Bitmap;
use proto::display::Cursor;

use crate::engine::{Crash, Event, Failure, Request, Security, ViewId};

/// What the tab shows in the page's place.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// The page could not be loaded.
    Failed { uri: String, message: String, failure: Failure },
    /// Its certificate is not trusted: the page waits for the user.
    Untrusted { request: Request, uri: String, host: String, subject: String, errors: u32 },
    /// Its process ended.
    Crashed(Crash),
}

pub struct Tab {
    /// The browser's own number for it.
    pub id: u64,
    /// Its page in the engine: none until it goes somewhere (a new tab's
    /// page is the browser's own).
    pub view: Option<ViewId>,
    /// It keeps nothing: no history, no cookies or storage after it.
    pub private: bool,
    /// The address its bar shows: its page's, or that of the page the user
    /// sent it to, from the moment they did.
    pub url: String,
    /// The address of the page its view holds, once it holds one: the page
    /// shown until another has come, and the one that is still there,
    /// under the browser's own page, when another could not be loaded
    /// ([`Tab::beneath`]). Empty for the blank page of a tab that a page
    /// opened.
    pub committed: Option<String>,
    /// The user sent it where it is going (an address typed, a bookmark, a
    /// link opened in it), and the page has not come yet: its address is
    /// shown meanwhile. Where a page sends itself is shown once that page
    /// has come, never over the page still shown, which could pass for it.
    pub asked: bool,
    /// The downloads its page began since the user last did something
    /// there (a press, a key, a choice from its menu) or sent it somewhere:
    /// the first is theirs, as far as the browser can tell, and more are
    /// the page's own, which the user is asked about.
    pub downloads: u32,
    /// What the user said of its site downloading several files on its own,
    /// once they said.
    pub several: Option<bool>,
    pub title: String,
    pub loading: bool,
    pub progress: f64,
    pub security: Security,
    pub mixed_content: bool,
    pub can_back: bool,
    pub can_forward: bool,
    /// The page's icon, 16 x 16.
    pub icon: Option<Bitmap>,
    pub cursor: Cursor,
    /// The link under the pointer.
    pub hovered: Option<String>,
    /// What the element under the pointer says of itself (its `title`).
    pub tooltip: Option<String>,
    /// Its zoom, in percent.
    pub zoom: u32,
    pub problem: Option<Problem>,
    /// The page asked for the whole screen.
    pub fullscreen: bool,
    /// What finding in it found: how many matches.
    pub found: Option<u32>,
    /// What was typed to come here, if it was typed: on an error page,
    /// searching for it instead is offered.
    pub typed: Option<String>,
    /// The size the view was last given.
    pub size: (i32, i32),
    /// The network's changes as the browser last sent it somewhere
    /// (`network::Network::changes`): the engine's news of the load may
    /// come after the network's of a change that came while it loaded.
    pub network_seen: u64,
    /// How many dialogs its pages have shown since the user last sent it
    /// somewhere: from the second on, a dialog offers to be the last.
    pub dialogs: u32,
    /// The user told its page to show no more dialogs: they are answered
    /// as if dismissed, until the user sends the tab somewhere.
    pub hushed: bool,
    /// Its page is loaded when the tab is first shown: one of the tabs
    /// open again as the browser starts, which would take the machine's
    /// memory and time all at once, for pages the user may never look at.
    pub asleep: bool,
}

impl Tab {
    pub fn new(id: u64, private: bool, zoom: u32) -> Tab {
        Tab {
            id,
            view: None,
            private,
            url: url::NEW_TAB.into(),
            committed: None,
            asked: false,
            downloads: 0,
            several: None,
            title: String::new(),
            loading: false,
            progress: 0.0,
            security: Security::Local,
            mixed_content: false,
            can_back: false,
            can_forward: false,
            icon: None,
            cursor: Cursor::Arrow,
            hovered: None,
            tooltip: None,
            zoom,
            problem: None,
            fullscreen: false,
            found: None,
            typed: None,
            size: (0, 0),
            network_seen: 0,
            dialogs: 0,
            hushed: false,
            asleep: false,
        }
    }

    /// The user sent it somewhere (an address, back, a reload): what was
    /// said of its page's dialogs is said no more.
    pub fn went(&mut self) {
        self.dialogs = 0;
        self.hushed = false;
        self.downloads = 0;
    }

    /// What its strip and the window's title call it: its page's title;
    /// the site, without one, and while the address shown is not that of
    /// the page the view holds (a page on its way that the user asked for,
    /// one that could not be loaded): the title is still the other page's.
    pub fn name(&self) -> String {
        let unloaded = matches!(self.problem, Some(Problem::Failed { .. } | Problem::Untrusted { .. }));
        let its_own = self.committed.as_deref().is_none_or(|held| held == self.url);
        if !unloaded && its_own && !self.title.trim().is_empty() {
            return self.title.trim().to_string();
        }
        url::short(&self.url)
    }

    /// The address of the page that is still in its view, under the
    /// browser's page that says another could not be loaded: a link of it
    /// led nowhere, or to a site whose certificate is not trusted. Going
    /// back is going back to it: the engine's history never held the page
    /// that failed.
    pub fn beneath(&self) -> Option<&str> {
        let failed = match &self.problem {
            Some(Problem::Failed { uri, .. } | Problem::Untrusted { uri, .. }) => uri,
            _ => return None,
        };
        self.committed.as_deref().filter(|held| !held.is_empty() && held != failed)
    }

    /// The site of the page its view holds, which is the page that asks
    /// when a page asks the user something: not that of the address shown
    /// where the two differ (a page on its way, one that could not be
    /// loaded), which the page that asks could pass for. Empty for a page
    /// with no address of its own (a tab another page opened and wrote).
    pub fn site(&self) -> String {
        match self.committed.as_deref() {
            Some("") => String::new(),
            Some(held) => url::short(held),
            None => url::short(&self.url),
        }
    }

    /// What the address bar says of the connection (and whether parts of
    /// the page came unencrypted): the page's, while the address shown is
    /// that of the page the view shows. Of an address whose page has not
    /// come yet, or could not be loaded, it says nothing: the padlock
    /// beside an address is never another page's.
    pub fn connection(&self) -> (Security, bool) {
        if self.problem.is_none() && self.committed.as_deref() == Some(self.url.as_str()) {
            (self.security, self.mixed_content)
        } else {
            (Security::Local, false)
        }
    }

    /// Whether it shows the browser's new tab page.
    pub fn is_new(&self) -> bool {
        self.url == url::NEW_TAB && self.view.is_none()
    }

    /// Learns what `event`, one of its view's, says.
    pub fn apply(&mut self, event: &Event) {
        match event {
            Event::Title(_, title) => self.title = title.clone(),
            Event::Uri { uri, awaited, .. } => {
                if uri.is_empty() {
                    return;
                }
                let failed = match &self.problem {
                    Some(Problem::Failed { uri, .. } | Problem::Untrusted { uri, .. }) => Some(uri),
                    _ => None,
                };
                if *awaited {
                    // Of a page on its way: shown if the user sent the tab
                    // there, or if the view shows no page that it could
                    // pass for.
                    if self.asked || self.committed.is_none() {
                        self.url = uri.clone();
                    }
                } else if failed.is_some() {
                    // The engine is back at the page it holds, as a load
                    // failed, or that page went elsewhere within itself:
                    // the address shown stays the one that could not be
                    // loaded, which the browser's page is about.
                    if failed != Some(uri) {
                        self.committed = Some(uri.clone());
                    }
                } else {
                    // Of the page shown: as it came, or as it goes
                    // elsewhere within itself (a fragment, its own
                    // history).
                    self.url = uri.clone();
                    if self.committed.is_some() {
                        self.committed = Some(uri.clone());
                    }
                }
            }
            Event::Load(_, load) => {
                use crate::engine::Load;
                match load {
                    Load::Started => {
                        self.loading = true;
                        self.progress = 0.1;
                        self.mixed_content = false;
                        // The browser's page (a load failed) gives way to
                        // the page the view holds, which shows until the
                        // new one comes, under its own address unless the
                        // user asked for the new one.
                        if self.problem.take().is_some()
                            && !self.asked
                            && let Some(held) = &self.committed
                        {
                            self.url = held.clone();
                        }
                    }
                    Load::Committed => {
                        self.icon = None;
                        self.found = None;
                        // The link under the pointer went with its page,
                        // and the pointer's shape over it: the engine
                        // tells the new page's as the pointer next moves.
                        self.hovered = None;
                        self.tooltip = None;
                        self.cursor = Cursor::Arrow;
                        self.asked = false;
                        // What was said of a site's downloads was said of
                        // that site.
                        if self.committed.as_deref().and_then(url::host) != url::host(&self.url) {
                            self.several = None;
                            self.downloads = 0;
                        }
                        self.committed = Some(self.url.clone());
                    }
                    Load::Finished => {
                        self.loading = false;
                        self.progress = 1.0;
                        self.asked = false;
                    }
                    Load::Redirected => {}
                }
            }
            Event::Progress(_, p) => self.progress = *p,
            Event::History { back, forward, .. } => {
                self.can_back = *back;
                self.can_forward = *forward;
            }
            Event::Security(_, s) => self.security = *s,
            Event::InsecureContent(_) => self.mixed_content = true,
            Event::LoadFailed { uri, message, failure, .. } => {
                self.loading = false;
                self.asked = false;
                // Stopped, or downloaded: the page stays as it was.
                if !matches!(failure, Failure::Cancelled | Failure::Content) {
                    self.problem =
                        Some(Problem::Failed { uri: uri.clone(), message: message.clone(), failure: *failure });
                    self.url = uri.clone();
                }
            }
            Event::TlsError { request, uri, host, subject, errors, .. } => {
                self.loading = false;
                self.asked = false;
                self.url = uri.clone();
                self.problem = Some(Problem::Untrusted {
                    request: *request,
                    uri: uri.clone(),
                    host: host.clone(),
                    subject: subject.clone(),
                    errors: *errors,
                });
            }
            Event::Crashed(_, crash) => {
                // For the system's log (not the page's address: the log is
                // not the history's to keep).
                let why = match crash {
                    Crash::Crashed => "its web process crashed",
                    Crash::Memory => "its web process ran out of memory",
                    Crash::Terminated => "its web process was ended",
                };
                eprintln!("browser: a page stopped working: {why}");
                self.loading = false;
                self.problem = Some(Problem::Crashed(*crash));
            }
            Event::Icon { width, height, pixels, .. } => {
                self.icon = (*width > 0 && *height > 0).then(|| icon(*width, *height, pixels));
            }
            Event::Hover(_, link) => self.hovered = link.clone(),
            Event::Tooltip(_, text) => self.tooltip = text.clone(),
            Event::Cursor(_, name) => self.cursor = cursor(name),
            Event::Found(_, n) => self.found = Some(*n),
            _ => {}
        }
    }
}

/// The page's icon at 16 x 16 pixels, from `width` x `height`.
fn icon(width: i32, height: i32, pixels: &[u32]) -> Bitmap {
    let image = Bitmap { width, height, pixels: pixels.to_vec() };
    if (width, height) == (16, 16) { image } else { image.resized(16, 16) }
}

/// The pointer for a page's CSS cursor.
pub fn cursor(name: &str) -> Cursor {
    match name {
        "pointer" | "alias" | "context-menu" => Cursor::Hand,
        "text" | "vertical-text" => Cursor::Text,
        "wait" | "progress" => Cursor::Busy,
        "crosshair" | "cell" => Cursor::Crosshair,
        "move" | "all-scroll" | "grab" | "grabbing" => Cursor::Move,
        "ew-resize" | "col-resize" | "e-resize" | "w-resize" => Cursor::ResizeHorizontal,
        "ns-resize" | "row-resize" | "n-resize" | "s-resize" => Cursor::ResizeVertical,
        "nwse-resize" | "nw-resize" | "se-resize" => Cursor::ResizeDiagonal,
        "nesw-resize" | "ne-resize" | "sw-resize" => Cursor::ResizeAntiDiagonal,
        "none" => Cursor::Hidden,
        _ => Cursor::Arrow,
    }
}
