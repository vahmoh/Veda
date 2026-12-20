// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The voice agent's presence on the desktop.
//!
//! * [`AgentLink`]: the shell's connection to the agent service — the
//!   interface link (status and approval events, the shared page of live
//!   voice levels) and the requests only the shell may make (wake, sleep,
//!   decide on approvals, mute).
//! * [`AgentWindow`]: the agent's window, deliberately minimal: the
//!   taskbar's own background and a white ring, OS1's from "Her" (see
//!   `shell_common::presence`). The ring breathes while the agent listens,
//!   trembles and glows with its voice while it speaks, and a light runs
//!   around it while it thinks; waking up, it is the film's coil, which
//!   turns to face the user and becomes the ring when the agent is ready.
//!   A line of small text says what is going on only when that helps. When
//!   the agent needs consent for an action, the request appears at the
//!   bottom of the window (or, when the window is closed, as a
//!   notification): [`crate::approval`]. While it works in applications in
//!   the background, the ring makes room for them below it, live previews
//!   the user can bring to the front: [`crate::background`].
//! * [`draw_orb`]: the agent's tray item, a small ring that does the same.
//!
//! In Agentic Mode the agent has the screen instead of a window
//! ([`crate::workspace`]): the same link, the same ring ([`draw_presence`]),
//! and the conversation the link tells of ([`AgentModel::thread`]), which
//! the user also writes in ([`AgentLink::say`]).

use gfx::{Align, Canvas, Color, Rect};
use proto::agent::{AGENT_EVENT, AgentEvent, AgentState, AgentStatus, ApprovalRequest, Live, TimerInfo, agent};
use proto::display::WindowInfo;
use proto::shell::Mode;
use runtime::object::Channel;
use runtime::vm::Mapping;
use shell::agentic::thread::Thread;
use shell_common::presence::{self, RING_WIDTH};
use ui::window::Display;
use ui::{Font, Icon, Ui, status};

use crate::approval::{self, Choice, Look};
use crate::background::{self, Section};
use crate::{Action, Model, chrome, connect_running, taskbar};

/// The window's size.
pub const WIDTH: i32 = 340;
pub const HEIGHT: i32 = 420;
/// The taskbar's tint (see `taskbar::Taskbar::update`).
const TINT: Color = Color::rgba(20, 20, 28, 200);
/// How long the coil takes to become the ring once the agent is ready,
/// and the ring the coil when it wakes.
const RESOLVE_NS: u64 = 1_200_000_000;
const DISSOLVE_NS: u64 = 700_000_000;
/// How fast the coil spins (radians a second), and how much more it turns
/// as it becomes the ring.
const SPIN: f32 = 2.1;
const SPIN_EXTRA: f32 = 9.0;
/// Where the section of the applications in the background starts, under
/// the ring once it has made room.
const SECTION_TOP: i32 = 178;

/// Where the window appears: above the tray, at the right.
pub fn placement(screen: Rect) -> Rect {
    Rect::new(screen.w - WIDTH - 12, screen.h - taskbar::HEIGHT - 12 - HEIGHT, WIDTH, HEIGHT)
}

/// The shell's link to the agent service.
pub struct AgentLink {
    client: agent::Client,
    events: Channel,
    live: Mapping,
}

impl AgentLink {
    /// Attaches the agent's interface, if the agent service runs.
    pub fn connect() -> Option<AgentLink> {
        let client = agent::Client::new(connect_running(agent::NAME)?);
        client.set_timeout(2_000_000_000);
        let link = client.attach_ui().ok()?.ok()?;
        let live = Mapping::new(link.live, 4096, abi::map_flags::READ).ok()?;
        Some(AgentLink { client, events: link.events, live })
    }

    pub fn events_handle(&self) -> abi::RawHandle {
        self.events.raw()
    }

    /// Events that arrived; `None` once the agent service has gone away.
    pub fn take_events(&self) -> Option<Vec<AgentEvent>> {
        let mut out = Vec::new();
        loop {
            match self.events.read() {
                Ok(msg) => {
                    if let Ok((AGENT_EVENT, ev)) = ipc::decode_event::<AgentEvent>(msg) {
                        out.push(ev);
                    }
                }
                Err(abi::Error::ShouldWait) => return Some(out),
                Err(_) => return None,
            }
        }
    }

    /// The voice levels right now: (agent's voice, microphone).
    pub fn levels(&self) -> (f32, f32) {
        // SAFETY: a page shared with the agent service holding `Live`
        // (atomics, valid for any bit pattern), mapped read-only.
        let live = unsafe { &*(self.live.as_ptr() as *const Live) };
        live.levels()
    }

    pub fn wake(&self) {
        let _ = self.client.wake();
    }

    pub fn sleep(&self) {
        let _ = self.client.sleep();
    }

    pub fn decide(&self, id: u64, allow: bool, always: bool) {
        let _ = self.client.decide(id, allow, always);
    }

    pub fn set_window_open(&self, open: bool) {
        let _ = self.client.set_window_open(open);
    }

    pub fn set_muted(&self, muted: bool) {
        let _ = self.client.set_muted(muted);
    }

    /// The user's turn, typed. Why the agent did not take it, if it did
    /// not.
    pub fn say(&self, text: &str) -> Result<(), String> {
        match self.client.say(text.into()) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err("the agent is not answering".into()),
        }
    }

    /// Stops the agent in what it says and does.
    pub fn interrupt(&self) {
        let _ = self.client.interrupt();
    }

    /// Whether the agent answers aloud.
    pub fn set_voice(&self, on: bool) {
        let _ = self.client.set_voice(on);
    }

    /// The mode the shell shows, which the agent's instructions follow.
    pub fn set_mode(&self, mode: Mode) {
        let _ = self.client.set_mode(mode);
    }
}

/// The agent's state as the shell knows it.
#[derive(Default)]
pub struct AgentModel {
    pub status: Option<AgentStatus>,
    pub approvals: Vec<ApprovalRequest>,
    /// The conversation as the agent tells it: what was said, and what it
    /// did. Agentic Mode's workspace shows it.
    pub thread: Thread,
    /// The timers and reminders the agent keeps, soonest first.
    pub timers: Vec<TimerInfo>,
    /// Voice levels (agent, microphone), smoothed for drawing.
    pub levels: (f32, f32),
    pub window_open: bool,
    /// When the state last changed, and how much of a ring the figure was
    /// then (see [`AgentModel::figure`]).
    since_ns: u64,
    figure_from: f32,
}

/// Smooth from 0 to 1.
fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl AgentModel {
    pub fn state(&self) -> Option<AgentState> {
        self.status.as_ref().map(|s| s.state)
    }

    /// Takes a new status (noting when the state changed, for the figure).
    pub fn set_status(&mut self, status: AgentStatus, now: u64) {
        if self.state() != Some(status.state) {
            self.figure_from = self.figure(now);
            self.since_ns = now;
        }
        self.status = Some(status);
    }

    /// How much of a ring the agent's figure is at `now`: 0 is the coil
    /// (waking up), 1 the ring; in between it turns from one to the other.
    pub fn figure(&self, now: u64) -> f32 {
        let (target, duration) =
            if self.state() == Some(AgentState::Waking) { (0.0, DISSOLVE_NS) } else { (1.0, RESOLVE_NS) };
        if self.since_ns == 0 {
            return target;
        }
        let k = now.saturating_sub(self.since_ns) as f32 / duration as f32;
        self.figure_from + (target - self.figure_from) * ease(k)
    }

    /// In a conversation (or starting one).
    pub fn active(&self) -> bool {
        matches!(
            self.state(),
            Some(AgentState::Waking | AgentState::Listening | AgentState::Thinking | AgentState::Speaking)
        )
    }

    pub fn name(&self) -> &str {
        self.status.as_ref().map_or("Agent", |s| s.name.as_str())
    }

    /// One short line about the state, for the tray's tooltip and the
    /// window's caption.
    pub fn caption(&self) -> String {
        let Some(s) = &self.status else { return "The agent is not running".into() };
        // Without the voice and the listener it answers what is written
        // to it, which is done in Agentic Mode.
        if s.written && matches!(s.state, AgentState::Asleep | AgentState::Listening) {
            return "Write to me in Agentic Mode (Super+A)".into();
        }
        if s.muted && !matches!(s.state, AgentState::Off | AgentState::Error) {
            return "Microphone off".into();
        }
        match s.state {
            AgentState::Off | AgentState::Error => s.detail.clone(),
            AgentState::Asleep => format!("Say \u{201c}{}\u{201d} or tap the ring", s.name),
            AgentState::Waking => "One moment\u{2026}".into(),
            AgentState::Listening => "Listening".into(),
            AgentState::Thinking => "Thinking\u{2026}".into(),
            AgentState::Speaking => String::new(),
        }
    }
}

/// Draws the agent's figure for its state around (`cx`, `cy`): a ring of
/// radius `base` (the coil while waking up). `now` is the time in
/// nanoseconds; small figures (the tray) are simpler.
pub fn draw_presence(c: &mut Canvas, cx: f32, cy: f32, base: f32, a: &AgentModel, now: u64) {
    let (voice, mic) = a.levels;
    let state = a.state().unwrap_or(AgentState::Off);
    // Seconds, wrapped every hour (an f32 keeps them precise).
    let t = (now % 3_600_000_000_000) as f32 / 1e9;
    let small = base < 16.0;
    let width = (RING_WIDTH * base).max(2.2);
    let white = |alpha: f32| Color::rgba(255, 255, 255, (alpha.clamp(0.0, 1.0) * 255.0) as u8);
    let v = a.figure(now);
    if v < 1.0 {
        // Turning between the coil and the ring.
        let ring_alpha = ease((v - 0.85) / 0.15);
        let coil_alpha = 1.0 - ease((v - 0.8) / 0.12);
        if coil_alpha > 0.0 {
            let spin = SPIN * t + SPIN_EXTRA * v * v * v;
            let turn = ease((v - 0.25) / 0.75);
            presence::coil(c, cx, cy, presence::coil_scale(base), spin, turn, coil_alpha, small);
        }
        if ring_alpha > 0.0 {
            let r = base * (0.9 + 0.1 * ring_alpha);
            presence::ring(c, cx, cy, r, width, 0.0, t, white(ring_alpha));
        }
        return;
    }
    match state {
        AgentState::Speaking => {
            // A soft glow that swells with the voice; the ring itself grows
            // bolder with it and trembles a little.
            let w = width * (1.0 + 0.35 * voice);
            presence::glow(c, cx, cy, base, w, base * (0.18 + 0.12 * voice), 0.16 + 0.3 * voice);
            presence::ring(c, cx, cy, base, w, 0.1 + 0.5 * voice, t, white(1.0));
        }
        AgentState::Listening => {
            let breath = 0.5 + 0.5 * (t * 1.6).sin();
            let r = base * (0.98 + 0.02 * breath + 0.04 * mic);
            presence::glow(c, cx, cy, r, width, base * 0.16, 0.06 + 0.08 * breath + 0.25 * mic);
            presence::ring(c, cx, cy, r, width, 0.3 * mic, t * 0.6, white(0.98));
        }
        AgentState::Thinking => presence::ring_with_light(c, cx, cy, base, width, t * 3.0, 150, 255),
        AgentState::Waking => presence::ring(c, cx, cy, base, width, 0.0, t, white(0.9)),
        AgentState::Asleep => presence::ring(c, cx, cy, base * 0.94, width, 0.0, t, white(0.6)),
        AgentState::Off | AgentState::Error => {
            presence::ring(c, cx, cy, base * 0.9, (0.06 * base).max(1.5), 0.0, t, white(0.43));
        }
    }
}

/// The agent's tray item: a small ring that echoes the big one, crossed
/// out while the microphone is off, with a dot at its shoulder while
/// something waits for approval. Both cut a gap into the ring.
pub fn draw_orb(ui: &mut Ui, r: Rect, a: &AgentModel, now: u64) {
    let accent = ui.theme().accent;
    let mut layer = status::Layer::new(r);
    let (cx, cy) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
    draw_presence(&mut layer.canvas(), cx, cy, 7.0, a, now);
    if a.status.as_ref().is_some_and(|s| s.muted) {
        layer.slash((cx - 6.0, cy - 6.0), (cx + 6.0, cy + 6.0), Color::WHITE);
    }
    if !a.approvals.is_empty() {
        layer.badge(cx + 6.0, cy - 6.0, 3.5, accent);
    }
    layer.draw(&mut ui.canvas);
}

/// Fills `area` with `color` but for `holes`, which lie side by side, none
/// above another: where the agent's window shows previews, which its buffer
/// leaves to the window system (drawn over, they would be blended over
/// them).
fn fill_around(c: &mut Canvas, area: Rect, holes: &[Rect], color: Color) {
    let Some(band) = holes.iter().copied().reduce(|a, b| a.union(&b)) else {
        c.fill_rect(area, color);
        return;
    };
    c.fill_rect(Rect::new(area.x, area.y, area.w, band.y - area.y), color);
    c.fill_rect(Rect::new(area.x, band.bottom(), area.w, area.bottom() - band.bottom()), color);
    let mut sorted = holes.to_vec();
    sorted.sort_by_key(|r| r.x);
    let mut x = area.x;
    for hole in sorted {
        c.fill_rect(Rect::new(x, band.y, hole.x - x, band.h), color);
        // Above and below a hole not as high as the row.
        c.fill_rect(Rect::new(hole.x, band.y, hole.w, hole.y - band.y), color);
        c.fill_rect(Rect::new(hole.x, hole.bottom(), hole.w, band.bottom() - hole.bottom()), color);
        x = hole.right();
    }
    c.fill_rect(Rect::new(x, band.y, area.right() - x, band.h), color);
}

/// `a` to `b`, `t` of the way.
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The agent's window.
pub struct AgentWindow {
    /// "Always allow" as ticked on the approval being shown.
    choice: Choice,
    /// The applications in the background, and their previews.
    background: Section,
}

impl AgentWindow {
    pub fn new() -> AgentWindow {
        AgentWindow { choice: Choice::default(), background: Section::default() }
    }

    /// Keeps the previews of the applications in the background (see
    /// [`Section::sync`]) for the window `window`.
    pub fn sync(&mut self, display: &Display, window: u32, background: &[WindowInfo], previews: bool) {
        self.background.sync(display, window, background, previews);
    }

    pub fn update(&mut self, ui: &mut Ui, m: &mut Model) {
        let th = ui.theme().clone();
        let (w, h) = (ui.width, ui.height);
        // The taskbar's own colour (what the bar looks like where it is),
        // not the wallpaper behind the window.
        let bar = Rect::new(0, m.screen.h - taskbar::HEIGHT, m.screen.w, taskbar::HEIGHT);
        let bg = chrome::mica_color(&m.wallpaper.blurred, bar, TINT);
        let now = ui.now();
        let approval = m.agent.approvals.first().cloned();
        // What works in the background shows below the ring, which makes
        // room for it, unless the user is asked something.
        let background = m.settled_background(now);
        if let Some(at) = m.background_settles(now) {
            ui.repaint_at(at);
        }
        let working = approval.is_none() && !background.is_empty();
        let room = ui.animate(ui.id("working"), if working { 1.0 } else { 0.0 }, 6.0);
        let settled = working && room >= 1.0;
        // As high as what it shows, in the middle of the room it has.
        let height = background::height(w - 32, &background, m.previews);
        let section = Rect::new(16, SECTION_TOP + (background::MAX_HEIGHT - height) / 2, w - 32, height);
        let holes = if settled { self.background.holes(m, &background, section) } else { Vec::new() };
        let all = ui.rect();
        fill_around(&mut ui.canvas, all, &holes, bg);
        if ui.input.key(proto::input::keys::ESC) {
            ui.close_window();
        }
        let (cy, base) = match approval {
            Some(_) => (118, 50.0),
            None => (lerp(168.0, 92.0, room) as i32, lerp(64.0, 40.0, room)),
        };

        // The ring: tap to talk, tap again to stop.
        let ring =
            Rect::new(w / 2 - base as i32 - 10, cy - base as i32 - 10, 2 * base as i32 + 20, 2 * base as i32 + 20);
        let resp = ui.interact(ui.id("ring"), ring);
        if resp.hovered {
            ui.set_cursor(ui::Cursor::Hand);
        }
        draw_presence(&mut ui.canvas, w as f32 / 2.0, cy as f32, base, &m.agent, now);
        if resp.clicked {
            m.push(if m.agent.active() { Action::AgentSleep } else { Action::AgentWake });
        }

        // One quiet line under it.
        let caption = m.agent.caption();
        if !caption.is_empty() {
            let y = cy + base as i32 + if working { 18 } else { 26 };
            if working || ui.measure(&caption, Font::Regular, 13.0) <= (w - 56) as f32 {
                let font = ui.ctx.font(Font::Regular);
                let line = ui.ctx.text.ellipsize(font, 13.0, &caption, (w - 56) as f32);
                ui.label(Rect::new(28, y, w - 56, 20), &line, Font::Regular, 13.0, th.text_dim, Align::Center);
            } else {
                ui.paragraph(Rect::new(28, y, w - 56, 60), &caption, 13.0, th.text_dim);
            }
            if !working && matches!(m.agent.state(), Some(AgentState::Off | AgentState::Error)) {
                let link = Rect::new(w / 2 - 70, y + 44, 140, 30);
                if ui.button(link, "Open Settings") {
                    m.push(Action::Launch("settings".into(), vec!["agent".into()]));
                }
            }
        }

        // The microphone switch, small, in a corner.
        let muted = m.agent.status.as_ref().is_some_and(|s| s.muted);
        let mic = Rect::new(10, h - 44, 34, 34);
        let (icon, tip) =
            if muted { (Icon::MicOff, "Turn the microphone on") } else { (Icon::Mic, "Turn the microphone off") };
        if ui.icon_button(mic, icon, tip) {
            m.push(Action::AgentMute(!muted));
        }

        if settled {
            self.background.draw(ui, m, &background, section, bg);
        }
        if let Some(req) = approval {
            approval::card(ui, m, &req, Rect::new(14, h - 196, w - 28, 146), &mut self.choice, Look::Window);
        }
        chrome::popup_frame(&mut ui.canvas);
        // Animate while there is something to animate.
        let rate = if m.agent.active() { 16_000_000 } else { 250_000_000 };
        ui.repaint_at(now + rate);
    }
}
