// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The browser: its tabs, what the engine says of their pages, and what
//! the user does with them. Drawing is [`crate::chrome`]'s (the tabs and
//! the toolbar), [`crate::page`]'s (the page, and the browser's own pages
//! in its place) and [`crate::dialogs`]'; the voice agent's hands are
//! [`crate::agent`]'s.
//!
//! Input goes to the page as it came ([`ui::Input::events`]), key releases
//! too, when the page has the keyboard: the browser's shortcuts first
//! (Ctrl+T, Ctrl+L...), which a page never sees.

use std::collections::{BTreeMap, VecDeque};

use abi::RawHandle;
use browser::address;
use browser::downloads;
use browser::keys;
use browser::session::{SavedTab, Session};
use browser::settings::{self, Home};
use browser::tabs::Tabs;
use browser::url;
use gfx::Rect;
use proto::display::{WindowEvent, WindowState};
use proto::init::launcher;
use proto::input::keys as code;
use ui::{App, Ui};

use crate::dialogs::Modal;
use crate::engine::{self, Engine, Event, Failure, MenuItem, Pointer, Request, ViewId};
use crate::instance::Instance;
use crate::network::Network;
use crate::store::{self, Kept, Store};
use crate::tab::{Problem, Tab};

/// Where the keyboard is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Page,
    Address,
    Find,
}

/// The address bar: what it shows, and what it suggests while it is
/// edited.
#[derive(Debug, Default)]
pub struct Address {
    pub text: String,
    /// It is being edited (its text is the user's, not the page's).
    pub editing: bool,
    pub suggestions: Vec<Suggestion>,
    pub selected: Option<usize>,
}

/// What the address bar suggests: a page visited or kept, or searching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub url: String,
    pub title: String,
    pub bookmarked: bool,
    /// Searching for the words typed, with the search engine.
    pub search: bool,
}

/// A menu of the page's, open: a `<select>`'s options, or its context
/// menu.
pub struct PageMenu {
    pub request: Request,
    pub items: Vec<MenuItem>,
    /// Where it opens, in the window.
    pub at: (i32, i32),
    /// It is a `<select>`'s (whose chosen option is marked).
    pub options: bool,
    /// It was opened in the frame before (the menu is the window's from
    /// the next).
    pub opened: bool,
}

pub struct Download {
    pub request: Request,
    pub name: String,
    pub path: String,
    pub received: u64,
    pub size: Option<u64>,
    pub fraction: f64,
    pub end: Option<engine::DownloadEnd>,
}

/// A script run for the agent, and what it gave.
pub enum Script {
    Waiting,
    Done(Result<String, String>),
}

pub struct Browser {
    pub engine: Engine,
    instance: Option<Instance>,
    /// The network's state: pages that failed for want of it load again
    /// once it is up.
    network: Network,
    pub tabs: Tabs<Tab>,
    next_tab: u64,
    /// Tabs closed, to open again (the latest last).
    closed: Vec<(String, String)>,
    pub store: Store,
    pub downloads: Vec<Download>,
    pub address: Address,
    pub focus: Focus,
    /// Finding in the page: what is found, and whether the case counts.
    pub find: Option<(String, bool)>,
    pub modal: Option<Modal>,
    /// The view whose page asks what `modal` shows, if a page does (and not
    /// the browser: its history, its settings).
    pub asking: Option<ViewId>,
    /// What pages asked while something else was up: asked in turn, each
    /// once the one before is answered, so that none goes unanswered (its
    /// page would wait for ever).
    asks: VecDeque<(ViewId, Modal)>,
    /// The views whose tabs the user closed, until their pages say they may
    /// go ([`Browser::close_tab`]).
    closing: Vec<ViewId>,
    /// The downloads pages began on their own after their first, which wait
    /// for the user to say whether their site may download several files
    /// ([`Browser::several`]): the view, and what the engine said of each.
    held: Vec<(ViewId, Request, String, String, Option<u64>)>,
    /// The window closes once the pages of these views said they may, asked
    /// at this time ([`App::close_requested`]); and they all did: it closes
    /// with the frame.
    quitting: Option<(Vec<ViewId>, u64)>,
    quit: bool,
    pub page_menu: Option<PageMenu>,
    pub downloads_open: bool,
    /// The first tab the strip draws, when it has more than fit, and the
    /// tab that was shown as it was last drawn (its id): the strip scrolls
    /// to the shown tab when another is.
    pub strip_first: usize,
    pub strip_shown: Option<u64>,
    /// What a page copied, for the clipboard at the next frame.
    copied: Option<String>,
    /// The window state to ask for at the next frame.
    want_state: Option<WindowState>,
    /// The window comes to the front at the next frame
    /// ([`Browser::come_forward`]).
    want_front: bool,
    /// The window's state as the browser last saw it, and the one it had
    /// before it was full screen, which it has again after.
    window_state: WindowState,
    before_fullscreen: WindowState,
    pub window_focused: bool,
    /// The window is full screen because a page asked.
    pub fullscreen: bool,
    /// The page's area in the window, as last drawn.
    pub page_rect: Rect,
    /// The address bar's, as last drawn.
    pub address_rect: Rect,
    /// The downloads' button's, as last drawn.
    pub downloads_rect: Rect,
    /// What the browser drew over the page this frame (its menus and
    /// panels): the page gets no pointer there.
    pub overlays: Vec<Rect>,
    /// A button went down in the page: the pointer is its until it is up.
    captured: [bool; 3],
    pub pointer: Option<(i32, i32)>,
    /// What was told to the engine of the shown view: which it is, and its
    /// focus (active, focused).
    told_shown: Option<ViewId>,
    told_focus: Option<(ViewId, bool, bool)>,
    /// Keys whose presses were the browser's: their releases are too, and
    /// so are their repeats, whatever is held by then.
    swallowed: Vec<u16>,
    /// Keys the page saw go down: in which view, and as what. It sees the
    /// same key come up, wherever the keyboard is by then, and the release
    /// of no other (one that went down in the address bar, say).
    page_keys: Vec<(u16, ViewId, keys::Key)>,
    pub scripts: BTreeMap<u64, Script>,
    next_script: u64,
    /// A note shown for a moment at the bottom, and until when.
    pub toast: Option<(String, u64)>,
    /// The browser opened its tabs again as it started, and when it will
    /// have started well ([`Store::started`]).
    starting: Option<u64>,
}

/// What the user agent adds of the browser's own.
const APPLICATION: &str = concat!("VedaBrowser/", env!("CARGO_PKG_VERSION"));

impl Browser {
    pub fn new(engine: Engine, instance: Option<Instance>, store: Store, urls: &[String]) -> Browser {
        let mut b = Browser {
            engine,
            instance,
            network: Network::new(),
            tabs: Tabs::new(),
            next_tab: 1,
            closed: Vec::new(),
            store,
            downloads: Vec::new(),
            address: Address::default(),
            focus: Focus::Address,
            find: None,
            modal: None,
            asking: None,
            asks: VecDeque::new(),
            closing: Vec::new(),
            held: Vec::new(),
            quitting: None,
            quit: false,
            page_menu: None,
            downloads_open: false,
            strip_first: 0,
            strip_shown: None,
            copied: None,
            want_state: None,
            want_front: false,
            window_state: WindowState::Normal,
            before_fullscreen: WindowState::Normal,
            window_focused: true,
            fullscreen: false,
            page_rect: Rect::new(0, 0, 0, 0),
            address_rect: Rect::new(0, 0, 0, 0),
            downloads_rect: Rect::new(0, 0, 0, 0),
            overlays: Vec::new(),
            captured: [false; 3],
            pointer: None,
            told_shown: None,
            told_focus: None,
            swallowed: Vec::new(),
            page_keys: Vec::new(),
            scripts: BTreeMap::new(),
            next_script: 1,
            toast: None,
            starting: None,
        };
        // Tabs the browser had when it stopped without closing (it failed,
        // or the machine lost its power) are not lost with it: where they
        // are not opened again, they are the tabs closed last.
        let stopped = Store::running() && !b.store.session().tabs.is_empty();
        let again = urls.is_empty() && b.store.settings.restore && !b.store.session().tabs.is_empty();
        if stopped && !again {
            b.closed =
                b.store.session().tabs.iter().rev().take(25).rev().map(|t| (t.url.clone(), t.title.clone())).collect();
            b.note_at_start(
                "The browser did not close last time: Ctrl+Shift+T opens the tabs you had open, one by one",
            );
        }
        if again {
            let session = b.store.session().clone();
            if Store::starting() < store::FAILED_STARTS {
                // Each loads its page when it is first shown.
                for t in &session.tabs {
                    let mut tab = Tab::new(b.next_tab, false, b.store.settings.zoom);
                    b.next_tab += 1;
                    tab.url = t.url.clone();
                    tab.title = t.title.clone();
                    tab.asleep = true;
                    b.tabs.open(tab, false, false);
                }
                b.tabs.show(session.shown);
                b.starting = Some(Self::now() + store::STARTED_AFTER_NS);
            } else {
                // The browser stopped, more than once in a row, while it
                // opened them: it starts without them, and they are the
                // tabs closed last, for the user to open again one by one.
                eprintln!(
                    "browser: the tabs that were open are not opened again: the browser stopped as it opened them"
                );
                b.closed = session.tabs.iter().rev().take(25).rev().map(|t| (t.url.clone(), t.title.clone())).collect();
                b.note_at_start("The tabs you had open were not opened again: Ctrl+Shift+T opens them one by one");
                Store::started();
            }
        }
        for u in urls {
            b.open(Some(u), false, false, true);
        }
        if b.tabs.is_empty() {
            b.new_tab(false);
        }
        b.wake();
        b.focus = if b.current().is_some_and(Tab::is_new) { Focus::Address } else { Focus::Page };
        b.sync_address();
        b
    }

    /// The engine's configuration as the browser starts it: its data,
    /// cache, downloads and temporary files' folders.
    pub fn engine_config_dirs() -> [String; 4] {
        [store::engine_data_dir(), store::cache_dir(), store::downloads_dir(), store::temporary_dir()]
            .map(|dir| dir.to_string_lossy().into_owned())
    }

    pub fn application() -> &'static str {
        APPLICATION
    }

    pub fn current(&self) -> Option<&Tab> {
        self.tabs.current()
    }

    fn tab_of(&mut self, view: ViewId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.view == Some(view))
    }

    pub fn index_of(&self, view: ViewId) -> Option<usize> {
        self.tabs.position(|t| t.view == Some(view))
    }

    pub fn now() -> u64 {
        runtime::time::now_ns()
    }

    /// Seconds since 1970, which history keeps.
    fn wall_clock() -> u64 {
        runtime::time::unix_time_ns() / 1_000_000_000
    }

    pub fn note(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Self::now() + 3_000_000_000));
    }

    /// A note as the browser starts, which stays long enough to be read once
    /// its window is there.
    fn note_at_start(&mut self, text: &str) {
        self.toast = Some((text.into(), Self::now() + 10_000_000_000));
    }

    // --- tabs -----------------------------------------------------------

    /// Opens a tab: at `url`, or the home page; next to the shown one (a
    /// page opened from it) or at the end; shown if `show`.
    pub fn open(&mut self, url: Option<&str>, private: bool, next_to_shown: bool, show: bool) -> usize {
        let tab = Tab::new(self.next_tab, private, self.store.settings.zoom);
        self.next_tab += 1;
        let i = self.tabs.open(tab, next_to_shown, show);
        let target = match url {
            Some(u) => Some(address::resolve(u, self.store.settings.engine()).unwrap_or_else(|| u.to_string())),
            None => match &self.store.settings.home {
                Home::Page(p) => Some(p.clone()),
                Home::NewTab => None,
            },
        };
        if let Some(target) = target.filter(|t| t != url::NEW_TAB) {
            self.go(i, &target);
        }
        if show {
            // Another tab is shown: what was the one before's (its find
            // bar, the full screen, what its page asked) is not this one's.
            self.after_switch();
        }
        i
    }

    /// A new tab, shown, the address bar ready for what to go to.
    pub fn new_tab(&mut self, private: bool) {
        self.open(Some(url::NEW_TAB), private, false, true);
        self.focus_address(None);
    }

    /// The user, or the agent, closes tab `i`. Its page is asked first: one
    /// that would lose what the user did there asks them whether to leave
    /// it ([`engine::Dialog::Leave`]), and the tab closes when the engine
    /// says the page may go ([`Event::Close`]: at once where the page has
    /// nothing to say or does not answer), not where the user stays. A tab
    /// with no page of the engine's closes at once.
    pub fn close_tab(&mut self, i: usize) {
        match self.tabs.get(i).and_then(|t| t.view) {
            Some(view) => {
                if !self.closing.contains(&view) {
                    self.closing.push(view);
                }
                self.ask_to_close(view);
            }
            None => self.drop_tab(i),
        }
    }

    /// Asks the page of `view` whether it may close. One that waits for the
    /// answer to a dialog hears of nothing else before it has it, and the
    /// engine closes a page that does not answer: so what it asked is
    /// answered first, as if dismissed. But one that asks whether to leave
    /// it asks this already: its tab is shown, for the user to answer.
    fn ask_to_close(&mut self, view: ViewId) {
        if self.asks_to_leave(view) {
            if let Some(i) = self.index_of(view) {
                self.show_tab(i);
            }
            return;
        }
        let dialog = |modal: &Modal| matches!(modal, Modal::Dialog { .. });
        let (mut dialogs, others): (VecDeque<_>, _) =
            std::mem::take(&mut self.asks).into_iter().partition(|(v, modal)| *v == view && dialog(modal));
        self.asks = others;
        if self.asking == Some(view)
            && let Some(up) = self.modal.take_if(|modal| dialog(modal))
        {
            self.asking = None;
            dialogs.push_front((view, up));
        }
        for (_, modal) in dialogs {
            self.dismiss(modal);
        }
        self.engine.try_close(view);
    }

    /// Tab `i` closes, whatever its page would say (the page closed itself,
    /// or agreed to be closed).
    pub fn drop_tab(&mut self, i: usize) {
        let Some(tab) = self.tabs.close(i) else { return };
        if let Some(view) = tab.view {
            self.forget_view(view);
        }
        if let Some(menu) = self.page_menu.take() {
            self.engine.menu_reply(menu.request, None);
        }
        if !tab.private && !tab.is_new() {
            self.closed.push((tab.url.clone(), tab.title.clone()));
            if self.closed.len() > 25 {
                self.closed.remove(0);
            }
        }
        if self.tabs.is_empty() {
            self.new_tab(false);
        }
        self.after_switch();
    }

    /// A tab's view goes: the engine's, and what the browser holds of it
    /// (what its page asked, which the engine ends with it).
    fn forget_view(&mut self, view: ViewId) {
        self.several(view, "", None);
        self.engine.destroy_view(view);
        if self.told_shown == Some(view) {
            self.told_shown = None;
            self.told_focus = None;
        }
        self.asks.retain(|(v, _)| *v != view);
        if self.asking == Some(view) {
            self.asking = None;
            self.modal = None;
        }
        self.closing.retain(|v| *v != view);
        self.may_close(view);
    }

    /// The page of `view` may close, or is gone: the window that waits for
    /// its pages to say so ([`App::close_requested`]) waits for one fewer,
    /// and closes after the last.
    fn may_close(&mut self, view: ViewId) {
        if let Some((waiting, _)) = &mut self.quitting {
            waiting.retain(|v| *v != view);
            self.quit |= waiting.is_empty();
        }
    }

    /// The user stays on a page that asked whether to leave it: its tab
    /// stays, and so does the window if it was closing, with every tab it
    /// has (the pages that still wait to ask the same are told to stay
    /// too).
    pub fn stay(&mut self) {
        if let Some(view) = self.asking {
            self.closing.retain(|v| *v != view);
        }
        if self.quitting.take().is_some() {
            self.closing.clear();
            let (leaves, others) = std::mem::take(&mut self.asks).into_iter().partition(|(_, m)| m.leaves());
            self.asks = others;
            for (_, modal) in leaves {
                self.dismiss(modal);
            }
        }
    }

    pub fn reopen_closed(&mut self) {
        if let Some((url, _)) = self.closed.pop() {
            self.open(Some(&url), false, false, true);
            self.focus = Focus::Page;
        }
    }

    pub fn show_tab(&mut self, i: usize) {
        if self.tabs.show(i) {
            self.after_switch();
        }
    }

    pub fn cycle(&mut self, forward: bool) {
        self.tabs.cycle(forward);
        self.after_switch();
    }

    /// The shown tab's page is loaded, if the tab waited to be shown for
    /// that ([`Tab::asleep`]).
    fn wake(&mut self) {
        if let Some(tab) = self.tabs.current_mut()
            && std::mem::take(&mut tab.asleep)
        {
            let url = tab.url.clone();
            let i = self.tabs.shown();
            self.go(i, &url);
        }
    }

    /// The shown tab changed: the address bar and the keyboard follow.
    fn after_switch(&mut self) {
        self.wake();
        // What the page of the tab left was asking waits until its tab is
        // shown again: a question is never shown over another page.
        if let Some(view) = self.asking
            && self.current().and_then(|t| t.view) != Some(view)
        {
            self.asking = None;
            if let Some(modal) = self.modal.take() {
                self.asks.push_front((view, modal));
            }
        }
        self.address.editing = false;
        self.sync_address();
        self.find = None;
        self.focus = if self.current().is_some_and(Tab::is_new) { Focus::Address } else { Focus::Page };
        if self.fullscreen {
            self.leave_fullscreen();
        }
    }

    /// The address bar shows the shown page's address (unless it is being
    /// edited).
    pub fn sync_address(&mut self) {
        if self.address.editing {
            return;
        }
        self.address.text = self.current().map(|t| url::display(&t.url)).unwrap_or_default();
        self.address.suggestions.clear();
        self.address.selected = None;
    }

    pub fn focus_address(&mut self, text: Option<&str>) {
        // Full screen has no address bar to type in.
        if self.fullscreen {
            self.leave_fullscreen();
        }
        self.focus = Focus::Address;
        self.address.editing = true;
        match text {
            Some(t) => self.address.text = t.to_string(),
            // The full address, to edit.
            None => {
                self.address.text = self.current().filter(|t| !t.is_new()).map(|t| t.url.clone()).unwrap_or_default()
            }
        }
        self.suggest();
    }

    /// The tab's view, made if it has none.
    fn view_of(&mut self, i: usize) -> Option<ViewId> {
        let tab = self.tabs.get(i)?;
        if let Some(v) = tab.view {
            return Some(v);
        }
        let private = tab.private;
        let view = self.engine.create_view(private, None)?;
        let zoom = self.tabs.get(i).map_or(100, |t| t.zoom);
        let tab = self.tabs.get_mut(i)?;
        tab.view = Some(view);
        tab.size = (0, 0);
        if zoom != 100 {
            self.engine.zoom(view, f64::from(zoom) / 100.0);
        }
        Some(view)
    }

    /// Tab `i` goes to `target`, an address.
    pub fn go(&mut self, i: usize, target: &str) {
        if target == url::NEW_TAB {
            return;
        }
        let Some(view) = self.view_of(i) else {
            self.note("The page could not be opened");
            return;
        };
        if let Some(tab) = self.tabs.get_mut(i) {
            tab.url = target.to_string();
            tab.problem = None;
            tab.loading = true;
            tab.progress = 0.05;
            tab.network_seen = self.network.changes;
            tab.asked = true;
            tab.went();
        }
        self.engine.load(view, target);
    }

    /// What the address bar's text means, gone to in the shown tab.
    pub fn navigate(&mut self, text: &str) {
        let Some(target) = address::resolve(text, self.store.settings.engine()) else { return };
        let i = self.tabs.shown();
        if let Some(tab) = self.tabs.get_mut(i) {
            tab.typed =
                matches!(address::interpret(text), Some(address::Meaning::Go(_))).then(|| text.trim().to_string());
        }
        self.address.editing = false;
        self.go(i, &target);
        self.focus = Focus::Page;
        self.sync_address();
    }

    pub fn back(&mut self) {
        self.step(-1);
    }

    pub fn forward(&mut self) {
        self.step(1);
    }

    /// The shown tab goes `steps` pages back (negative) or forward in its
    /// history.
    fn step(&mut self, steps: i32) {
        let Some(tab) = self.tabs.current_mut() else { return };
        // Back from a page that could not be loaded is back to the page it
        // was to be loaded from, which the view still holds: the engine's
        // history, which never held the page that failed, is where it was.
        if steps < 0
            && let Some(held) = tab.beneath().map(str::to_string)
        {
            if let Some(Problem::Untrusted { request, .. }) = tab.problem.take() {
                self.engine.tls_reply(request, false);
            }
            tab.url = held;
            tab.loading = false;
            self.sync_address();
            return;
        }
        if let Some(v) = tab.view {
            // Where the user sends the tab shows from the start, as an
            // address typed does.
            tab.asked = if steps < 0 { tab.can_back } else { tab.can_forward };
            tab.went();
            self.engine.go(v, steps);
        }
    }

    pub fn reload(&mut self, bypass_cache: bool) {
        let Some(tab) = self.tabs.current_mut() else { return };
        match (&tab.problem, tab.view) {
            // An error page tries again where it failed.
            (Some(Problem::Failed { uri, .. }), _) => {
                let uri = uri.clone();
                let i = self.tabs.shown();
                self.go(i, &uri);
            }
            // And so does the page about a certificate, which is asked
            // about again if it is still not trusted (the view's own page
            // is the one before, not this one's).
            (Some(Problem::Untrusted { request, uri, .. }), _) => {
                let (request, uri) = (*request, uri.clone());
                self.engine.tls_reply(request, false);
                let i = self.tabs.shown();
                self.go(i, &uri);
            }
            (_, Some(v)) => {
                tab.problem = None;
                tab.went();
                self.engine.reload(v, bypass_cache);
            }
            _ => {}
        }
    }

    /// Loads again the pages that could not be loaded for want of a network
    /// (it has changed).
    fn retry_unreached(&mut self) {
        let unreached: Vec<(usize, String)> = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| match &t.problem {
                Some(Problem::Failed { uri, failure: Failure::Network | Failure::Host, .. }) => Some((i, uri.clone())),
                _ => None,
            })
            .collect();
        for (i, uri) in unreached {
            self.go(i, &uri);
        }
    }

    pub fn stop(&mut self) {
        if let Some(v) = self.current().and_then(|t| t.view) {
            self.engine.stop(v);
        }
    }

    pub fn home(&mut self) {
        let i = self.tabs.shown();
        match self.store.settings.home.clone() {
            Home::Page(p) => self.go(i, &p),
            Home::NewTab => {
                // The new tab page is the browser's: the view goes.
                if let Some(tab) = self.tabs.get_mut(i)
                    && let Some(view) = tab.view.take()
                {
                    let zoom = tab.zoom;
                    *tab = Tab::new(tab.id, tab.private, zoom);
                    self.forget_view(view);
                    // What was the page's goes with it.
                    if let Some(menu) = self.page_menu.take() {
                        self.engine.menu_reply(menu.request, None);
                    }
                    self.find = None;
                    if self.fullscreen {
                        self.leave_fullscreen();
                    }
                }
                self.focus_address(Some(""));
            }
        }
    }

    /// Zooms the shown page a step in (`Some(true)`), out, or back to the
    /// settings' (`None`).
    pub fn zoom(&mut self, step: Option<bool>) {
        let default = self.store.settings.zoom;
        let Some(tab) = self.tabs.current_mut() else { return };
        tab.zoom = match step {
            Some(up) => settings::zoom_step(tab.zoom, up),
            None => default,
        };
        let z = tab.zoom;
        if let Some(v) = tab.view {
            self.engine.zoom(v, f64::from(z) / 100.0);
        }
        self.note(format!("Zoom {z}%"));
    }

    pub fn toggle_bookmark(&mut self) {
        let Some(tab) = self.current().filter(|t| !t.is_new()) else { return };
        let (u, title) = (tab.url.clone(), tab.name());
        let kept = self.store.bookmarks.toggle(&u, &title);
        self.store.changed(Kept::Bookmarks, Self::now());
        self.note(if kept { "Bookmarked" } else { "Bookmark removed" });
    }

    pub fn find(&mut self, text: &str, case_sensitive: bool) {
        self.find = Some((text.to_string(), case_sensitive));
        if let Some(v) = self.current().and_then(|t| t.view) {
            self.engine.find(v, (!text.is_empty()).then_some(text), case_sensitive);
        }
    }

    pub fn find_next(&mut self, backwards: bool) {
        if let Some(v) = self.current().and_then(|t| t.view) {
            self.engine.find_next(v, backwards);
        }
    }

    pub fn close_find(&mut self) {
        if self.find.take().is_some() {
            if let Some(v) = self.current().and_then(|t| t.view) {
                self.engine.find(v, None, false);
            }
            if let Some(t) = self.tabs.current_mut() {
                t.found = None;
            }
        }
        self.focus = Focus::Page;
    }

    pub fn toggle_fullscreen(&mut self) {
        if self.fullscreen {
            self.leave_fullscreen();
        } else {
            self.fullscreen = true;
            self.want_state = Some(WindowState::Fullscreen);
        }
    }

    fn leave_fullscreen(&mut self) {
        // The window is as it was before (`end_frame`).
        self.want_state = Some(WindowState::Normal);
        self.left_fullscreen();
    }

    /// The window is full screen no more: neither is the browser, nor any
    /// page that was.
    fn left_fullscreen(&mut self) {
        self.fullscreen = false;
        for t in self.tabs.iter_mut() {
            if std::mem::take(&mut t.fullscreen)
                && let Some(v) = t.view
            {
                self.engine.fullscreen(v, false);
            }
        }
    }

    /// Follows the window's state, which the window system changes too
    /// (Super+Down takes a window out of full screen): the browser is not
    /// left without its tabs and toolbar in a window, nor a page thinking
    /// it fills the screen.
    fn track_window(&mut self, ui: &Ui) {
        let state = ui.window_state();
        // Minimised, it is still what it was, and is again when it is back.
        if state == WindowState::Minimized {
            return;
        }
        let was = std::mem::replace(&mut self.window_state, state);
        if was == WindowState::Fullscreen && state != was && self.fullscreen && self.want_state.is_none() {
            self.left_fullscreen();
        }
    }

    /// Runs `script` in the shown page; its result comes as
    /// `scripts[number]`.
    pub fn run_script(&mut self, script: &str) -> Option<u64> {
        let view = self.current().and_then(|t| t.view)?;
        let n = self.next_script;
        self.next_script += 1;
        self.scripts.insert(n, Script::Waiting);
        self.engine.run_script(view, n, script);
        Some(n)
    }

    // --- the address bar's suggestions -----------------------------------

    pub fn suggest(&mut self) {
        let typed = self.address.text.trim().to_string();
        self.address.selected = None;
        self.address.suggestions.clear();
        if typed.is_empty() || !self.address.editing {
            return;
        }
        let now = Self::wall_clock();
        let mut out: Vec<Suggestion> = Vec::new();
        if let Some(address::Meaning::Search(words)) = address::interpret(&typed) {
            out.push(Suggestion {
                url: self.store.settings.engine().results(&words),
                title: words,
                bookmarked: false,
                search: true,
            });
        }
        for b in self.store.bookmarks.suggest(&typed, 3) {
            out.push(Suggestion { url: b.url.clone(), title: b.title.clone(), bookmarked: true, search: false });
        }
        for e in self.store.history.suggest(&typed, now, 8) {
            if out.len() >= 7 {
                break;
            }
            if !out.iter().any(|s| s.url == e.url) {
                out.push(Suggestion { url: e.url.clone(), title: e.title.clone(), bookmarked: false, search: false });
            }
        }
        self.address.suggestions = out;
    }

    // --- the engine's events ---------------------------------------------

    pub fn engine_events(&mut self) {
        for event in self.engine.events() {
            self.event(event);
        }
    }

    fn event(&mut self, event: Event) {
        let shown_view = self.current().and_then(|t| t.view);
        match &event {
            Event::Title(view, title) => {
                // The title is that of the page the view holds, whatever
                // address the tab is on its way to.
                let (url, private) = match self.tab_of(*view) {
                    Some(t) => {
                        t.apply(&event);
                        (t.committed.clone().unwrap_or_else(|| t.url.clone()), t.private)
                    }
                    None => return,
                };
                if !private && !title.is_empty() {
                    self.store.history.retitle(&url, title);
                    self.store.changed(Kept::History, Self::now());
                }
            }
            Event::Load(view, engine::Load::Committed) => {
                let Some(tab) = self.tab_of(*view) else { return };
                tab.apply(&event);
                let (url, title, private) = (tab.url.clone(), tab.title.clone(), tab.private);
                if !private {
                    self.store.history.visit(&url, &title, Self::wall_clock());
                    self.store.changed(Kept::History, Self::now());
                }
                if shown_view == Some(*view) {
                    self.sync_address();
                }
            }
            Event::Uri { view, .. } | Event::LoadFailed { view, .. } | Event::TlsError { view, .. } => {
                if let Some(t) = self.tab_of(*view) {
                    t.apply(&event);
                }
                // A page that failed for want of a network, which came (or
                // changed) while it was loading: it may load now, and no
                // news of the network will come to say so.
                if let Event::LoadFailed { uri, failure: engine::Failure::Network | engine::Failure::Host, .. } = &event
                    && let Some(i) = self.index_of(*view)
                    && self.tabs.get(i).is_some_and(|t| t.network_seen != self.network.changes)
                    && self.network.up()
                {
                    self.go(i, &uri.clone());
                }
                if shown_view == Some(*view) {
                    self.sync_address();
                }
            }
            Event::NewView { view, opener } => {
                let private = self.tab_of(*opener).is_some_and(|t| t.private);
                let at_opener = self.index_of(*opener).is_some_and(|i| i == self.tabs.shown());
                let mut tab = Tab::new(self.next_tab, private, self.store.settings.zoom);
                self.next_tab += 1;
                tab.view = Some(*view);
                tab.url = String::new();
                // Its blank page is its opener's to write in: where the
                // opener sends it is shown once that page has come.
                tab.committed = Some(String::new());
                self.tabs.open(tab, at_opener, true);
                self.after_switch();
            }
            Event::OpenLink { view, uri, shown } => {
                // Next to its page's tab if that is the one shown, and as
                // private as it is.
                let Some(opener) = self.index_of(*view) else { return };
                let private = self.tabs.get(opener).is_some_and(|t| t.private);
                let tab = Tab::new(self.next_tab, private, self.store.settings.zoom);
                self.next_tab += 1;
                let i = self.tabs.open(tab, opener == self.tabs.shown(), *shown);
                // The link's address as it is: what the address bar's text
                // means is not asked of it.
                self.go(i, uri);
                if *shown {
                    self.after_switch();
                    self.focus = Focus::Page;
                }
            }
            Event::Close(view) => {
                // The page may go: it closed itself, or was asked whether
                // its tab may close, or the window with all its tabs, which
                // stay until every page has answered.
                if self.quitting.is_some() {
                    self.may_close(*view);
                } else if let Some(i) = self.index_of(*view) {
                    self.drop_tab(i);
                }
            }
            Event::Fullscreen(view, on) => {
                let Some(tab) = self.tab_of(*view) else { return };
                tab.fullscreen = *on;
                if *on && shown_view == Some(*view) {
                    self.fullscreen = true;
                    self.want_state = Some(WindowState::Fullscreen);
                    self.engine.fullscreen(*view, true);
                } else if !*on {
                    self.engine.fullscreen(*view, false);
                    if self.fullscreen {
                        self.fullscreen = false;
                        self.want_state = Some(WindowState::Normal);
                    }
                }
            }
            Event::Dialog { view, request, kind, message, default } => {
                // A page told to show no more dialogs is answered as if
                // each were dismissed (leaving it is still the user's to
                // say); from its second on, the user may tell it so.
                let leave = *kind == engine::Dialog::Leave;
                let said = self.tab_of(*view).map(|tab| {
                    let hushed = tab.hushed && !leave;
                    let again = tab.dialogs > 0 && !leave;
                    if !hushed {
                        tab.dialogs = tab.dialogs.saturating_add(1);
                    }
                    (hushed, again)
                });
                // A page asked whether to leave it because the user closes
                // its tab, or the window, asks in front: the answer is
                // awaited.
                let wanted =
                    self.closing.contains(view) || self.quitting.as_ref().is_some_and(|(w, _)| w.contains(view));
                if leave
                    && wanted
                    && let Some(i) = self.index_of(*view)
                {
                    self.show_tab(i);
                }
                match said {
                    Some((false, again)) => {
                        let site = self.site_of(*view);
                        self.ask(*view, Modal::dialog(*request, *kind, message, default, site, again));
                    }
                    Some((true, _)) | None => self.engine.dialog_reply(*request, false, None),
                }
            }
            Event::Permission { view, request, kind, site } => {
                // What Veda cannot give a page is refused at once: its
                // location, notifications, cameras and microphones.
                use engine::Permission as P;
                match kind {
                    P::Storage => self.ask(*view, Modal::permission(*request, *kind, site)),
                    P::Geolocation | P::Notifications | P::DeviceInfo | P::Media | P::Other => {
                        self.engine.permission_reply(*request, false)
                    }
                }
            }
            Event::Auth { view, request, host, realm, proxy } => {
                self.ask(*view, Modal::auth(*request, host, realm, *proxy));
            }
            Event::FileChooser { view, request, multiple, .. } => {
                self.ask(*view, Modal::files(*request, *multiple));
            }
            Event::OptionMenu { view, request, items, at } => {
                if shown_view != Some(*view) {
                    self.engine.menu_reply(*request, None);
                    return;
                }
                let x = self.page_rect.x + at.0;
                let y = self.page_rect.y + at.1 + at.3;
                self.open_page_menu(*request, items.clone(), (x, y), true);
            }
            Event::ContextMenu { view, request, items, .. } => {
                if shown_view != Some(*view) {
                    self.engine.menu_reply(*request, None);
                    return;
                }
                // At the pointer, which asked for it; asked for from the
                // keyboard with the pointer elsewhere, at the page's corner.
                let on_page = |&(x, y): &(i32, i32)| self.page_rect.contains(x, y);
                let at = self.pointer.filter(on_page).unwrap_or((self.page_rect.x + 8, self.page_rect.y + 8));
                self.open_page_menu(*request, items.clone(), at, false);
            }
            Event::Print(view) => {
                if shown_view == Some(*view) {
                    self.note("Printing is not available yet");
                }
            }
            Event::MenuClosed(request) => {
                if self.page_menu.as_ref().is_some_and(|m| m.request == *request) {
                    self.page_menu = None;
                }
            }
            Event::Download { view, request, uri, suggested, size } => {
                self.download_of(*view, *request, uri, suggested, *size)
            }
            Event::DownloadProgress { request, received, fraction } => {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.request == *request) {
                    d.received = *received;
                    d.fraction = *fraction;
                }
            }
            Event::DownloadDone { request, end, path } => {
                let Some(d) = self.downloads.iter_mut().find(|d| d.request == *request) else { return };
                d.end = Some(end.clone());
                if let Some(p) = path {
                    d.path = p.clone();
                }
                let name = d.name.clone();
                match end {
                    engine::DownloadEnd::Done => self.note(format!("Downloaded {name}")),
                    engine::DownloadEnd::Failed(why) => self.note(format!("{name} could not be downloaded: {why}")),
                    engine::DownloadEnd::Cancelled => {}
                }
            }
            Event::ScriptResult { request, result, .. } => {
                if let Some(s) = self.scripts.get_mut(request) {
                    *s = Script::Done(result.clone());
                }
            }
            Event::Clipboard(text) => self.copied = Some(text.clone()),
            Event::Frame(_) => {}
            Event::Load(view, _)
            | Event::Progress(view, _)
            | Event::History { view, .. }
            | Event::Security(view, _)
            | Event::Cursor(view, _)
            | Event::Icon { view, .. }
            | Event::Hover(view, _)
            | Event::Tooltip(view, _)
            | Event::Crashed(view, _)
            | Event::Found(view, _)
            | Event::InsecureContent(view) => {
                if let Some(t) = self.tab_of(*view) {
                    t.apply(&event);
                }
            }
        }
    }

    /// The host of `view`'s page, for a dialog to say whose it is.
    fn site_of(&mut self, view: ViewId) -> String {
        self.tab_of(view).map(|t| t.site()).unwrap_or_default()
    }

    /// How many questions of pages wait at most: one more is answered as
    /// if it were dismissed.
    const ASKS: usize = 32;

    /// How long a window that closes waits for its pages to say it may, or
    /// to ask the user: WebKit answers for a page that does not within a
    /// twentieth of a second.
    const QUIT_WAIT_NS: u64 = 2_000_000_000;

    /// The page of `view` asks the user something (`modal`): now, if its
    /// tab is the one shown and nothing else is up, or once that is so. A
    /// page in a tab behind does not bring itself to the front by asking:
    /// its tab is marked ([`Browser::asks`]), and asks when the user comes
    /// to it. Each question is answered, sooner or later (or goes with its
    /// tab): a page waits for its answer.
    fn ask(&mut self, view: ViewId, modal: Modal) {
        let shown = self.current().and_then(|t| t.view) == Some(view);
        if self.modal.is_none() && shown {
            self.asking = Some(view);
            self.modal = Some(modal);
        } else if self.asks.len() < Self::ASKS {
            self.asks.push_back((view, modal));
        } else {
            self.dismiss(modal);
        }
    }

    /// Whether the page of `view` waits to ask the user something.
    pub fn asks(&self, view: ViewId) -> bool {
        self.asks.iter().any(|(v, _)| *v == view)
    }

    /// Whether the page of `view` asks the user whether to leave it, now or
    /// once they come to its tab.
    pub fn asks_to_leave(&self, view: ViewId) -> bool {
        let now = self.asking == Some(view) && self.modal.as_ref().is_some_and(Modal::leaves);
        now || self.asks.iter().any(|(v, modal)| *v == view && modal.leaves())
    }

    /// Answers what a page asked as if the user had dismissed it.
    fn dismiss(&mut self, modal: Modal) {
        match modal {
            Modal::Dialog { request, .. } => self.engine.dialog_reply(request, false, None),
            Modal::Permission { request, .. } => self.engine.permission_reply(request, false),
            Modal::Downloads { view, .. } => self.several(view, "", None),
            Modal::Auth { request, .. } => self.engine.auth_reply(request, None),
            Modal::Files { request, .. } => self.engine.files_reply(request, &[]),
            Modal::History { .. } | Modal::Bookmarks { .. } | Modal::Settings(_) | Modal::About => {}
        }
    }

    /// Nothing is up any more: the next question of the shown tab's page
    /// is, if one waits (`true`).
    fn next_ask(&mut self) -> bool {
        if self.modal.is_some() {
            return false;
        }
        self.asking = None;
        let Some(shown) = self.current().and_then(|t| t.view) else { return false };
        let Some(i) = self.asks.iter().position(|(v, _)| *v == shown) else { return false };
        let Some((view, modal)) = self.asks.remove(i) else { return false };
        self.asking = Some(view);
        self.modal = Some(modal);
        true
    }

    /// The window comes to the front at the next frame, as it is (maximised,
    /// if it is): there is something in it for the user.
    pub fn come_forward(&mut self) {
        self.want_front = true;
    }

    /// Shows a window of the browser's own (its history, its settings). What
    /// a page asks meanwhile waits, and so does what one was asking.
    pub fn show_modal(&mut self, modal: Modal) {
        if let (Some(view), Some(old)) = (self.asking.take(), self.modal.take()) {
            self.asks.push_front((view, old));
        }
        self.modal = Some(modal);
    }

    /// The user answered the dialog of the page that asks, and told it to
    /// ask no more.
    pub fn hush(&mut self) {
        if let Some(view) = self.asking
            && let Some(tab) = self.tab_of(view)
        {
            tab.hushed = true;
        }
    }

    fn open_page_menu(&mut self, request: Request, items: Vec<MenuItem>, at: (i32, i32), options: bool) {
        if let Some(old) = self.page_menu.take() {
            self.engine.menu_reply(old.request, None);
        }
        self.page_menu = Some(PageMenu { request, items, at, options, opened: false });
    }

    /// How many downloads wait at most for the user to say whether their
    /// sites may download several files: one more is given up.
    const HELD: usize = 64;

    /// The engine has a download, of the page of `view` if it began in one.
    /// A page's first since the user did something in it (or sent the tab
    /// there) is the user's, as far as the browser can tell, and begins;
    /// more are the page's own, and a page could fill the disk with them:
    /// the user is asked once whether the site may download several files,
    /// and they wait for the answer.
    fn download_of(&mut self, view: Option<ViewId>, request: Request, uri: &str, suggested: &str, size: Option<u64>) {
        let Some((view, tab)) = view.and_then(|v| Some((v, self.tab_of(v)?))) else {
            return self.download(request, uri, suggested, size);
        };
        let first = tab.downloads == 0;
        tab.downloads = tab.downloads.saturating_add(1);
        match (first, tab.several) {
            (true, _) | (false, Some(true)) => self.download(request, uri, suggested, size),
            (false, Some(false)) => self.engine.download_reply(request, None),
            (false, None) if self.held.len() >= Self::HELD => self.engine.download_reply(request, None),
            (false, None) => {
                let asked = self.held.iter().any(|h| h.0 == view);
                self.held.push((view, request, uri.to_string(), suggested.to_string(), size));
                if !asked {
                    let site = self.site_of(view);
                    self.ask(view, Modal::Downloads { view, site });
                }
            }
        }
    }

    /// The user said whether `site`, whose page `view` has, may download
    /// several files on its own (`None`: nothing; the question went with
    /// its page): the downloads that waited for the answer begin, or are
    /// given up, and the tab keeps the answer while it is on that site.
    pub fn several(&mut self, view: ViewId, site: &str, allow: Option<bool>) {
        if allow.is_some()
            && let Some(tab) = self.tab_of(view)
            && tab.site() == site
        {
            tab.several = allow;
        }
        let (theirs, rest) = std::mem::take(&mut self.held).into_iter().partition(|h| h.0 == view);
        self.held = rest;
        for (_, request, uri, suggested, size) in theirs {
            if allow == Some(true) {
                self.download(request, &uri, &suggested, size);
            } else {
                self.engine.download_reply(request, None);
            }
        }
    }

    /// The user did something in the shown page (a press, a key, a choice
    /// from its menu): the download that follows is theirs.
    pub fn acted(&mut self) {
        if let Some(tab) = self.tabs.current_mut() {
            tab.downloads = 0;
        }
    }

    /// A download begins: it goes to the Downloads folder, under a name
    /// of its own.
    fn download(&mut self, request: Request, uri: &str, suggested: &str, size: Option<u64>) {
        let dir = store::downloads_dir();
        let _ = std::fs::create_dir_all(&dir);
        let name = downloads::file_name(suggested, uri);
        // Not one that is there, nor one another download is to have.
        let taken = |n: &str| dir.join(n).exists() || self.downloads.iter().any(|d| d.name == n && d.end.is_none());
        let name = downloads::unique(&name, taken);
        let path = dir.join(&name).to_string_lossy().into_owned();
        self.engine.download_reply(request, Some(&path));
        self.note(format!("Downloading {name}"));
        self.downloads.push(Download { request, name, path, received: 0, size, fraction: 0.0, end: None });
        // The list keeps the latest: of more, the oldest that have ended
        // go from it (their files stay where they are).
        let mut over = self.downloads.len().saturating_sub(Self::DOWNLOADS_LISTED);
        self.downloads.retain(|d| {
            let goes = over > 0 && d.end.is_some();
            over -= usize::from(goes);
            !goes
        });
    }

    /// How many downloads the list keeps.
    const DOWNLOADS_LISTED: usize = 200;

    /// Shows the folder downloads go to, in Files.
    pub fn show_downloads_folder(&mut self) {
        let dir = store::downloads_dir();
        let _ = std::fs::create_dir_all(&dir);
        let shown = proto::connect(launcher::NAME)
            .ok()
            .and_then(|channel| {
                launcher::Client::new(channel).launch_app("files".into(), vec![dir.to_string_lossy().into_owned()]).ok()
            })
            .is_some_and(|started| started.is_ok());
        if shown {
            self.downloads_open = false;
        } else {
            self.note("Files could not be opened");
        }
    }

    // --- input to the page ------------------------------------------------

    /// The window's input this frame, as it came: the browser's shortcuts,
    /// and what goes to the page.
    pub fn input(&mut self, ui: &mut Ui) {
        let events = ui.input.events.clone();
        let menus = self.modal.is_some() || self.page_menu.is_some();
        for ev in &events {
            match ev {
                WindowEvent::Focus { focused } => {
                    self.window_focused = *focused;
                    if *focused {
                        // What was copied in another window meanwhile is
                        // what a page pastes.
                        self.sync_clipboard(ui);
                    } else {
                        // The keys held come up in another window.
                        self.release_keys();
                    }
                }
                WindowEvent::Key { code, pressed: true, repeat, modifiers, text } => {
                    if *repeat && self.swallowed.contains(code) {
                        // The browser's still, whatever is held with it by
                        // now: it never turns into typing in the page.
                        if Self::steps(*code) {
                            self.shortcut(*code, *modifiers, true, ui);
                        }
                        continue;
                    }
                    if self.shortcut(*code, *modifiers, *repeat, ui) {
                        if !self.swallowed.contains(code) {
                            self.swallowed.push(*code);
                        }
                        continue;
                    }
                    if self.focus == Focus::Page && !menus {
                        self.key_to_page(*code, *modifiers, text, ui);
                    }
                }
                WindowEvent::Key { code, pressed: false, modifiers, .. } => {
                    self.swallowed.retain(|c| c != code);
                    self.key_up_to_page(*code, *modifiers);
                }
                WindowEvent::PointerMove { x, y } => {
                    self.pointer = Some((*x, *y));
                    if !menus {
                        self.pointer_to_page(*x, *y, None, ui.input.modifiers);
                    }
                }
                WindowEvent::PointerButton { x, y, button, pressed, clicks } => {
                    self.pointer = Some((*x, *y));
                    // The page's menu, which the right button opens, may
                    // paste.
                    if *pressed && *button == 1 && !menus {
                        self.sync_clipboard(ui);
                    }
                    if !menus || !*pressed {
                        self.pointer_to_page(*x, *y, Some((*button, *pressed, *clicks)), ui.input.modifiers);
                    }
                }
                WindowEvent::PointerLeave {} => {
                    if !self.captured.iter().any(|c| *c)
                        && let Some(v) = self.page_view()
                    {
                        self.engine.pointer(v, Pointer::Leave, 0.0, 0.0, 0);
                    }
                }
                WindowEvent::Scroll { dx, dy } => {
                    if menus {
                        continue;
                    }
                    let Some((x, y)) = self.pointer.filter(|&(x, y)| self.page_rect.contains(x, y)) else { continue };
                    let m = ui.input.modifiers;
                    // Ctrl and the wheel zoom the page, a step a notch.
                    if m & keys::modifiers::CTRL != 0 && *dy != 0 {
                        for _ in 0..dy.unsigned_abs().min(4) {
                            self.zoom(Some(*dy > 0));
                        }
                        continue;
                    }
                    let Some(v) = self.page_view() else { continue };
                    // Horizontal turns are to the right, Veda's way, and
                    // left, WebKit's; Shift turns the wheel sideways.
                    let (mut sx, mut sy) = (-f64::from(*dx), f64::from(*dy));
                    if m & keys::modifiers::SHIFT != 0 && sx == 0.0 {
                        (sx, sy) = (sy, 0.0);
                    }
                    let (px, py) = self.to_page(x, y);
                    self.engine.scroll(v, px, py, sx, sy, m);
                }
                _ => {}
            }
        }
    }

    /// The shown tab's view, if its page is what is shown (not an error
    /// page of the browser's).
    fn page_view(&self) -> Option<ViewId> {
        self.current().filter(|t| t.problem.is_none()).and_then(|t| t.view)
    }

    fn to_page(&self, x: i32, y: i32) -> (f64, f64) {
        (f64::from(x - self.page_rect.x), f64::from(y - self.page_rect.y))
    }

    fn pointer_to_page(&mut self, x: i32, y: i32, button: Option<(u8, bool, u8)>, modifiers: u32) {
        let inside = self.page_rect.contains(x, y) && !self.overlays.iter().any(|o| o.contains(x, y));
        let held = self.captured.iter().any(|c| *c);
        let Some(view) = self.page_view() else { return };
        let (px, py) = self.to_page(x, y);
        match button {
            None if inside || held => self.engine.pointer(view, Pointer::Move, px, py, modifiers),
            None => {}
            Some((b, pressed, clicks)) => {
                let i = usize::from(b.min(2));
                // Veda's 0, 1 and 2 are left, right and middle; WebKit's
                // 1, 3 and 2.
                let button = [1, 3, 2][i];
                if pressed && inside {
                    self.acted();
                    self.captured[i] = true;
                    if self.focus != Focus::Page {
                        self.focus = Focus::Page;
                        self.address.editing = false;
                        self.sync_address();
                    }
                    self.engine.pointer(
                        view,
                        Pointer::Down { button, clicks: u32::from(clicks.max(1)) },
                        px,
                        py,
                        modifiers,
                    );
                } else if !pressed && self.captured[i] {
                    self.captured[i] = false;
                    self.engine.pointer(view, Pointer::Up { button }, px, py, modifiers);
                }
            }
        }
    }

    /// The engine's clipboard, which pages paste from, becomes the
    /// system's, if that has text: the window system shows it to the window
    /// that has the keyboard alone, so the engine's is brought up to date
    /// as the window gets the keyboard, and before a page may paste.
    fn sync_clipboard(&mut self, ui: &mut Ui) {
        let text = ui.clipboard();
        if !text.is_empty() {
            self.engine.clipboard(&text);
        }
    }

    /// A key goes down in the page (or repeats there).
    fn key_to_page(&mut self, code: u16, modifiers: u32, text: &str, ui: &mut Ui) {
        let Some(view) = self.page_view() else { return };
        // A paste pastes the system's clipboard.
        let ctrl = modifiers & keys::modifiers::CTRL != 0;
        let shift = modifiers & keys::modifiers::SHIFT != 0;
        if (ctrl && code == code::V) || (shift && code == code::INSERT) {
            let text = ui.clipboard();
            self.engine.clipboard(&text);
        }
        let k = keys::key(code, text, modifiers);
        // A key that went down in another view (the tab changed under it)
        // comes up there first.
        if let Some(i) = self.page_keys.iter().position(|(c, v, _)| *c == code && *v != view) {
            let (_, old, was) = self.page_keys.swap_remove(i);
            self.engine.key(old, false, was.keycode, was.keysym, modifiers);
        }
        let repeats = match self.page_keys.iter_mut().find(|(c, ..)| *c == code) {
            Some(held) => {
                held.2 = k;
                true
            }
            None => {
                self.page_keys.push((code, view, k));
                false
            }
        };
        if !repeats {
            self.acted();
        }
        self.engine.key(view, true, k.keycode, k.keysym, modifiers);
        // The Menu key, and Shift+F10, ask for the menu of what has the
        // keyboard in the page, as the pointer's other button does for
        // what it is on.
        if !repeats && (code == code::COMPOSE || (shift && code == code::F10)) {
            self.engine.context_menu_key(view);
        }
    }

    /// A key comes up: the page that saw it go down sees it, as the key it
    /// went down as (a release types nothing to tell it by).
    fn key_up_to_page(&mut self, code: u16, modifiers: u32) {
        if let Some(i) = self.page_keys.iter().position(|(c, ..)| *c == code) {
            let (_, view, k) = self.page_keys.swap_remove(i);
            self.engine.key(view, false, k.keycode, k.keysym, modifiers);
        }
    }

    /// The keys held are held no more, as far as the browser will hear (its
    /// window lost the keyboard): the pages that saw them go down see them
    /// come up.
    fn release_keys(&mut self) {
        for (_, view, k) in std::mem::take(&mut self.page_keys) {
            self.engine.key(view, false, k.keycode, k.keysym, 0);
        }
        self.swallowed.clear();
    }

    /// Whether the shortcut of `code` is one a key held repeats: those that
    /// go step by step (the next tab, a step of zoom, the next match).
    /// Another is done once however long its key is held: Ctrl+D held would
    /// keep and forget a bookmark by turns, Ctrl+W close every tab.
    fn steps(code: u16) -> bool {
        matches!(
            code,
            code::TAB
                | code::PAGEDOWN
                | code::PAGEUP
                | code::EQUAL
                | code::KPPLUS
                | code::MINUS
                | code::KPMINUS
                | code::G
        )
    }

    /// The browser's own shortcuts; `true` if `code` was one. A key held
    /// (`repeat`) repeats only those that go step by step ([`Self::steps`]).
    fn shortcut(&mut self, code: u16, modifiers: u32, repeat: bool, ui: &mut Ui) -> bool {
        use keys::modifiers as m;
        let ctrl = modifiers & m::CTRL != 0;
        let shift = modifiers & m::SHIFT != 0;
        let alt = modifiers & m::ALT != 0;
        if self.modal.is_some() || (repeat && !Self::steps(code)) {
            return false;
        }
        match (code, ctrl, shift, alt) {
            (code::T, true, true, false) => self.reopen_closed(),
            (code::T, true, false, false) => self.new_tab(false),
            (code::N, true, true, false) => self.new_tab(true),
            (code::W, true, false, false) | (code::F4, true, false, false) => self.close_tab(self.tabs.shown()),
            (code::TAB, true, s, false) => self.cycle(!s),
            (code::PAGEDOWN, true, false, false) => self.cycle(true),
            (code::PAGEUP, true, false, false) => self.cycle(false),
            (code::KEY_1..=code::KEY_8, true, false, false) => self.show_tab(usize::from(code - code::KEY_1)),
            (code::KEY_9, true, false, false) => self.show_tab(self.tabs.len().saturating_sub(1)),
            (code::L, true, false, false) | (code::D, false, false, true) | (code::F6, false, false, false) => {
                self.focus_address(None);
                ui.focus_text_input("address");
                let len = self.address.text.len();
                ui.set_text_input_selection("address", 0, len);
            }
            (code::R, true, s, false) => self.reload(s),
            (code::F5, false, s, false) => self.reload(s),
            (code::F5, true, _, false) => self.reload(true),
            (code::ESC, false, false, false) => {
                if self.downloads_open {
                    self.downloads_open = false;
                } else if self.find.is_some() {
                    self.close_find();
                } else if self.fullscreen {
                    self.leave_fullscreen();
                } else if self.current().is_some_and(|t| t.loading) {
                    self.stop();
                } else if self.focus == Focus::Address {
                    self.address.editing = false;
                    self.sync_address();
                    self.focus = Focus::Page;
                    ui.state.focus = None;
                } else {
                    // The page's own (closing its dialog, leaving a game).
                    return false;
                }
            }
            (code::LEFT, false, false, true) => self.back(),
            (code::RIGHT, false, false, true) => self.forward(),
            (code::HOME, false, false, true) => self.home(),
            (code::F, true, false, false) => {
                if self.find.is_none() {
                    self.find = Some((String::new(), false));
                }
                self.focus = Focus::Find;
                ui.focus_text_input("find");
            }
            (code::F3, false, s, false) | (code::G, true, s, false) => {
                if self.find.is_some() {
                    self.find_next(s);
                } else {
                    return false;
                }
            }
            (code::EQUAL, true, _, false) | (code::KPPLUS, true, _, false) => self.zoom(Some(true)),
            (code::MINUS, true, _, false) | (code::KPMINUS, true, _, false) => self.zoom(Some(false)),
            (code::KEY_0, true, false, false) | (code::KP0, true, false, false) => self.zoom(None),
            (code::F11, false, false, false) => self.toggle_fullscreen(),
            (code::D, true, false, false) => self.toggle_bookmark(),
            (code::H, true, false, false) => self.show_modal(Modal::History { query: String::new() }),
            (code::O, true, true, false) | (code::B, true, true, false) => {
                self.show_modal(Modal::Bookmarks { query: String::new() })
            }
            (code::J, true, false, false) => {
                // The downloads open from the toolbar, which full screen
                // has not.
                if self.fullscreen {
                    self.leave_fullscreen();
                }
                self.downloads_open = !self.downloads_open;
            }
            _ => return false,
        }
        true
    }

    // --- keeping the engine's view as the window shows it ------------------

    /// Tells the engine what the window shows: which view, how large,
    /// whether it has the keyboard.
    pub fn sync_view(&mut self) {
        let shown = self.current().and_then(|t| t.view);
        if shown != self.told_shown {
            if let Some(old) = self.told_shown {
                self.engine.show(old, false);
                self.engine.focus(old, false, false);
            }
            if let Some(new) = shown {
                self.engine.show(new, true);
            }
            self.told_shown = shown;
            self.told_focus = None;
        }
        let Some(view) = shown else { return };
        let size = (self.page_rect.w.max(1), self.page_rect.h.max(1));
        if let Some(tab) = self.tabs.current_mut()
            && tab.size != size
        {
            tab.size = size;
            self.engine.resize(view, size.0, size.1, 1.0);
        }
        let active = self.window_focused;
        let focused = active && self.focus == Focus::Page && self.modal.is_none();
        if self.told_focus != Some((view, active, focused)) {
            self.engine.focus(view, active, focused);
            self.told_focus = Some((view, active, focused));
        }
    }

    // --- what the frame does after the drawing ------------------------------

    pub fn end_frame(&mut self, ui: &mut Ui) {
        if let Some(text) = self.copied.take() {
            ui.set_clipboard(&text);
        }
        // What a page asked while another question was up is asked now
        // that it is answered: in the next frame, which follows at once.
        if self.next_ask() {
            ui.repaint();
        }
        // The window closes once its pages said it may; a page that neither
        // says so nor asks the user in good time is not waited for.
        if let Some((_, since)) = self.quitting {
            let asked = self.modal.iter().chain(self.asks.iter().map(|(_, m)| m)).any(Modal::leaves);
            let late = since.saturating_add(Self::QUIT_WAIT_NS);
            if !asked && Self::now() >= late {
                self.quit = true;
            } else if !asked {
                ui.repaint_at(late);
            }
        }
        if self.quit {
            ui.close_window();
        }
        if let Some(state) = self.want_state.take() {
            let now = ui.window_state();
            let state = match state {
                WindowState::Fullscreen => {
                    if now != WindowState::Fullscreen {
                        self.before_fullscreen = if now == WindowState::Maximized { now } else { WindowState::Normal };
                    }
                    state
                }
                // Out of full screen: maximised again, if it was.
                _ => self.before_fullscreen,
            };
            ui.set_window_state(state);
        }
        if std::mem::take(&mut self.want_front) {
            ui.activate();
        }
        let now = Self::now();
        if self.network.rewatch(now) {
            self.retry_unreached();
        }
        // The window's title is drawn by the window system, with the
        // interface's own fonts: a page's title in a script they lack (the
        // tab shows it, in Noto's) gives way to its site's name there.
        let named = |t: &Tab| Some(t.name()).filter(|name| crate::fonts::plain(name)).unwrap_or_else(|| t.site());
        let title = match self.current().map(|t| (t.private, named(t))) {
            Some((true, name)) if !name.is_empty() => format!("{name} — Private browsing"),
            Some((true, _)) => "Private browsing".into(),
            Some((false, name)) if !name.is_empty() => format!("{name} — Browser"),
            _ => "Browser".into(),
        };
        ui.set_title(&title);
        // The tabs to open again are kept as they change, not only as the
        // browser closes: it may stop without closing.
        let session = self.session();
        self.store.keep_session(session, now);
        if self.starting.is_some_and(|at| now >= at) {
            self.starting = None;
            Store::started();
        }
        self.store.save(now, false);
        // What moves on its own: a load's spinner, a toast, a write due, the
        // network service to watch again.
        let mut next = self.store.due();
        if self.tabs.iter().any(|t| t.loading) || self.downloads.iter().any(|d| d.end.is_none()) {
            next = Some(next.map_or(now + 50_000_000, |n| n.min(now + 50_000_000)));
        }
        if let Some((_, until)) = &self.toast {
            next = Some(next.map_or(*until, |n| n.min(*until)));
        }
        if let Some(at) = self.network.rewatch_due() {
            next = Some(next.map_or(at, |n| n.min(at)));
        }
        if let Some(at) = self.starting {
            next = Some(next.map_or(at, |n| n.min(at)));
        }
        if let Some(at) = next {
            ui.repaint_at(at);
        }
    }

    /// The tabs to open again: those of the web that are not private.
    fn session(&self) -> Session {
        let kept = |t: &&Tab| !t.private && !t.is_new() && url::is_web(&t.url);
        let tabs: Vec<SavedTab> =
            self.tabs.iter().filter(kept).map(|t| SavedTab { url: t.url.clone(), title: t.title.clone() }).collect();
        let shown =
            self.current().map_or(0, |cur| self.tabs.iter().filter(kept).position(|t| t.id == cur.id).unwrap_or(0));
        Session { tabs, shown }
    }

    /// What closes with the window: the tabs to open again, the files.
    pub fn save_all(&mut self) {
        let now = Self::now();
        let session = self.session();
        self.store.keep_session(session, now);
        self.store.save(now, true);
        // It closes as it should: its next start opens its tabs again.
        Store::started();
        Store::ended();
    }

    /// Clears what the browser and its engine keep: `history`, and
    /// `what` of the engine's ([`engine::data`]).
    pub fn clear(&mut self, history: bool, what: u32) {
        if history {
            self.store.history.clear_since(0);
            self.store.changed(Kept::History, Self::now());
            self.closed.clear();
        }
        if what != 0 {
            self.engine.clear_data(what, 0);
        }
        self.note("Cleared");
    }
}

impl App for Browser {
    fn init(&mut self, window: &ui::window::Window) {
        // The pages are its subsurfaces.
        self.engine.set_window(window.id);
    }

    fn update(&mut self, ui: &mut Ui) {
        // A note past its time goes before the frame is drawn: the frame due
        // then is the last that would show it.
        if self.toast.as_ref().is_some_and(|(_, until)| Self::now() >= *until) {
            self.toast = None;
        }
        self.engine_events();
        self.track_window(ui);
        self.input(ui);
        crate::chrome::draw(self, ui);
        crate::page::draw(self, ui);
        crate::dialogs::draw(self, ui);
        self.sync_view();
        self.end_frame(ui);
    }

    fn wait_handles(&self) -> Vec<(RawHandle, u32)> {
        let mut out = vec![(self.engine.wake_handle(), abi::signals::SIGNALED)];
        // The network's news: index 1, while there are any.
        if let Some(h) = self.network.handle() {
            out.push((h, abi::signals::READABLE | abi::signals::PEER_CLOSED));
        }
        if let Some(i) = &self.instance {
            out.extend(i.wait_handles());
        }
        out
    }

    fn handle_signaled(&mut self, index: usize, _observed: u32) {
        if index == 0 {
            self.engine_events();
            return;
        }
        if index == 1 && self.network.handle().is_some() {
            if self.network.events(Self::now()) {
                self.retry_unreached();
            }
            return;
        }
        let requests = self.instance.as_mut().map(|i| i.requests()).unwrap_or_default();
        for urls in requests {
            if urls.is_empty() {
                self.new_tab(false);
            }
            for u in &urls {
                self.open(Some(u), false, false, true);
                self.focus = Focus::Page;
            }
            self.come_forward();
        }
    }

    /// The window closes once every page said it may, as a tab does
    /// ([`Browser::close_tab`]): a page that would lose what the user did
    /// there asks first, and the window stays with all its tabs if the user
    /// stays on one. Asked to close again meanwhile, it closes.
    fn close_requested(&mut self) -> bool {
        let views: Vec<ViewId> = self.tabs.iter().filter_map(|t| t.view).collect();
        if self.quit || self.quitting.is_some() || views.is_empty() {
            self.save_all();
            return true;
        }
        for view in &views {
            self.ask_to_close(*view);
        }
        self.quitting = Some((views, Self::now()));
        false
    }

    fn paints_every_pixel(&self) -> bool {
        true
    }

    fn agent_info(&self) -> Option<ui::agent::AppAgentInfo> {
        Some(crate::agent::info())
    }

    fn agent_state(&self) -> serde_json::Value {
        crate::agent::state(self)
    }

    fn agent_invoke(&mut self, action: &str, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        crate::agent::invoke(self, action, args)
    }
}
