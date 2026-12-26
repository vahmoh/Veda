// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Running UIs: [`Host`] drives one window (events, frame pacing, drawing);
//! [`run`] is the event loop for the common one-window [`App`], which also
//! serves the voice agent for apps that offer it something (see
//! [`crate::agent`]), and runs in the background when the agent started the
//! application so ([`crate::window::start_headless`]): the app's code is the
//! same either way, and only what the screen shows of it differs.
//!
//! A frame is drawn whole, and only what it changed of the frame on screen
//! is presented: a caret's blink, a fading hover or a clock's tick makes the
//! compositor redraw that, not the window. Where the window shows a
//! subsurface ([`crate::subsurface`]) only what is drawn over it costs the
//! frame, and the subsurface's own frames none. Frames are drawn when
//! something asks for one (input, a handle the app waits on, a repaint it
//! asked for), and once more after a frame that handled input, which may
//! have changed what was drawn before it was handled.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use abi::{RawHandle, WaitItem, signals};
use gfx::{DrawCache, Rect};
use proto::display::{self as dp, Cursor, MediaState, WindowEvent, WindowSpec};
use proto::input::MediaKey;

pub use crate::fonts::load_fonts;

use crate::agent::{AgentServer, AppAgentInfo, Registration};
use crate::fonts::SharedText;
use crate::subsurface::Shown;
use crate::theme::Theme;
use crate::ui::{Context, Input, Ui, UiState};
use crate::window::{Display, Window, WindowError, connect, start_headless};

/// An application with one main window.
pub trait App {
    /// Builds and draws one frame.
    fn update(&mut self, ui: &mut Ui);

    /// The user asked to close the window; return `true` to allow it.
    fn close_requested(&mut self) -> bool {
        true
    }

    /// Additional kernel objects to wait on (handle, signals).
    fn wait_handles(&self) -> Vec<(RawHandle, u32)> {
        Vec::new()
    }

    /// One of [`App::wait_handles`] was signalled; a frame follows.
    fn handle_signaled(&mut self, _index: usize, _observed: u32) {}

    /// Called once the window exists, before the first frame.
    fn init(&mut self, _window: &Window) {}

    /// Whether [`App::update`] paints every pixel of the window itself (a
    /// video's stage, a game's view): the frame is then not cleared to the
    /// theme's background first, which saves a write of the whole window.
    fn paints_every_pixel(&self) -> bool {
        false
    }

    /// What the app plays, for the media keys: `None` (the default) for
    /// nothing, else whether it plays or is paused, from the moment it has
    /// something to play. Asked after every round of events; the window
    /// system is told when it changes (`display::set_media`).
    fn media(&self) -> Option<MediaState> {
        None
    }

    /// A media key, for what the app plays ([`App::media`]), whichever
    /// window has the focus: while the window is minimised or headless and
    /// the screen locked too, so it comes between frames; a frame follows.
    fn media_key(&mut self, _key: MediaKey) {}

    /// What the app offers the voice agent: a summary and its actions.
    /// `None` (the default) keeps the app to itself.
    fn agent_info(&self) -> Option<AppAgentInfo> {
        None
    }

    /// What the app shows right now, for the agent (a JSON value).
    fn agent_state(&self) -> serde_json::Value {
        serde_json::Value::Null
    }

    /// Runs one of the actions from [`App::agent_info`] for the agent.
    /// `args` is a JSON object; the result is a JSON value for the agent
    /// (or a short explanation of what went wrong).
    fn agent_invoke(
        &mut self,
        _action: &str,
        _args: &serde_json::Value,
    ) -> Result<serde_json::Value, alloc::string::String> {
        Err("this app does not offer that".into())
    }

    /// Whether the app still works on the action it was asked last (a
    /// command that runs): what [`App::agent_invoke`] returned is then
    /// put aside, the app's frames go on, and the agent has the answer
    /// [`App::agent_finished`] gives, asked after every frame.
    fn agent_working(&self) -> bool {
        false
    }

    /// The answer to the action the app works on, once it has it.
    fn agent_finished(&mut self) -> Option<Result<serde_json::Value, alloc::string::String>> {
        None
    }

    /// The agent service went away while the app worked on an action:
    /// nobody waits for its answer any more.
    fn agent_gone(&mut self) {}

    /// What a call of an action that previews would do
    /// ([`crate::agent::Action::previews`]). Nothing runs.
    fn agent_preview(&mut self, _action: &str, _args: &serde_json::Value) -> proto::agent::Preview {
        crate::agent::no_preview()
    }
}

/// Serves the agent through an [`App`]'s methods.
struct AppAgent<'a, A: App>(&'a mut A);

impl<A: App> AgentServer for AppAgent<'_, A> {
    fn agent_info(&self) -> AppAgentInfo {
        self.0.agent_info().unwrap_or(AppAgentInfo {
            summary: alloc::string::String::new(),
            actions: Vec::new(),
            has_state: false,
        })
    }

    fn agent_state(&self) -> serde_json::Value {
        self.0.agent_state()
    }

    fn agent_invoke(
        &mut self,
        action: &str,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value, alloc::string::String> {
        self.0.agent_invoke(action, args)
    }

    fn agent_working(&self) -> bool {
        self.0.agent_working()
    }

    fn agent_finished(&mut self) -> Option<Result<serde_json::Value, alloc::string::String>> {
        self.0.agent_finished()
    }

    fn agent_gone(&mut self) {
        self.0.agent_gone();
    }

    fn agent_preview(&mut self, action: &str, args: &serde_json::Value) -> proto::agent::Preview {
        self.0.agent_preview(action, args)
    }
}

/// Drives one window: turns window events into UI input, paces frames to the
/// compositor and calls a drawing function.
pub struct Host {
    pub window: Window,
    pub ctx: Context,
    pub state: UiState,
    input: Input,
    /// What drawing keeps from frame to frame.
    cache: DrawCache,
    cursor: Cursor,
    dirty: bool,
    repaint_at: Option<u64>,
    pending: VecDeque<WindowEvent>,
    /// The UI asked to close the window (`Ui::close_window`).
    pub close_requested: bool,
    /// Frames start cleared to the theme's background (see
    /// [`App::paints_every_pixel`]).
    pub clear: bool,
    /// Where the frame presented last placed the window's subsurfaces, and
    /// its overlays.
    presented: (Vec<dp::Placement>, Vec<Rect>),
}

impl Host {
    /// A window of `spec`, drawing with the process's text context
    /// ([`SharedText::process`]).
    pub fn new(display: &Display, spec: WindowSpec) -> Result<Host, WindowError> {
        let window = Window::new(display, spec)?;
        let (text, fonts) = SharedText::process();
        let ctx = Context { text, fonts, theme: Theme::dark(), display: display.clone(), window_id: window.id };
        Ok(Host {
            window,
            ctx,
            state: UiState::default(),
            input: Input { focused: true, ..Default::default() },
            cache: DrawCache::new(),
            cursor: Cursor::Arrow,
            dirty: true,
            repaint_at: None,
            pending: VecDeque::new(),
            close_requested: false,
            clear: true,
            presented: (Vec::new(), Vec::new()),
        })
    }

    /// Forces a redraw at the next opportunity.
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    /// Moves the window to (`x`, `y`) on the screen, and what it asks the
    /// user with it ([`Ui::guard`]).
    pub fn set_position(&mut self, x: i32, y: i32) {
        self.window.set_position(x, y);
        self.state.guard.moved(runtime::time::now_ns());
        self.dirty = true;
    }

    /// What to wait on for this window.
    pub fn wait_item(&self) -> WaitItem {
        WaitItem {
            handle: self.window.event_channel().raw(),
            signals: signals::READABLE | signals::PEER_CLOSED,
            ..Default::default()
        }
    }

    /// When the next frame is due (absent new events).
    pub fn deadline(&self) -> u64 {
        if (self.dirty || !self.pending.is_empty()) && self.window.can_draw() {
            // A frame is wanted and may be drawn now (e.g. after
            // `invalidate`): do not wait for further events.
            0
        } else if self.dirty {
            abi::DEADLINE_INFINITE // waiting for FrameDone
        } else {
            self.repaint_at.unwrap_or(abi::DEADLINE_INFINITE)
        }
    }

    fn frame(&mut self, draw: &mut impl FnMut(&mut Ui)) {
        self.input.now = runtime::time::now_ns();
        let bg = self.ctx.theme.bg;
        let window_state = self.window.state;
        let frame_timing = self.window.frame_timing();
        // What widgets see while an open menu or a modal dialog has the keyboard.
        let quiet = self.input.without_keys();
        let Ok((mut canvas, buffers)) = self.window.begin_frame_in(&mut self.cache) else { return };
        if self.clear {
            canvas.clear(bg);
        }
        // What is drawn over the subsurface the window shows is noted.
        if let Some(area) = self.state.kept.begin(buffers, self.clear) {
            canvas.track(area);
        }
        self.state.placements.clear();
        self.state.guard.begin();
        let mut ui = Ui::for_frame(canvas, &mut self.ctx, &mut self.state, &self.input, &quiet);
        ui.window_state = window_state;
        ui.frame_timing = frame_timing;
        draw(&mut ui);
        ui.finish();
        let (repaint, close, cursor, skip) = (ui.repaint_at, ui.close_requested, ui.cursor, ui.skip_present);
        let unclaimed = ui.keys_unclaimed;
        // A frame that handled input is followed by another: what the input
        // changed after some of the frame was drawn (the highlight of a tab
        // drawn before the click that chose another) then shows in all of it.
        let handled = !self.input.events.is_empty();
        let touched = ui.canvas.take_touched();
        drop(ui);
        let shown = self.state.kept.end(touched);
        let placements = core::mem::take(&mut self.state.placements);
        if !skip {
            self.present(shown, placements);
        }
        if let Some(area) = self.state.guard.end() {
            self.window.guard(area);
        }
        if cursor != self.cursor {
            self.cursor = cursor;
            self.window.set_cursor(cursor);
        }
        self.input.end_frame(unclaimed);
        self.repaint_at = if handled { Some(self.input.now) } else { repaint };
        self.close_requested |= close;
    }

    /// Presents the frame just drawn: what it changed of the frame on screen,
    /// or nothing if it changed nothing, with where it places the window's
    /// subsurfaces. Where it shows one (`shown`), where the frame may have
    /// changed is known: only that is compared there, so that the
    /// compositor gets no more than what did.
    fn present(&mut self, shown: Option<Shown>, placements: Vec<dp::Placement>) {
        let overlays = shown.as_ref().map_or_else(Vec::new, |s| s.overlays.rects().to_vec());
        let changes = match &shown {
            Some(s) => self.window.changes_outside(s.rect).map(|mut damage| {
                for r in s.maybe.rects() {
                    for changed in self.window.changes_within(*r).unwrap_or_default().rects() {
                        damage.add(*changed);
                    }
                }
                damage
            }),
            None => self.window.changes(),
        };
        let layout = (placements, overlays);
        let moved = layout != self.presented;
        let presented = match changes {
            None => self.window.present_with(&[], &layout.0, &layout.1),
            Some(damage) if damage.is_empty() && !moved => return,
            Some(mut damage) => {
                if damage.is_empty() {
                    // Only where its subsurfaces show changed: there.
                    for p in layout.0.iter().chain(&self.presented.0) {
                        damage.add(Rect::new(p.rect.x, p.rect.y, p.rect.w as i32, p.rect.h as i32));
                    }
                }
                self.window.present_with(damage.rects(), &layout.0, &layout.1)
            }
        };
        if presented.is_ok() {
            self.presented = layout;
        }
    }

    /// Processes pending window events and draws if needed. Events the UI
    /// does not consume (close requests, shell notifications) are returned.
    pub fn pump(&mut self, mut draw: impl FnMut(&mut Ui)) -> Vec<WindowEvent> {
        let mut unhandled = Vec::new();
        self.pending.extend(self.window.poll_events());
        while let Some(ev) = self.pending.front() {
            if self.input.needs_flush_before(ev) {
                if !self.window.can_draw() {
                    break;
                }
                self.frame(&mut draw);
                continue;
            }
            let ev = self.pending.pop_front().unwrap();
            match &ev {
                WindowEvent::CloseRequested {}
                | WindowEvent::WindowsChanged {}
                | WindowEvent::StartMenuKey {}
                | WindowEvent::AgentKey {}
                | WindowEvent::ModeKey {}
                | WindowEvent::VolumeKey { .. }
                | WindowEvent::MediaKey { .. }
                | WindowEvent::Appearing {} => unhandled.push(ev.clone()),
                WindowEvent::FrameDone { .. } => {}
                WindowEvent::Configure { .. } => {}
                WindowEvent::Covered { covered } => self.state.guard.covered(*covered, runtime::time::now_ns()),
                _ => self.input.apply(&ev),
            }
            if !matches!(ev, WindowEvent::FrameDone { .. }) {
                self.dirty = true;
            }
        }
        if self.repaint_at.is_some_and(|t| runtime::time::now_ns() >= t) {
            self.repaint_at = None;
            self.dirty = true;
        }
        if self.dirty && self.window.can_draw() {
            self.dirty = false;
            self.frame(&mut draw);
        }
        unhandled
    }
}

/// Runs `app` in a window described by `spec` until it closes. Returns the
/// process exit code.
pub fn run<A: App>(spec: WindowSpec, mut app: A) -> i32 {
    let display = match connect() {
        Ok(d) => d,
        Err(e) => {
            runtime::println!("cannot connect to the display: {:?}", e);
            return 1;
        }
    };
    // Started by the agent in the background: the window is headless.
    if start_headless(&display) {
        runtime::println!("running in the background for the agent");
    }
    let mut host = match Host::new(&display, spec) {
        Ok(h) => h,
        Err(e) => {
            runtime::println!("cannot create a window: {:?}", e);
            return 1;
        }
    };
    app.init(&host.window);
    // Registered in the background, and again whenever the agent restarts.
    let mut agent = if app.agent_info().is_some() { Registration::start() } else { None };
    // What the window system was told the app plays.
    let mut media = None;
    loop {
        host.clear = !app.paints_every_pixel();
        let events = host.pump(|ui| app.update(ui));
        if host.window.closed {
            return 0;
        }
        let wants_close = host.close_requested || events.iter().any(|e| matches!(e, WindowEvent::CloseRequested {}));
        if wants_close {
            host.close_requested = false;
            if app.close_requested() {
                return 0;
            }
            host.invalidate();
        }
        for ev in &events {
            if let WindowEvent::MediaKey { code } = ev
                && let Some(key) = MediaKey::of(*code)
            {
                app.media_key(key);
                host.invalidate();
            }
        }
        let plays = app.media();
        if plays != media {
            media = plays;
            host.window.set_media(media);
        }
        let extra = app.wait_handles();
        let mut items = Vec::with_capacity(2 + extra.len());
        items.push(host.wait_item());
        for (h, s) in &extra {
            items.push(WaitItem { handle: *h, signals: *s, ..Default::default() });
        }
        if let Some(reg) = &agent {
            let (handle, signals) = reg.wait_items();
            items.push(WaitItem { handle, signals, ..Default::default() });
        }
        let _ = runtime::object::wait_many(&mut items, host.deadline());
        for (i, it) in items.iter().enumerate().skip(1).take(extra.len()) {
            if woke(it) {
                app.handle_signaled(i - 1, it.observed);
                host.invalidate();
            }
        }
        if let Some(reg) = &mut agent
            && (items.last().is_some_and(woke) || reg.working())
        {
            // Registered, the agent asked something (the answer may change
            // what the window shows), the app may have the answer to what
            // it works on, or the agent service went away.
            let woken = items.last().is_some_and(woke);
            reg.serve(&mut AppAgent(&mut app));
            if woken {
                host.invalidate();
            }
        }
    }
}

/// Whether a wait returned for `item`: what it observed is every signal its
/// object had as the wait returned, not only those waited for (a channel is
/// writable nearly always).
fn woke(item: &WaitItem) -> bool {
    item.observed & item.signals != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_wakes_for_the_signals_waited_for_alone() {
        let item = |signals, observed| WaitItem { handle: 0, signals, observed, ..Default::default() };
        let link = signals::READABLE | signals::PEER_CLOSED;
        // A channel with nothing to read is writable: no reason to wake.
        assert!(!woke(&item(link, signals::WRITABLE)));
        assert!(woke(&item(link, signals::WRITABLE | signals::READABLE)));
        assert!(woke(&item(link, signals::PEER_CLOSED)));
        assert!(!woke(&item(signals::SIGNALED, 0)));
    }
}
