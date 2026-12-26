// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The immediate-mode UI context.
//!
//! Each frame the application's `update` receives a [`Ui`]: it draws widgets
//! at explicit rectangles and learns about interactions in the same call
//! (`if ui.button(r, "Save") { ... }`). State that must survive between
//! frames (focus, scroll offsets, text cursors, open menus) lives in
//! [`UiState`], keyed by widget [`Id`]s.
//!
//! The keyboard is an open menu's while one is, then a modal dialog's while
//! one is up (one shown in the previous frame): widgets outside it see no
//! keys or typed text ([`Ui::input`]), none of them has the focus
//! ([`Ui::focused`]), and the dialog's content gets the keys
//! ([`Ui::modal`]).

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use gfx::{Align, Canvas, Color, Rect};
use proto::display::{self as dp, Cursor, WindowEvent, WindowState, modifiers};

use crate::fonts::SharedText;
use crate::theme::{Font, Theme};
use crate::window::{Display, FrameTiming};

/// Identifies a widget across frames.
pub type Id = u64;

/// FNV-1a hash of a string mixed with a salt.
pub fn hash_id(salt: u64, s: &str) -> Id {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ salt;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// A key press delivered this frame.
#[derive(Debug, Clone)]
pub struct KeyPress {
    pub code: u16,
    pub modifiers: u32,
    pub repeat: bool,
    /// The character typed (also appended to [`Input::text`]); widgets that
    /// must see keys and text in order use this instead.
    pub ch: Option<char>,
}

/// The most pointer positions [`Input::moves`] keeps between two frames.
pub const MAX_MOVES: usize = 4096;
/// The most events [`Input::events`] keeps between two frames.
pub const MAX_EVENTS: usize = 4096;

/// Input accumulated since the previous frame.
#[derive(Debug, Clone, Default)]
pub struct Input {
    /// Pointer position (window coordinates), `None` when outside.
    pub pointer: Option<(i32, i32)>,
    /// Every position the pointer moved or was pressed at since the previous frame, in order
    /// (the last one is [`Input::pointer`]), so that what draws with the pointer follows its
    /// path rather than one point a frame. At most [`MAX_MOVES`]: past that, positions are
    /// dropped until the next frame.
    pub moves: Vec<(i32, i32)>,
    pub down: [bool; 3],
    pub pressed: [bool; 3],
    pub released: [bool; 3],
    /// Click count of the most recent press (2 = double click).
    pub clicks: u8,
    pub scroll: (i32, i32),
    pub text: String,
    pub keys: Vec<KeyPress>,
    pub modifiers: u32,
    pub focused: bool,
    pub now: u64,
    /// The window's input events since the previous frame, in order: what
    /// the fields above sum up, key releases too, for what must see input
    /// as it happened rather than frame by frame (a web page, which gets
    /// it as events). At most [`MAX_EVENTS`]: past that, events are
    /// dropped until the next frame.
    pub events: Vec<WindowEvent>,
}

impl Input {
    /// A copy without key presses and typed text, given to widgets while a
    /// menu or a modal dialog has the keyboard.
    pub fn without_keys(&self) -> Input {
        Input {
            pointer: self.pointer,
            moves: self.moves.clone(),
            down: self.down,
            pressed: self.pressed,
            released: self.released,
            clicks: self.clicks,
            scroll: self.scroll,
            text: String::new(),
            keys: Vec::new(),
            modifiers: self.modifiers,
            focused: self.focused,
            now: self.now,
            events: self.events.iter().filter(|e| !matches!(e, WindowEvent::Key { .. })).cloned().collect(),
        }
    }

    /// Clears the per-frame fields.
    pub fn begin_frame(&mut self) {
        self.moves.clear();
        self.pressed = [false; 3];
        self.released = [false; 3];
        self.scroll = (0, 0);
        self.text.clear();
        self.keys.clear();
        self.events.clear();
    }

    /// Ends a frame: clears what it used, but for the keys and typed text
    /// that were nobody's (`unclaimed`, [`Ui::keys_unclaimed`]), which the
    /// next frame gets.
    pub(crate) fn end_frame(&mut self, unclaimed: bool) {
        let kept = unclaimed.then(|| {
            let events = self.events.iter().filter(|e| matches!(e, WindowEvent::Key { .. })).cloned().collect();
            (core::mem::take(&mut self.text), core::mem::take(&mut self.keys), events)
        });
        self.begin_frame();
        if let Some((text, keys, events)) = kept {
            (self.text, self.keys, self.events) = (text, keys, events);
        }
    }

    /// Returns `true` if the event must be applied in a fresh frame (so
    /// that a press and its release are seen in different frames, and a
    /// release or a turn of the wheel with the pointer still there, however
    /// soon it leaves the window).
    pub fn needs_flush_before(&self, ev: &WindowEvent) -> bool {
        match ev {
            WindowEvent::PointerButton { button, pressed, .. } => {
                let b = (*button as usize).min(2);
                if *pressed { self.released[b] || self.pressed[b] } else { self.pressed[b] }
            }
            WindowEvent::PointerLeave {} => self.released.contains(&true) || self.scroll != (0, 0),
            _ => false,
        }
    }

    pub fn apply(&mut self, ev: &WindowEvent) {
        let input = matches!(
            ev,
            WindowEvent::PointerMove { .. }
                | WindowEvent::PointerButton { .. }
                | WindowEvent::PointerLeave {}
                | WindowEvent::Scroll { .. }
                | WindowEvent::Key { .. }
                | WindowEvent::Focus { .. }
        );
        if input && self.events.len() < MAX_EVENTS {
            self.events.push(ev.clone());
        }
        match ev {
            WindowEvent::PointerMove { x, y } => {
                self.pointer = Some((*x, *y));
                self.record_move(*x, *y);
            }
            WindowEvent::PointerLeave {} => {
                if !self.down.iter().any(|d| *d) {
                    self.pointer = None;
                }
            }
            WindowEvent::PointerButton { x, y, button, pressed, clicks } => {
                let b = (*button as usize).min(2);
                self.pointer = Some((*x, *y));
                self.record_move(*x, *y);
                self.down[b] = *pressed;
                if *pressed {
                    self.pressed[b] = true;
                    self.clicks = *clicks;
                } else {
                    self.released[b] = true;
                }
            }
            WindowEvent::Scroll { dx, dy } => {
                self.scroll.0 += dx;
                self.scroll.1 += dy;
            }
            WindowEvent::Key { code, pressed, repeat, modifiers, text } => {
                self.modifiers = *modifiers;
                if *pressed {
                    let mut ch = None;
                    if modifiers & (modifiers::CTRL | modifiers::ALT | modifiers::SUPER) == 0 {
                        // Control characters are delivered as key codes only.
                        for c in text.chars().filter(|c| !c.is_control() || *c == '\t') {
                            self.text.push(c);
                            ch = ch.or(Some(c));
                        }
                    }
                    self.keys.push(KeyPress { code: *code, modifiers: *modifiers, repeat: *repeat, ch });
                }
            }
            WindowEvent::Focus { focused } => {
                self.focused = *focused;
                if !focused {
                    self.down = [false; 3];
                    self.modifiers = 0;
                }
            }
            _ => {}
        }
    }

    /// Adds a position to [`Input::moves`] (not one that repeats the last).
    fn record_move(&mut self, x: i32, y: i32) {
        if self.moves.len() < MAX_MOVES && self.moves.last() != Some(&(x, y)) {
            self.moves.push((x, y));
        }
    }

    pub fn key(&self, code: u16) -> bool {
        self.keys.iter().any(|k| k.code == code)
    }

    /// Whether the key `code` went down: [`Input::key`] without the
    /// repeats of a key held. What answers a question takes this, so that
    /// the key held that asked it (or one stuck) does not answer it too.
    pub fn pressed(&self, code: u16) -> bool {
        self.keys.iter().any(|k| k.code == code && !k.repeat)
    }

    pub fn ctrl(&self) -> bool {
        self.modifiers & modifiers::CTRL != 0
    }

    pub fn shift(&self) -> bool {
        self.modifiers & modifiers::SHIFT != 0
    }

    pub fn alt(&self) -> bool {
        self.modifiers & modifiers::ALT != 0
    }
}

/// Persistent state of a single-line text editor.
#[derive(Debug, Clone, Copy, Default)]
pub struct TextEditState {
    pub cursor: usize,
    pub anchor: usize,
    pub scroll: f32,
    pub blink_start: u64,
}

/// How many frames an animated value outlives its last use (see
/// [`UiState`]'s `animations`).
pub(crate) const ANIMATION_FRAMES: u64 = 256;

/// A value [`Ui::animate`] moves, and the frame that last asked for it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Animation {
    value: f32,
    frame: u64,
}

/// State that survives between frames.
#[derive(Default)]
pub struct UiState {
    pub hot: Option<Id>,
    pub active: Option<Id>,
    pub focus: Option<Id>,
    pub floats: BTreeMap<Id, f32>,
    pub edits: BTreeMap<Id, TextEditState>,
    /// Open menu: (menu bar id, menu index).
    pub open_menu: Option<(Id, usize)>,
    /// Open context menu: (id, position).
    pub context_menu: Option<(Id, i32, i32)>,
    /// Item of the open menu highlighted with the keyboard, and the pointer
    /// position at that moment (moving the pointer hands over to the mouse).
    pub menu_key: Option<(usize, Option<(i32, i32)>)>,
    /// How far the open context menu is scrolled (pixels): it has more
    /// items than the window has room for.
    pub(crate) menu_scroll: i32,
    /// The open context menu is to show its highlighted item
    /// ([`Ui::highlight_menu_item`]).
    pub(crate) menu_reveal: bool,
    /// A release of the button chooses the open context menu's item under
    /// it: not while the button that opened the menu is still down.
    pub(crate) menu_armed: bool,
    /// Overlay rectangles drawn last frame (they capture the pointer).
    pub overlays: Vec<Rect>,
    /// A modal dialog was shown last frame: it has the keyboard, and
    /// everything outside it is inert.
    pub modal: bool,
    pub tooltip: Option<(Id, u64)>,
    /// The title last set with `Ui::set_title`.
    pub title: String,
    /// Whether the window keeps the screen awake, as last asked with
    /// `Ui::keep_awake`.
    pub keep_awake: bool,
    /// The values [`Ui::animate`] moves, by widget. A widget's id may
    /// change as it moves (a button's comes from its rectangle), so values
    /// no frame asked for in [`ANIMATION_FRAMES`] go: no longer drawn,
    /// their widgets are at rest.
    pub(crate) animations: BTreeMap<Id, Animation>,
    /// What the window's buffers hold where it shows a subsurface
    /// ([`Ui::subsurface`]), and where this frame places its subsurfaces.
    pub(crate) kept: crate::subsurface::Kept,
    /// What the window asks the user to allow, and where ([`Ui::guard`]).
    pub(crate) guard: crate::guard::Guard,
    pub(crate) placements: Vec<dp::Placement>,
    /// Frames finished.
    frames: u64,
}

/// Fonts and other per-window resources shared by all frames.
pub struct Context {
    /// The text context, the process's (shared by its windows).
    pub text: SharedText,
    pub fonts: [usize; 4],
    pub theme: Theme,
    pub display: Display,
    pub window_id: u32,
}

impl Context {
    pub fn font(&self, f: Font) -> usize {
        self.fonts[f as usize]
    }
}

/// Deferred drawing for overlays (menus, tooltips) after the main pass.
pub(crate) enum Overlay {
    Menu { rect: Rect, items: Vec<crate::menu::MenuItem>, hovered: Option<usize>, scroll: i32 },
    Tooltip { rect: Rect, text: String },
}

/// The per-frame UI context.
pub struct Ui<'a> {
    pub canvas: Canvas<'a>,
    pub ctx: &'a mut Context,
    /// Per-window persistent widget state.
    pub state: &'a mut UiState,
    /// This frame's input. While a menu is open, or a modal dialog is up
    /// and this is outside it, its keys and typed text are withheld: the
    /// menu, or the dialog, has the keyboard.
    pub input: &'a Input,
    /// This frame's complete input, for menus and the dialog's content.
    pub(crate) menu_input: &'a Input,
    /// This frame's input without keys and typed text.
    pub(crate) quiet: &'a Input,
    pub width: i32,
    pub height: i32,
    pub(crate) cursor: Cursor,
    pub(crate) repaint_at: Option<u64>,
    pub(crate) overlays: Vec<Overlay>,
    pub(crate) new_overlay_rects: Vec<Rect>,
    /// Pointer input is hidden from widgets (covered by an overlay/modal).
    pub(crate) blocked: bool,
    /// What is drawn now is a modal dialog's content.
    pub(crate) in_modal: bool,
    /// A modal dialog was shown in this frame.
    pub(crate) modal_shown: bool,
    /// The keyboard was a modal dialog's as the frame began.
    keyboard_modal: bool,
    /// A tooltip was asked for in this frame (see [`Ui::tooltip`]).
    pub(crate) tooltip_asked: bool,
    /// The keyboard was a modal dialog's, and none was shown in the frame
    /// (it went): its keys and typed text were nobody's, and are the next
    /// frame's (see [`Input::end_frame`]), which follows at once.
    pub(crate) keys_unclaimed: bool,
    pub(crate) salt: u64,
    pub(crate) close_requested: bool,
    pub(crate) skip_present: bool,
    pub(crate) window_state: WindowState,
    pub(crate) frame_timing: FrameTiming,
}

/// Result of interacting with a widget area.
#[derive(Debug, Clone, Copy, Default)]
pub struct Response {
    pub rect: Rect,
    pub hovered: bool,
    /// Primary button went down on the widget this frame.
    pub pressed: bool,
    /// Primary button was released over the widget after pressing on it.
    pub clicked: bool,
    pub double_clicked: bool,
    /// Primary button is held after pressing on the widget.
    pub held: bool,
    pub right_clicked: bool,
}

impl<'a> Ui<'a> {
    /// Starts a frame (the runner calls this; see [`crate::Host`]).
    pub fn new(canvas: Canvas<'a>, ctx: &'a mut Context, state: &'a mut UiState, input: &'a Input) -> Ui<'a> {
        let (width, height) = (canvas.width(), canvas.height());
        let blocked_by_overlay = input.pointer.is_some_and(|(x, y)| state.overlays.iter().any(|r| r.contains(x, y)));
        let blocked = blocked_by_overlay || state.modal;
        state.hot = None;
        Ui {
            canvas,
            ctx,
            state,
            input,
            menu_input: input,
            quiet: input,
            width,
            height,
            cursor: Cursor::Arrow,
            repaint_at: None,
            overlays: Vec::new(),
            new_overlay_rects: Vec::new(),
            blocked,
            in_modal: false,
            modal_shown: false,
            keyboard_modal: false,
            tooltip_asked: false,
            keys_unclaimed: false,
            salt: 0,
            close_requested: false,
            skip_present: false,
            window_state: WindowState::Normal,
            frame_timing: FrameTiming::default(),
        }
    }

    /// Starts a frame of a window's UI with this frame's complete `input`,
    /// and `quiet`, its copy without keys and typed text
    /// ([`Input::without_keys`]), which is what widgets see while the
    /// keyboard is another's: an open menu's, or a modal dialog's (see
    /// [`Ui::modal`]).
    pub(crate) fn for_frame(
        canvas: Canvas<'a>,
        ctx: &'a mut Context,
        state: &'a mut UiState,
        input: &'a Input,
        quiet: &'a Input,
    ) -> Ui<'a> {
        let taken = state.open_menu.is_some() || state.context_menu.is_some() || state.modal;
        let modal = state.modal && state.open_menu.is_none() && state.context_menu.is_none();
        let mut ui = Ui::new(canvas, ctx, state, if taken { quiet } else { input });
        ui.menu_input = input;
        ui.quiet = quiet;
        ui.keyboard_modal = modal;
        ui
    }

    pub fn theme(&self) -> &Theme {
        &self.ctx.theme
    }

    /// Whether a menu is open (it has the keyboard).
    pub(crate) fn menu_open(&self) -> bool {
        self.state.open_menu.is_some() || self.state.context_menu.is_some()
    }

    /// Whether a modal dialog is up and what is drawn now is outside it.
    pub(crate) fn behind_modal(&self) -> bool {
        self.state.modal && !self.in_modal
    }

    pub fn rect(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    pub fn now(&self) -> u64 {
        self.input.now
    }

    /// An id for `label`, unique within the current salt scope.
    pub fn id(&self, label: &str) -> Id {
        hash_id(self.salt, label)
    }

    /// Runs `f` with ids salted by `scope` (for repeated widget groups).
    pub fn scope<R>(&mut self, scope: u64, f: impl FnOnce(&mut Ui<'a>) -> R) -> R {
        let old = self.salt;
        self.salt = self.salt.wrapping_mul(31).wrapping_add(scope.wrapping_add(1));
        let r = f(self);
        self.salt = old;
        r
    }

    /// Pointer position if it is not hidden by an overlay.
    pub fn pointer(&self) -> Option<(i32, i32)> {
        if self.blocked { None } else { self.input.pointer }
    }

    pub fn hovered(&self, r: Rect) -> bool {
        self.pointer().is_some_and(|(x, y)| r.contains(x, y))
    }

    /// Hides the pointer from the widgets that follow in this frame while it
    /// is over `r`: for something that floats over them (a notice), which
    /// handles its own pointer input before them and is drawn after them.
    pub fn cover(&mut self, r: Rect) {
        if self.hovered(r) {
            self.blocked = true;
        }
    }

    /// Requests another frame at `deadline` (monotonic ns) for animation.
    pub fn repaint_at(&mut self, deadline: u64) {
        self.repaint_at = Some(self.repaint_at.map_or(deadline, |d| d.min(deadline)));
    }

    /// Requests another frame as soon as possible.
    pub fn repaint(&mut self) {
        self.repaint_at(self.input.now);
    }

    pub fn set_cursor(&mut self, c: Cursor) {
        self.cursor = c;
    }

    /// Declares that this frame looks exactly like the one on screen, so it
    /// is not presented (saving the compositor a redraw). Only valid when
    /// nothing visible changed since the last presented frame.
    pub fn skip_present(&mut self) {
        self.skip_present = true;
    }

    /// Shows subsurface `id` (one of the window's, see `proto::display`) in
    /// `rect` of the window (whatever the canvas's origin), with `background`
    /// where its buffer does not reach ([`crate::subsurface`]): a picture of
    /// its own, such as a web page, whose frames reach the screen without
    /// the window's.
    ///
    /// What the frame draws over it (a menu, a bar) is shown over it,
    /// blended: the window's buffer is kept transparent there but for that,
    /// which the canvas notes as it is drawn, so it is shown before
    /// anything else is drawn where it lies. The frame's buffer is erased
    /// again only where something was drawn over it when that buffer was
    /// drawn last, and compared with the frame on the screen only where
    /// either drew over it: the window's frames cost what is drawn over
    /// it, never the subsurface. It is for windows that paint every pixel
    /// themselves ([`crate::App::paints_every_pixel`]): a frame that starts
    /// cleared erases all of it. That is so of the first a frame shows; the
    /// place of any other is erased whole each frame, and the window's
    /// buffer blended over all of it.
    pub fn subsurface(&mut self, id: u32, rect: Rect, background: Color) {
        let rect = rect.intersect(&Rect::new(0, 0, self.width, self.height));
        // The compositor takes a few, which do not overlap.
        let overlaps =
            |p: &dp::Placement| Rect::new(p.rect.x, p.rect.y, p.rect.w as i32, p.rect.h as i32).intersects(&rect);
        let placements = &self.state.placements;
        if rect.is_empty() || placements.len() >= dp::PLACEMENTS_MAX || placements.iter().any(overlaps) {
            return;
        }
        for r in self.state.kept.show(rect).rects() {
            self.canvas.erase(*r);
        }
        let at = dp::Rect::new(rect.x, rect.y, rect.w as u32, rect.h as u32);
        let background = background.premul() & 0xFF_FFFF;
        self.state.placements.push(dp::Placement { subsurface: id, rect: at, background });
    }

    /// The window's state (normal, maximised, minimised or full screen).
    pub fn window_state(&self) -> WindowState {
        self.window_state
    }

    /// When the last frame acknowledged by the compositor was presented and
    /// when it is seen: a frame drawn now is seen at
    /// [`FrameTiming::earliest`] at the earliest.
    pub fn frame_timing(&self) -> FrameTiming {
        self.frame_timing
    }

    /// Asks the window system to maximise, restore, minimise or show the
    /// window full screen; the change arrives as a new frame size.
    pub fn set_window_state(&mut self, state: WindowState) {
        let _ = self.ctx.display.set_state(self.ctx.window_id, state);
    }

    /// Raises, restores and focuses the window — for example when a second
    /// instance of a single-instance application hands it a file.
    pub fn activate(&mut self) {
        let _ = self.ctx.display.activate_window(self.ctx.window_id);
    }

    /// Sets the window's title (a no-op when it is unchanged).
    pub fn set_title(&mut self, title: &str) {
        if self.state.title != title {
            self.state.title = title.into();
            let _ = self.ctx.display.set_title(self.ctx.window_id, title.into());
        }
    }

    /// Keeps the screen from locking for want of input while `awake`, as
    /// long as the window can be seen: for while something plays (a video,
    /// a slideshow), not merely while the window is open
    /// (`display::keep_awake`). A no-op when it is unchanged.
    pub fn keep_awake(&mut self, awake: bool) {
        if self.state.keep_awake != awake {
            self.state.keep_awake = awake;
            let _ = self.ctx.display.keep_awake(self.ctx.window_id, awake);
        }
    }

    /// Asks the application loop to close the window after this frame.
    pub fn close_window(&mut self) {
        self.close_requested = true;
    }

    /// Basic button-like interaction for an area.
    pub fn interact(&mut self, id: Id, r: Rect) -> Response {
        let hovered = self.hovered(r);
        let st = &mut self.state;
        if hovered {
            st.hot = Some(id);
        }
        let pressed = hovered && self.input.pressed[0];
        if pressed {
            st.active = Some(id);
        }
        let is_active = st.active == Some(id);
        let clicked = is_active && self.input.released[0] && hovered;
        if is_active && self.input.released[0] {
            st.active = None;
        }
        Response {
            rect: r,
            hovered,
            pressed,
            clicked,
            double_clicked: pressed && self.input.clicks >= 2,
            held: is_active && self.input.down[0],
            right_clicked: hovered && self.input.pressed[1],
        }
    }

    /// Whether widget `id` has the keyboard focus: while a modal dialog is
    /// up, only its content can have it.
    pub fn focused(&self, id: Id) -> bool {
        self.state.focus == Some(id) && !self.behind_modal()
    }

    pub fn focus(&mut self, id: Id) {
        self.state.focus = Some(id);
    }

    /// Smoothly animates a per-widget value towards `target` (0..=1).
    pub fn animate(&mut self, id: Id, target: f32, speed_per_sec: f32) -> f32 {
        let frame = self.state.frames;
        let a = self.state.animations.entry(id).or_insert(Animation { value: target, frame });
        a.frame = frame;
        if (a.value - target).abs() < 0.001 {
            a.value = target;
            return target;
        }
        // Frames arrive irregularly; assume ~30 fps steps.
        let step = speed_per_sec / 30.0;
        a.value = if a.value < target { (a.value + step).min(target) } else { (a.value - step).max(target) };
        let value = a.value;
        let now = self.now();
        self.repaint_at(now + 30_000_000);
        value
    }

    // ---- text --------------------------------------------------------------

    /// Draws one line of text centred vertically in `r`.
    pub fn label(&mut self, r: Rect, text: &str, font: Font, size: f32, color: Color, align: Align) {
        let f = self.ctx.font(font);
        self.ctx.text.draw_in(&mut self.canvas, f, size, r, text, color, align);
    }

    /// Body text in the default style.
    pub fn text(&mut self, r: Rect, text: &str) {
        let (size, color) = (self.ctx.theme.font_size, self.ctx.theme.text);
        self.label(r, text, Font::Regular, size, color, Align::Left);
    }

    pub fn heading(&mut self, r: Rect, text: &str) {
        let (size, color) = (self.ctx.theme.heading_size, self.ctx.theme.text);
        self.label(r, text, Font::Bold, size, color, Align::Left);
    }

    /// Word-wrapped text from the top of `r`; returns the height used.
    pub fn paragraph(&mut self, r: Rect, text: &str, size: f32, color: Color) -> i32 {
        let f = self.ctx.font(Font::Regular);
        self.ctx.text.draw_wrapped(&mut self.canvas, f, size, r, text, color, Align::Left)
    }

    pub fn measure(&self, text: &str, font: Font, size: f32) -> f32 {
        self.ctx.text.measure(self.ctx.font(font), size, text)
    }

    // ---- clipboard ---------------------------------------------------------

    /// Puts `text` on the clipboard (the window system takes it while this
    /// window's process has the focus).
    pub fn set_clipboard(&mut self, text: &str) {
        let _ = self.ctx.display.set_clipboard(String::from(text));
    }

    /// The clipboard's text: empty unless this window's process has the
    /// focus (the window system shows the clipboard to it alone).
    pub fn clipboard(&mut self) -> String {
        self.ctx.display.get_clipboard().ok().and_then(Result::ok).unwrap_or_default()
    }

    /// Finishes the frame (called by the runner after drawing): draws the
    /// overlays and records what they cover, and what of the frame's input
    /// was nobody's.
    pub fn finish(&mut self) {
        let overlays = core::mem::take(&mut self.overlays);
        for o in overlays {
            match o {
                Overlay::Menu { rect, items, hovered, scroll } => {
                    crate::menu::draw_dropdown(self, rect, &items, hovered, scroll)
                }
                Overlay::Tooltip { rect, text } => {
                    let th = self.ctx.theme.clone();
                    self.canvas.draw_shadow(rect, 6, 8, Color::rgba(0, 0, 0, 90));
                    self.canvas.fill_rounded_rect(rect, 6.0, Color::hex(0x2E2E36));
                    self.canvas.stroke_rounded_rect(rect, 6.0, 1.0, th.border_strong);
                    self.label(rect.inset(8, 0, 8, 0), &text, Font::Regular, th.small_size, th.text, Align::Center);
                }
            }
        }
        self.state.overlays = core::mem::take(&mut self.new_overlay_rects);
        self.state.modal = self.modal_shown;
        let keys = &self.menu_input;
        self.keys_unclaimed =
            self.keyboard_modal && !self.modal_shown && (!keys.keys.is_empty() || !keys.text.is_empty());
        if self.keys_unclaimed {
            self.repaint();
        }
        // Releasing the button anywhere ends any press interaction.
        if self.input.released[0] && !self.input.down[0] {
            self.state.active = None;
        }
        // The pointer rests on no widget with a tooltip: the next one waits.
        if !self.tooltip_asked {
            self.state.tooltip = None;
        }
        let state = &mut *self.state;
        state.frames += 1;
        if state.frames.is_multiple_of(ANIMATION_FRAMES) {
            let now = state.frames;
            state.animations.retain(|_, a| now - a.frame < ANIMATION_FRAMES);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use alloc::rc::Rc;
    use alloc::vec;

    use super::*;

    /// A window's context without fonts or a display: nothing in the tests
    /// may call the compositor.
    pub(crate) fn context() -> Context {
        let channel = runtime::object::Channel::from_handle(runtime::object::Handle::invalid());
        Context {
            text: SharedText::new(gfx::Text::new()),
            fonts: [0; 4],
            theme: Theme::dark(),
            display: Rc::new(proto::display::display::Client::new(channel)),
            window_id: 0,
        }
    }

    /// Draws a frame with `input`, and ends it, as a [`crate::Host`] does;
    /// returns what `draw` returns.
    pub(crate) fn frame<R>(
        ctx: &mut Context,
        state: &mut UiState,
        input: &mut Input,
        draw: impl FnOnce(&mut Ui) -> R,
    ) -> R {
        let mut pixels = vec![0u32; 480 * 360];
        let quiet = input.without_keys();
        let mut ui = Ui::for_frame(Canvas::new(&mut pixels, 480, 360, 480), ctx, state, input, &quiet);
        let out = draw(&mut ui);
        ui.finish();
        let unclaimed = ui.keys_unclaimed;
        drop(ui);
        input.end_frame(unclaimed);
        out
    }

    #[test]
    fn a_frame_sees_every_position_the_pointer_passed() {
        let mut input = Input::default();
        let moved = |x, y| WindowEvent::PointerMove { x, y };
        for ev in [moved(1, 1), moved(5, 2), moved(5, 2), moved(9, 4)] {
            input.apply(&ev);
        }
        input.apply(&WindowEvent::PointerButton { x: 10, y: 4, button: 0, pressed: true, clicks: 1 });
        assert_eq!(input.moves, [(1, 1), (5, 2), (9, 4), (10, 4)], "in order, without repeats");
        assert_eq!(input.pointer, Some((10, 4)));
        assert_eq!(input.without_keys().moves, input.moves);
        input.end_frame(false);
        assert!(input.moves.is_empty());
        for i in 0..MAX_MOVES as i32 + 10 {
            input.apply(&moved(i, 0));
        }
        assert_eq!(input.moves.len(), MAX_MOVES);
        assert_eq!(input.pointer, Some((MAX_MOVES as i32 + 9, 0)), "the pointer itself follows on");
    }

    #[test]
    fn a_frame_sees_its_events_in_order() {
        let mut input = Input::default();
        let key = |pressed| WindowEvent::Key { code: 30, pressed, repeat: false, modifiers: 0, text: "a".into() };
        let events = [
            WindowEvent::PointerMove { x: 3, y: 4 },
            key(true),
            WindowEvent::Scroll { dx: 0, dy: -1 },
            key(false),
            WindowEvent::FrameDone { shown: 0, seen_ns: 0, period_ns: 0 },
        ];
        for ev in &events {
            input.apply(ev);
        }
        // Input events only, key releases among them.
        assert_eq!(input.events, events[..4]);
        // While another has the keyboard, no keys.
        assert_eq!(input.without_keys().events, [events[0].clone(), events[2].clone()]);
        // Keys nobody claimed go on to the next frame, as typed text does.
        input.end_frame(true);
        assert_eq!(input.events, [events[1].clone(), events[3].clone()]);
        input.end_frame(false);
        assert!(input.events.is_empty());
        for _ in 0..MAX_EVENTS + 5 {
            input.apply(&events[0]);
        }
        assert_eq!(input.events.len(), MAX_EVENTS);
    }

    /// Applies `events`, which wait together, and draws their frames, as a
    /// [`crate::Host`] does; returns what `draw` returns in each.
    fn frames<R>(events: &[WindowEvent], mut draw: impl FnMut(&mut Ui) -> R) -> Vec<R> {
        let (mut ctx, mut state, mut input) = (context(), UiState::default(), Input::default());
        let mut out = Vec::new();
        for ev in events {
            if input.needs_flush_before(ev) {
                out.push(frame(&mut ctx, &mut state, &mut input, &mut draw));
            }
            input.apply(ev);
        }
        out.push(frame(&mut ctx, &mut state, &mut input, &mut draw));
        out
    }

    #[test]
    fn what_the_pointer_did_last_is_seen_before_it_leaves() {
        let r = Rect::new(0, 0, 40, 20);
        let there = WindowEvent::PointerMove { x: 20, y: 10 };
        let button = |pressed| WindowEvent::PointerButton { x: 20, y: 10, button: 0, pressed, clicks: 1 };
        let leave = WindowEvent::PointerLeave {};
        let click = [there.clone(), button(true), button(false), leave.clone()];
        let seen = frames(&click, |ui| {
            let resp = ui.interact(1, r);
            (resp.clicked, resp.hovered)
        });
        assert_eq!(seen, [(false, true), (true, true), (false, false)]);
        let wheel = [there.clone(), WindowEvent::Scroll { dx: 0, dy: -1 }, leave.clone()];
        assert_eq!(frames(&wheel, |ui| ui.scroll_area(r, "area", 500, |_, offset| offset)), [48, 48]);
        // It did nothing: one frame, without it.
        assert_eq!(frames(&[there, leave], |ui| ui.hovered(r)), [false]);
    }

    /// Adds the keys `codes` and the typed `text` to `input`.
    pub(crate) fn press(input: &mut Input, codes: &[u16], text: &str) {
        for &code in codes {
            input.keys.push(KeyPress { code, modifiers: 0, repeat: false, ch: None });
        }
        input.text.push_str(text);
    }
}
