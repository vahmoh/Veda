// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Client-side windows: connection to the compositor, double- or
//! triple-buffered shared surfaces, frame pacing and event delivery; and
//! running headless ([`start_headless`]), when the agent starts the
//! application in the background.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use gfx::{Canvas, Damage, DrawCache, Rect};
use proto::display::{self as dp, Cursor, MediaState, WindowEvent, WindowSpec, WindowState, display};
use runtime::object::{Channel, Event, Vmo};
use runtime::vm::Mapping;

/// Errors creating or driving a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowError {
    /// The display service is unavailable.
    NoDisplay,
    Ipc(ipc::IpcError),
    Display(dp::DisplayError),
    NoMemory,
}

/// A connection to the display service, shared by all windows of a process.
pub type Display = Rc<display::Client>;

/// Connects to the compositor.
pub fn connect() -> Result<Display, WindowError> {
    let ch = proto::connect(display::NAME).map_err(|_| WindowError::NoDisplay)?;
    Ok(Rc::new(display::Client::new(ch)))
}

/// Runs the process headless if it was started so: the agent started it in
/// the background, and the launcher handed it the window system's token
/// (`proto::startup::application::HEADLESS`), which it presents to the
/// window system (`display::run_headless`). Its windows are then headless:
/// the screen does not show them, and they draw only while the agent's
/// window shows what they do, until the user (or the application itself,
/// activating a window) brings them on the screen. Whether it does; called
/// once, before the process makes a window. [`crate::run`] calls it;
/// programs with their own event loop call it before their first window,
/// or run on the screen as usual.
pub fn start_headless(display: &Display) -> bool {
    let Some(token) = runtime::env::take_handle(proto::startup::application::HEADLESS) else { return false };
    match display.run_headless(Event::from_handle(token)) {
        Ok(Ok(())) => true,
        // Shown, rather than lost: the token lapsed, or the window system
        // started again meanwhile.
        Ok(Err(e)) => {
            runtime::println!("the window system did not take the token to run in the background ({e:?}): shown");
            false
        }
        Err(_) => false,
    }
}

struct Surface {
    map: Mapping,
    width: i32,
    height: i32,
    stride: i32,
}

/// Buffers a window draws into, unless it asks for three
/// ([`Window::triple_buffer`]).
const BUFFERS: u8 = 2;

/// Which of a window's buffers a frame is drawn into, and which is on the
/// screen: what [`crate::subsurface`] keeps track of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Buffers {
    /// The surface they are in: each new one (a new size, a third buffer)
    /// has the next, and its buffers hold nothing of the last's.
    pub surface: u64,
    /// The one the frame is drawn into.
    pub back: u8,
    /// The one on the screen, if any is.
    pub shown: Option<u8>,
}

/// When the last acknowledged frame was presented and when it reaches the
/// screen, as the compositor reported with its `FrameDone`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameTiming {
    /// When the client presented it (monotonic ns).
    pub presented_ns: u64,
    /// When it is seen (monotonic ns; 0: no frame acknowledged yet).
    pub seen_ns: u64,
    /// The time between two frames on the screen (ns).
    pub period_ns: u64,
}

impl FrameTiming {
    /// The earliest a frame presented at `now` can be seen: a period after
    /// the last one, and not before `now`.
    pub fn earliest(&self, now: u64) -> u64 {
        if self.seen_ns == 0 { now } else { (self.seen_ns + self.period_ns).max(now) }
    }
}

pub struct Window {
    pub display: Display,
    pub id: u32,
    events: Channel,
    surface: Option<Surface>,
    /// How many surfaces the window has had (see [`Buffers::surface`]).
    surfaces: u64,
    /// How many buffers the surface has.
    buffers: u8,
    /// Buffer currently on screen (draw into the next one).
    shown: Option<u8>,
    /// A presented frame has not been acknowledged yet.
    in_flight: bool,
    /// When the frame in flight was presented.
    presented_ns: u64,
    /// The last acknowledged frame's timing.
    timing: FrameTiming,
    pub width: i32,
    pub height: i32,
    pub state: WindowState,
    pub focused: bool,
    pub closed: bool,
}

impl Window {
    pub fn new(display: &Display, spec: WindowSpec) -> Result<Window, WindowError> {
        let (w, h) = (spec.width as i32, spec.height as i32);
        let (id, events) = display.create_window(spec).map_err(WindowError::Ipc)?.map_err(WindowError::Display)?;
        Ok(Window {
            display: display.clone(),
            id,
            events,
            surface: None,
            surfaces: 0,
            buffers: BUFFERS,
            shown: None,
            in_flight: false,
            presented_ns: 0,
            timing: FrameTiming::default(),
            width: w,
            height: h,
            state: WindowState::Normal,
            focused: false,
            closed: false,
        })
    }

    /// The channel on which this window's events arrive (for wait sets).
    pub fn event_channel(&self) -> &Channel {
        &self.events
    }

    /// Reads all pending events (non-blocking), applying the ones that
    /// affect the window itself (configure, frame pacing, focus).
    pub fn poll_events(&mut self) -> Vec<WindowEvent> {
        let mut out = Vec::new();
        loop {
            match self.events.read() {
                Ok(msg) => {
                    if let Ok((_, ev)) = ipc::decode_event::<WindowEvent>(msg) {
                        match &ev {
                            WindowEvent::Configure { width, height, state } => {
                                self.width = *width as i32;
                                self.height = *height as i32;
                                self.state = *state;
                            }
                            WindowEvent::FrameDone { seen_ns, period_ns, .. } => {
                                self.in_flight = false;
                                self.timing = FrameTiming {
                                    presented_ns: self.presented_ns,
                                    seen_ns: *seen_ns,
                                    period_ns: *period_ns,
                                };
                            }
                            WindowEvent::Focus { focused } => self.focused = *focused,
                            _ => {}
                        }
                        out.push(ev);
                    }
                }
                Err(abi::Error::PeerClosed) => {
                    self.closed = true;
                    break;
                }
                Err(_) => break,
            }
        }
        out
    }

    /// True once the compositor has taken the frame presented last (its
    /// `FrameDone` came), so that the next may be presented. With two
    /// buffers the next is drawn only then, as the buffer it goes into was
    /// the compositor's until then; with three ([`Window::triple_buffer`])
    /// it may be drawn while the last is still on its way.
    pub fn can_draw(&self) -> bool {
        !self.in_flight && !self.closed
    }

    /// Gives the window three buffers rather than two, from its next frame
    /// on: one for the frame on the screen, one for the frame presented
    /// last, and one to draw the next into while the compositor has yet to
    /// take that one. For windows that draw every frame and should not wait
    /// to start, such as a game's.
    pub fn triple_buffer(&mut self) {
        if self.buffers != 3 {
            self.buffers = 3;
            self.surface = None;
        }
    }

    /// The last acknowledged frame's timing.
    pub fn frame_timing(&self) -> FrameTiming {
        self.timing
    }

    fn ensure_surface(&mut self) -> Result<(), WindowError> {
        let (w, h) = (self.width.max(1), self.height.max(1));
        if self.surface.as_ref().is_some_and(|s| s.width == w && s.height == h) {
            return Ok(());
        }
        let stride = w;
        let bytes = (stride * h * 4) as usize * self.buffers as usize;
        let vmo = Vmo::create(bytes).map_err(|_| WindowError::NoMemory)?;
        let theirs = Vmo::from_handle(vmo.0.duplicate(None).map_err(|_| WindowError::NoMemory)?);
        let map = Mapping::new(vmo, bytes.next_multiple_of(4096), abi::map_flags::READ | abi::map_flags::WRITE)
            .map_err(|_| WindowError::NoMemory)?;
        self.display
            .attach_buffers(self.id, theirs, w as u32, h as u32, stride as u32, self.buffers)
            .map_err(WindowError::Ipc)?
            .map_err(WindowError::Display)?;
        self.surface = Some(Surface { map, width: w, height: h, stride });
        self.surfaces += 1;
        self.shown = None;
        Ok(())
    }

    fn back_index(&self) -> u8 {
        match self.shown {
            Some(i) => (i + 1) % self.buffers,
            None => 0,
        }
    }

    /// Returns a canvas for the next frame (the buffer that is not on
    /// screen), resizing the surface if the window size changed.
    pub fn begin_frame(&mut self) -> Result<Canvas<'_>, WindowError> {
        let (pixels, width, height, stride, _) = self.back_buffer()?;
        Ok(Canvas::new(pixels, width, height, stride))
    }

    /// Like [`Window::begin_frame`], drawing with `cache` (kept by the
    /// caller from frame to frame).
    pub fn begin_frame_with<'a>(&'a mut self, cache: &'a mut DrawCache) -> Result<Canvas<'a>, WindowError> {
        self.begin_frame_in(cache).map(|(canvas, _)| canvas)
    }

    /// Like [`Window::begin_frame_with`], saying which buffer the frame is
    /// drawn into and which is on the screen.
    pub(crate) fn begin_frame_in<'a>(
        &'a mut self,
        cache: &'a mut DrawCache,
    ) -> Result<(Canvas<'a>, Buffers), WindowError> {
        let (pixels, width, height, stride, buffers) = self.back_buffer()?;
        Ok((Canvas::with_cache(pixels, width, height, stride, cache), buffers))
    }

    /// The buffer the next frame is drawn into, with its width, height and
    /// stride, and which it is.
    fn back_buffer(&mut self) -> Result<(&mut [u32], i32, i32, i32, Buffers), WindowError> {
        self.ensure_surface()?;
        let index = self.back_index();
        let buffers = Buffers { surface: self.surfaces, back: index, shown: self.shown };
        let s = self.surface.as_ref().ok_or(WindowError::NoMemory)?;
        let per = (s.stride * s.height) as usize;
        // SAFETY: the mapping holds `self.buffers` buffers of `per` pixels
        // (the surface is made again when that changes); the compositor only
        // reads the one on screen.
        let pixels =
            unsafe { core::slice::from_raw_parts_mut((s.map.as_ptr() as *mut u32).add(per * index as usize), per) };
        Ok((pixels, s.width, s.height, s.stride, buffers))
    }

    /// What the frame drawn since `begin_frame` changed of the one on
    /// screen, in bands of rows; `None` when there is none on screen to
    /// compare with (the first frame, or the first at a new size). Comparing
    /// reads both frames, which costs far less than the compositor redrawing,
    /// recomposing and copying a whole window.
    pub fn changes(&self) -> Option<Damage> {
        self.changes_outside(Rect::default())
    }

    /// Like [`Window::changes`], but `except` is left out: the place of a
    /// subsurface ([`crate::subsurface`]), which is compared only where it
    /// may have changed ([`Window::changes_within`]).
    pub fn changes_outside(&self, except: Rect) -> Option<Damage> {
        self.compare(|old, new, s| Damage::of_changes_outside(old, new, s.width, s.height, s.stride as usize, except))
    }

    /// Like [`Window::changes`], of what lies in `within` alone (where what
    /// is drawn over a subsurface may have changed).
    pub fn changes_within(&self, within: Rect) -> Option<Damage> {
        self.compare(|old, new, s| Damage::of_changes_within(old, new, s.width, s.height, s.stride as usize, within))
    }

    /// `compare` of the frame on screen and the one drawn since
    /// `begin_frame`; `None` when there is none on screen.
    fn compare(&self, compare: impl FnOnce(&[u32], &[u32], &Surface) -> Damage) -> Option<Damage> {
        let shown = self.shown?;
        let s = self.surface.as_ref()?;
        let per = (s.stride * s.height) as usize;
        // SAFETY: the mapping holds `self.buffers` buffers of `per` pixels,
        // among them the one on screen, which the compositor only reads, and
        // the one the frame was drawn into, which nothing writes now.
        let buffer =
            |i: u8| unsafe { core::slice::from_raw_parts((s.map.as_ptr() as *const u32).add(per * i as usize), per) };
        Some(compare(buffer(shown), buffer(self.back_index()), s))
    }

    /// Shows the frame drawn since `begin_frame`. `damage` lists changed
    /// rectangles (empty = everything).
    pub fn present(&mut self, damage: &[Rect]) -> Result<(), WindowError> {
        self.present_with(damage, &[], &[])
    }

    /// Like [`Window::present`], the frame placing the window's subsurfaces
    /// as `subsurfaces` says, its buffer drawn over them within `overlays`
    /// (see `display::present`).
    pub fn present_with(
        &mut self,
        damage: &[Rect],
        subsurfaces: &[dp::Placement],
        overlays: &[Rect],
    ) -> Result<(), WindowError> {
        let index = self.back_index();
        let wire = |r: &Rect| dp::Rect::new(r.x, r.y, r.w as u32, r.h as u32);
        let (rects, overlays) = (damage.iter().map(wire).collect(), overlays.iter().map(wire).collect());
        self.presented_ns = runtime::time::now_ns();
        self.display
            .present(self.id, index, rects, subsurfaces.to_vec(), overlays)
            .map_err(WindowError::Ipc)?
            .map_err(WindowError::Display)?;
        self.shown = Some(index);
        self.in_flight = true;
        Ok(())
    }

    pub fn set_title(&self, title: &str) {
        let _ = self.display.set_title(self.id, String::from(title));
    }

    pub fn set_cursor(&self, cursor: Cursor) {
        let _ = self.display.set_cursor(self.id, cursor);
    }

    pub fn set_state(&self, state: WindowState) {
        let _ = self.display.set_state(self.id, state);
    }

    pub(crate) fn set_position(&self, x: i32, y: i32) {
        let _ = self.display.set_position(self.id, x, y);
    }

    /// Has the window hear whether another program's window lies over
    /// `area` of it (`display::guard`, for the shell's windows).
    pub(crate) fn guard(&self, area: Rect) {
        let _ = self.display.guard(self.id, dp::Rect::new(area.x, area.y, area.w as u32, area.h as u32));
    }

    /// Keeps the screen from locking for want of input while `awake`, as
    /// long as the window can be seen (`display::keep_awake`).
    pub fn keep_awake(&self, awake: bool) {
        let _ = self.display.keep_awake(self.id, awake);
    }

    /// Says what the window's client plays (`None`: nothing), for the
    /// media keys (`display::set_media`).
    pub fn set_media(&self, state: Option<MediaState>) {
        let _ = self.display.set_media(self.id, state);
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.display.destroy_window(self.id);
    }
}
