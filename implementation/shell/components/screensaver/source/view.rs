// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The screensaver's window, and the screensaver drawn in it.
//!
//! The window covers the screen (`WindowKind::Saver`), and the window
//! system shows it over everything while the screensaver is on, fading it
//! in and out; it takes no input, which the window system keeps. Each frame
//! is the whole screen, drawn by the screensaver (`screensaver_core`) as it
//! is at the moment the frame will be seen, and presented whole, as nearly
//! every pixel changes: no frame is compared with the last.
//!
//! * **Pace.** A frame is drawn once the window system has taken the last
//!   ([`Window::can_draw`]) and [`FRAME_NS`] has passed since it was
//!   drawn: a screensaver moves slowly, and needs no more, so that it
//!   leaves the processor to whatever works in the background.
//! * **The time**, when the user asks for it, shows over the screensaver
//!   as on the lock screen, large with the date under it, and moves each
//!   minute (`screensaver_core::clock`).
//! * **Ending.** The window system ends the screensaver and fades it out;
//!   the window keeps drawing until it has ([`LINGER_NS`]), and goes.

use gfx::{Align, Canvas, Color, Rect, Text};
use proto::display::{WindowEvent, WindowKind, WindowSpec};
use runtime::println;
use runtime::time::DateTime;
use screensaver_core::{Kind, Saver, clock};
use ui::window::{Display, Window, WindowError};

/// The pace of frames: thirty a second.
pub const FRAME_NS: u64 = 33_333_333;
/// How long the window stays once the screensaver has ended: as long as
/// the window system takes to fade it out, and a little more.
pub const LINGER_NS: u64 = 450_000_000;

/// The fonts the time is drawn with: the regular face.
pub struct Fonts {
    pub text: Text,
    pub regular: usize,
}

/// The screensaver's window (see the module's comment).
pub struct View {
    window: Window,
    kind: &'static Kind,
    saver: Box<dyn Saver>,
    /// The size the screensaver was made for.
    size: (i32, i32),
    seed: u64,
    /// When it came on (ns), and when the next frame is due.
    started: u64,
    next_frame: u64,
    /// When it ended, while the window system fades it out.
    ended: Option<u64>,
    /// Whether the time shows over it.
    clock: bool,
    frames: u64,
}

impl View {
    /// Opens the window on a `w` x `h` screen and starts screensaver `kind`
    /// in it at `now`, seeded with `seed`, the time over it if `clock`.
    pub fn open(
        display: &Display,
        (w, h): (i32, i32),
        kind: &'static Kind,
        seed: u64,
        clock: bool,
        now: u64,
    ) -> Result<View, WindowError> {
        let mut spec = WindowSpec::new("Screensaver", w as u32, h as u32);
        spec.kind = WindowKind::Saver;
        spec.x = 0;
        spec.y = 0;
        spec.resizable = false;
        spec.app_id = "screensaver".into();
        let window = Window::new(display, spec)?;
        let saver = screensaver_core::make(kind.id, w, h, seed).ok_or(WindowError::NoMemory)?;
        Ok(View {
            window,
            kind,
            saver,
            size: (w, h),
            seed,
            started: now,
            next_frame: now,
            ended: None,
            clock,
            frames: 0,
        })
    }

    /// The screensaver shown.
    pub fn kind(&self) -> &'static Kind {
        self.kind
    }

    /// The window's event channel, for the service's wait.
    pub fn wait_handle(&self) -> abi::RawHandle {
        self.window.event_channel().raw()
    }

    /// The screensaver ended at `now`: the window draws on while it fades
    /// out, then goes.
    pub fn end(&mut self, now: u64) {
        self.ended.get_or_insert(now);
    }

    /// The screensaver came on again at `now` before the window went: it
    /// goes on as it was.
    pub fn resume(&mut self) {
        self.ended = None;
    }

    /// Whether the window is to go: the screensaver has faded out, or the
    /// window system closed the window (it went away).
    pub fn done(&self, now: u64) -> bool {
        self.window.closed || self.ended.is_some_and(|at| now >= at.saturating_add(LINGER_NS))
    }

    /// When it next needs attention, unless its window hears something
    /// first: the next frame's time, while one may be drawn, or the end of
    /// its lingering.
    pub fn deadline(&self) -> u64 {
        let mut at = self.ended.map_or(u64::MAX, |e| e.saturating_add(LINGER_NS));
        if self.window.can_draw() {
            at = at.min(self.next_frame);
        }
        at
    }

    /// Takes the window's events, and draws a frame if one is due at `now`,
    /// the time drawn with `fonts` if it shows.
    pub fn pump(&mut self, now: u64, fonts: Option<&mut Fonts>) {
        for ev in self.window.poll_events() {
            if let WindowEvent::Configure { width, height, .. } = ev {
                let size = (width as i32, height as i32);
                // The screen changed size: the screensaver is made anew
                // for it, going on from where it was.
                if size != self.size
                    && let Some(s) = screensaver_core::make(self.kind.id, size.0, size.1, self.seed)
                {
                    self.saver = s;
                    self.size = size;
                }
            }
        }
        if !self.window.can_draw() || now < self.next_frame {
            return;
        }
        // Drawn as it is when the frame will be seen.
        let seen = self.window.frame_timing().earliest(now);
        let t = seen.saturating_sub(self.started) as f64 / 1e9;
        let (w, h) = self.size;
        let Ok(mut canvas) = self.window.begin_frame() else { return };
        if (canvas.width(), canvas.height()) != (w, h) {
            // Its buffers are being made for a new size: next time.
            return;
        }
        self.saver.draw(&mut canvas, t);
        if self.clock
            && let Some(f) = fonts
        {
            draw_clock(&mut canvas, f);
        }
        drop(canvas);
        if let Err(e) = self.window.present(&[]) {
            println!("cannot show a frame of the screensaver: {:?}", e);
        }
        self.frames += 1;
        // The next at the pace's time, or as soon as the window system
        // takes this one, if drawing took longer.
        self.next_frame = self.next_frame.saturating_add(FRAME_NS).max(now);
    }

    /// How many frames it has drawn.
    pub fn frames(&self) -> u64 {
        self.frames
    }
}

/// The time and the date over the screensaver, where this minute has them,
/// fading between minutes.
fn draw_clock(c: &mut Canvas, fonts: &mut Fonts) {
    let (w, h) = (c.width(), c.height());
    let unix = runtime::time::unix_time_ns() / 1_000_000_000;
    // The local time, as the lock screen shows it.
    let t = DateTime::now();
    let minute = unix / 60;
    let into = (runtime::time::unix_time_ns() % 60_000_000_000) as f32 / 1e9;
    let a = clock::alpha(into);
    if a <= 0.01 {
        return;
    }
    let (x, y) = clock::place(w, h, minute);
    let size = clock::size(h);
    let time = format!("{:02}:{:02}", t.hour, t.minute);
    let date = format!("{} {} {}", t.weekday_name(), t.day, t.month_name());
    let line = (size * 1.25) as i32;
    let r = Rect::new(x as i32 - w / 2, y as i32 - line / 2, w, line);
    let date_size = size * clock::DATE_SCALE;
    let below = Rect::new(r.x, r.bottom() - (size * 0.08) as i32, w, (date_size * 1.6) as i32);
    shadowed(c, &mut fonts.text, fonts.regular, size, r, &time, a * 0.92);
    shadowed(c, &mut fonts.text, fonts.regular, date_size, below, &date, a * 0.8);
}

/// White text centred in `r`, `a` opaque, with a soft shadow under it,
/// legible on any screensaver.
fn shadowed(c: &mut Canvas, text: &mut Text, font: usize, size: f32, r: Rect, s: &str, a: f32) {
    let alpha = |k: f32| (k.clamp(0.0, 1.0) * 255.0) as u8;
    let drop = (size / 28.0).max(1.0) as i32;
    text.draw_in(c, font, size, r.translate(0, drop), s, Color::rgba(0, 0, 0, alpha(a * 0.45)), Align::Center);
    text.draw_in(c, font, size, r, s, Color::rgba(255, 255, 255, alpha(a)), Align::Center);
}
