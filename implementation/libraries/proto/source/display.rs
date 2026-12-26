// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The display protocol: how applications get windows from the compositor.
//!
//! A client creates a window, then attaches pixel buffers that live in a
//! shared VMO (premultiplied `0xAARRGGBB`, typically two buffers for double
//! buffering). It draws into a buffer and `present`s it with the damaged
//! rectangles; the compositor answers with a `FrameDone` event when it has
//! finished reading the previous buffer, which paces clients to the display.
//!
//! The compositor draws window decorations (title bar, frame, shadow) itself,
//! so a window stays movable when its client hangs. A client that does not
//! answer the user's request to close a window (asking the compositor for
//! nothing for a few seconds) is shown as not responding, and a second
//! request closes its connection, which takes its windows away.
//! Events for a window (input, resize requests, focus) arrive on a separate
//! per-window event channel. A client that falls behind reading them loses
//! nothing that carries state: pointer motion is merged, the latest size
//! and focus replace older ones, and a key or button pressed while it is far
//! behind is dropped together with its release.
//!
//! **Subsurfaces.** A window may show pictures of its own in parts of it
//! (a web page, a video) that are presented apart from its frames, so that
//! their frames reach the screen without the client drawing, copying or
//! presenting the window again. A process makes a subsurface for one of its
//! windows (`create_subsurface`, from any of its connections: the one that
//! presents the pictures may be a thread's own), attaches buffers to it,
//! each a memory object of its own (`attach_subsurface_buffer`), and
//! presents one at a time with what changed (`present_subsurface`): the
//! answer names the buffer shown before, which the compositor reads no more,
//! so that it can be drawn into again (or, while the GPU may still be
//! reading it, as the compositor samples buffers in place, a
//! `SubsurfaceEvent::Released` names it once it does not). A frame of the
//! window places its subsurfaces (`present`): where each shows, cut to its
//! rectangle, and what of the window's own buffer is drawn over them (its
//! overlays: a menu, a bar), blended with its alpha; elsewhere a subsurface
//! hides the window's buffer, which is not read there. A subsurface's
//! pictures are opaque, as an opaque window's are, and input goes to the
//! window as before. Its frames are paced as the window's are: a
//! `SubsurfaceEvent::FrameDone` on its own event channel once the picture
//! presented last is on the screen, and not while it cannot be seen (not
//! placed, or its window minimised).
//!
//! **Headless windows.** An application the voice agent works in for the
//! user, which the user need not see (a command it runs, a document it
//! edits), runs in the background: its process runs *headless*, and its
//! windows are headless. A headless window is a window like any other to
//! its client (it is configured, it presents its frames, its subsurfaces
//! go with it), but the screen does not show it: it is not drawn, takes
//! neither the focus nor the pointer nor the keyboard, opens no popups,
//! keeps nothing awake, has no part in the clipboard, and is neither on the
//! taskbar nor among the windows Alt+Tab goes through. Its frames are
//! acknowledged while a mirror of it is seen (below), a few times a second,
//! and otherwise once a second at most: an application in the background
//! draws little for nobody, but what it does as it draws (coming to the
//! front as another instance hands it a file) still happens. Only the
//! agent starts a process headless: it asks the window
//! system for a token (`headless_token`), which the launcher hands the
//! application as it starts (`launcher::launch_headless`), and which the
//! application presents before it makes a window (`run_headless`). Every
//! headless window is therefore the agent's work, which the shell shows in
//! the agent's window. A headless window comes on the screen, with the
//! others of its process, when it is activated (`activate_window`: the
//! user, the shell, the agent through the shell, or the application itself
//! as another instance hands it a file), or goes to the taskbar without
//! the focus (`minimize_window`, the shell's): its process is an ordinary
//! one from then on, the user's.
//!
//! **Mirrors.** The shell may show a live picture of a window in one of its
//! own (`create_mirror`): the agent's window shows what the applications
//! in the background do. A mirror is placed by its window's frames as a
//! subsurface is, and shows its source's client area as its frames show it
//! (its subsurfaces too), scaled to fit and centred, a few times a second
//! at most. The shell never reads the pixels: the window system draws
//! them.
//!
//! **The workspace.** The shell may put a workspace under the applications'
//! windows (`WindowKind::Workspace`): the whole screen, over the desktop,
//! which it hides. It is what the shell's Agentic Mode shows (`proto::shell`):
//! the conversation with the agent and what the agent does. Unlike the
//! desktop it takes the keyboard, when it is pressed and whenever no
//! application's window has it, so that the user can write to the agent
//! from anywhere. The shell says which part of it is its stage
//! (`set_stage`): while a workspace is on the screen, the stage is where
//! applications' windows open, and what they fill when maximised or
//! snapped, as the screen between the panels is otherwise. The shell hears
//! its keys there (Super, Super+Space, Super+A, the volume keys) as its
//! taskbar hears them on the desktop.
//!
//! **Media.** A window whose client plays media (music, a video) says so
//! (`set_media`: playing or paused, from the moment it has something to
//! play), and the media keys (Play/Pause, Play, Pause, Stop, Next,
//! Previous) are then its own, whichever window has the focus, as Linux's
//! desktops and Windows give them to the player rather than to the window
//! in front: they go to the window that began playing last, of those
//! playing; else to the focused window, if it is a player; else to the
//! window that played last (`WindowEvent::MediaKey`). A player hears them
//! while it is minimised, headless, or behind the lock. With no player,
//! they are keys like any other, the focused window's (but for the lock
//! screen's, which hears nothing of them).
//!
//! Who a client is decides what it may do: the desktop, the workspace,
//! panels and notifications, managing other windows, mirrors and hearing
//! the shell's keys are the shell's (the system service `shell`), listing the windows
//! the shell's and the agent's, headless tokens the agent's, the clipboard
//! the focused window's process's (it goes as the session ends, which the
//! lock service says).
//!
//! **The lock.** While the screen is locked, the window system draws only
//! the lock screen's windows (the system service `lock`'s), and only they
//! hear the keyboard (but for the media keys, which are the player's, as
//! above) and the pointer; its own shortcuts do nothing. It
//! locks at once when asked (by the shell, the agent or the lock service,
//! or with Super+L), and only the lock service unlocks it. A window
//! system started with the lock screen installed starts locked, after a
//! crash too: it is for the lock service to unlock it, at once if no
//! password is set. Until a lock screen has drawn itself, the window
//! system draws its own backdrop, so nothing is shown that the lock hides.
//!
//! **The idle lock.** The window system also locks the screen once no
//! input has come for the time the lock service sets (`set_idle_timeout`;
//! never until it does), unless a window keeps the screen awake: one whose
//! client asks it to (`keep_awake`, while a video plays, say) and that can
//! be seen. Being full screen is not enough, so that a film paused and left
//! full screen does not keep an unattended computer unlocked. The agent
//! alone may say that the user is there (`user_active`), which counts as
//! input: it does while the user talks with it in a conversation they asked
//! for, and never for what it overhears while it listens for its name, so
//! that talk near an unattended computer does not keep it unlocked.
//!
//! **The screensaver.** Once no input has come for the time the
//! screensaver service sets (`set_saver_timeout`; never until it does),
//! unless a window keeps the screen awake, the window system shows the
//! screensaver: the service's windows (`WindowKind::Saver`), faded in over
//! everything, the lock screen too. They take neither the focus nor input:
//! the window system keeps both where they were, and the first key, click,
//! turn of the wheel or movement of the pointer ends the screensaver, which
//! fades out, and goes no further (but for the media keys, which are the
//! player's and leave it on). The time counts as the idle lock's does, and
//! not before a whole timeout since the screensaver last ended. The service
//! may start it at once (`start_saver`, a preview, which the pointer moving
//! does not end in its first second) and end it (`stop_saver`), and hears
//! whether it is on (`watch_saver`); the agent saying that the user is
//! there ends it too. While it is on and has faded in, the windows behind
//! it are neither drawn nor told that their frames were shown, as behind
//! the lock.

use alloc::string::String;
use alloc::vec::Vec;
use ipc::{enumeration, message, protocol, union};
use runtime::object::{Channel, Event, Vmo};

message! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct Rect {
        pub x: i32,
        pub y: i32,
        pub w: u32,
        pub h: u32,
    }
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }
}

enumeration! {
    /// What kind of surface a window is (determines layering and decoration).
    ///
    /// Normal, desktop, workspace and screensaver windows are opaque: the
    /// compositor copies their pixels and ignores alpha, and does not draw
    /// what they cover. The other kinds are blended (premultiplied alpha),
    /// so they may be translucent or have rounded corners.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum WindowKind {
        /// An ordinary application window with a title bar.
        Normal = 1,
        /// An undecorated window (splash screens, games in borderless mode).
        Borderless = 2,
        /// The desktop background (shell only), below everything.
        Desktop = 3,
        /// A panel such as the taskbar (shell only), above normal windows.
        Panel = 4,
        /// A popup or menu, above everything. An application opens one only
        /// while one of its windows has the focus, for that window, and no
        /// larger than half the screen; it takes the focus, and as soon as
        /// the focus goes elsewhere the compositor hides it and asks its
        /// client to close it (`CloseRequested`).
        Popup = 5,
        /// A notification bubble (shell only), above windows, no focus.
        Notification = 6,
        /// The lock screen (the lock service only): the whole screen, above
        /// everything. While the screen is locked only lock screens are
        /// drawn, and only they hear the keyboard and the pointer.
        Lock = 7,
        /// The screensaver (the screensaver service only): the whole screen,
        /// above everything, the lock screen too, while the screensaver is
        /// on. Its pixels are opaque: the window system fades it in and out.
        /// It takes neither the focus nor input.
        Saver = 8,
        /// The workspace (shell only): the whole screen, above the desktop
        /// and below every application's window. It takes the keyboard when
        /// it is pressed and whenever no application's window has it, and
        /// has a stage where applications' windows go (see the module's
        /// documentation).
        Workspace = 9,
    }
}

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum WindowState {
        Normal = 1,
        Maximized = 2,
        Minimized = 3,
        Fullscreen = 4,
    }
}

enumeration! {
    /// What a window's client plays (see [`display::Client::set_media`]).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum MediaState {
        /// Something it can play, paused or stopped.
        Paused = 1,
        Playing = 2,
    }
}

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Cursor {
        Arrow = 1,
        Text = 2,
        Hand = 3,
        Move = 4,
        ResizeHorizontal = 5,
        ResizeVertical = 6,
        ResizeDiagonal = 7,
        ResizeAntiDiagonal = 8,
        Busy = 9,
        Crosshair = 10,
        Hidden = 11,
    }
}

/// The longest text the clipboard holds (bytes), so that the answer that
/// carries it fits in a message.
pub const CLIPBOARD_MAX: usize = abi::CHANNEL_MAX_BYTES - 64;

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum DisplayError {
        NoSuchWindow = 1,
        BadBuffer = 2,
        Denied = 3,
        NoMemory = 4,
        Invalid = 5,
        /// No such subsurface of the caller's.
        NoSuchSubsurface = 6,
    }
}

/// The most subsurfaces one frame of a window places.
pub const PLACEMENTS_MAX: usize = 8;
/// The most rectangles one frame of a window draws over its subsurfaces
/// (its overlays).
pub const OVERLAYS_MAX: usize = 32;
/// The most rectangles of damage a frame (of a window or a subsurface)
/// lists: more are refused (`Invalid`), as one rectangle around them says
/// as much for less.
pub const DAMAGE_MAX: usize = 64;

message! {
    /// Where a frame of a window shows one of its subsurfaces (or one of
    /// its mirrors, see `display::create_mirror`).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Placement {
        pub subsurface: u32,
        /// Where, in the window's client area (its pixels): the subsurface's
        /// buffer is shown from this rectangle's top-left corner on, cut to
        /// the rectangle.
        pub rect: Rect,
        /// What shows of the rectangle where the subsurface's buffer does
        /// not reach (none presented yet, or a smaller one): `0xRRGGBB`.
        pub background: u32,
    }
}

message! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct WindowSpec {
        pub title: String,
        pub kind: WindowKind,
        /// Client-area size: at most the screen's (a popup's half of it);
        /// the first `Configure` says the size the window has.
        pub width: u32,
        pub height: u32,
        /// Requested position (`i32::MIN` = let the compositor choose);
        /// at most 2^20 from the origin.
        pub x: i32,
        pub y: i32,
        pub min_width: u32,
        pub min_height: u32,
        pub resizable: bool,
        /// Application id (matches the `.app` manifest; used for the taskbar).
        pub app_id: String,
    }
}

impl WindowSpec {
    pub fn new(title: &str, width: u32, height: u32) -> WindowSpec {
        WindowSpec {
            title: title.into(),
            kind: WindowKind::Normal,
            width,
            height,
            x: i32::MIN,
            y: i32::MIN,
            min_width: 160,
            min_height: 100,
            resizable: true,
            app_id: String::new(),
        }
    }
}

message! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ScreenInfo {
        pub width: u32,
        pub height: u32,
        /// Area not covered by panels (where windows are maximised).
        pub work_area: Rect,
    }
}

message! {
    /// A window as seen by the shell's taskbar (titles and application ids
    /// at most 256 bytes, cut at a character boundary).
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct WindowInfo {
        pub id: u32,
        pub title: String,
        pub app_id: String,
        pub state: WindowState,
        pub focused: bool,
        pub kind: WindowKind,
        /// The window is headless (see the module's documentation): its
        /// application works in the background for the agent, and the
        /// screen does not show it.
        pub headless: bool,
        /// Its client's process.
        pub process: u64,
        /// Its client area's size (pixels): the shape of what a mirror of
        /// it shows.
        pub width: u32,
        pub height: u32,
    }
}

/// Arrangements for [`display::Client::arrange_window`].
pub mod arrangement {
    pub const MAXIMIZE: u32 = 1;
    /// Back to the normal size and place (from maximised or snapped).
    pub const RESTORE: u32 = 2;
    pub const SNAP_LEFT: u32 = 3;
    pub const SNAP_RIGHT: u32 = 4;
}

/// Keyboard modifier bits in [`WindowEvent::Key`].
pub mod modifiers {
    pub const SHIFT: u32 = 1;
    pub const CTRL: u32 = 2;
    pub const ALT: u32 = 4;
    pub const SUPER: u32 = 8;
    pub const CAPS_LOCK: u32 = 16;
}

union! {
    /// Events delivered on a window's event channel.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum WindowEvent {
        /// The window should become `width` x `height` (attach new buffers),
        /// in `state`: sent as it is created, and at most once a frame as
        /// it changes (`Minimized` when it goes to the taskbar, its size
        /// unchanged).
        1 => Configure { width: u32, height: u32, state: WindowState },
        /// The user asked to close the window.
        2 => CloseRequested {},
        3 => Focus { focused: bool },
        /// Where the pointer is in the client area (window-relative
        /// pixels): sent as it moves there, as the window comes under it,
        /// and at most once a frame when the client area moved or changed
        /// size under it (after the new size's `Configure`).
        4 => PointerMove { x: i32, y: i32 },
        /// `clicks` counts rapid successive presses (2 = double click).
        5 => PointerButton { x: i32, y: i32, button: u8, pressed: bool, clicks: u8 },
        /// The pointer left the client area: for another window, or for
        /// this one's own title bar or edges. The window that a held button
        /// was pressed in has the pointer wherever it goes, and hears this
        /// at the release.
        6 => PointerLeave {},
        /// The wheel turned, the pointer being where the last `PointerMove`
        /// says.
        7 => Scroll { dx: i32, dy: i32 },
        /// A key event. `text` is the character produced (empty if none).
        8 => Key { code: u16, pressed: bool, repeat: bool, modifiers: u32, text: String },
        /// Buffer `shown` is now on screen: draw the next frame into another
        /// buffer and present it. The frame it is in reaches the screen at
        /// `seen_ns` (monotonic ns: the vertical blank it is flipped at,
        /// where a display driver flips and keeps time; when it was composed
        /// otherwise), and frames follow each other every `period_ns`, so a
        /// frame presented next is seen at `seen_ns + period_ns` at the
        /// earliest. A window that cannot be seen (minimised) hears it once
        /// it can be again, or when it is asked to close.
        9 => FrameDone { shown: u8, seen_ns: u64, period_ns: u64 },
        /// (Shell) the set of windows or their states changed.
        10 => WindowsChanged {},
        /// (Shell) the user pressed the Start/Super key.
        11 => StartMenuKey {},
        /// (Shell) the user pressed Super+Space: the agent.
        12 => AgentKey {},
        /// (Shell, to its desktop) the startup sequence dissolves into the
        /// desktop from the frame about to be shown: it appears.
        13 => Appearing {},
        /// (Shell) the user pressed a volume key, `code` (evdev's
        /// `proto::input::keys::MUTE`, `VOLUMEDOWN` or `VOLUMEUP`), or
        /// holds Volume Down or Up (`repeat`), with `modifiers` down: the
        /// sound's, whichever window has the focus, which hears nothing of
        /// it. While the screen is locked, the lock screen hears the
        /// volume keys as it hears every key.
        14 => VolumeKey { code: u16, repeat: bool, modifiers: u32 },
        /// A media key, `code` (evdev's `proto::input::keys::PLAYPAUSE`,
        /// `PLAYCD`, `PAUSECD`, `STOPCD`, `NEXTSONG` or `PREVIOUSSONG`:
        /// `proto::input::MediaKey::of`), for the media the window's client
        /// plays ([`display::Client::set_media`]), whichever window has the
        /// focus: pressed, which neither a release nor a repeat follows.
        15 => MediaKey { code: u16 },
        /// (Shell) the user pressed Super+A: the other of the shell's two
        /// modes (`proto::shell::Mode`).
        16 => ModeKey {},
        /// (Shell) whether another program's window lies over what the
        /// window guards ([`display::Client::guard`]), or any part of it:
        /// sent as that changes, before what is pressed there after it.
        17 => Covered { covered: bool },
    }
}

/// Ordinal of window events on the event channel.
pub const EVENT: u32 = 1;

union! {
    /// Events on a subsurface's event channel (see
    /// [`display::Client::create_subsurface`]).
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum SubsurfaceEvent {
        /// The buffer presented last of `subsurface` is on the screen: the
        /// next may be presented. As [`WindowEvent::FrameDone`]: it is seen
        /// at `seen_ns`, frames following every `period_ns`; a subsurface
        /// that cannot be seen (not placed, or its window minimised) hears
        /// it once it can be again.
        1 => FrameDone { subsurface: u32, seen_ns: u64, period_ns: u64 },
        /// `buffer` of `subsurface`, which [`display::Client::present_subsurface`]
        /// replaced while the GPU might still read it, is read no more: it
        /// may be drawn into again. Whether or not the subsurface can be
        /// seen; not if the buffer was detached meanwhile.
        2 => Released { subsurface: u32, buffer: u32 },
    }
}

/// Ordinal of [`SubsurfaceEvent`]s on a subsurface's event channel.
pub const SUBSURFACE_EVENT: u32 = 1;

union! {
    /// Notices on a channel given to [`display::Client::watch_lock`].
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum LockNotice {
        /// The screen is locked, or not: the first notice says how it is
        /// as the channel is taken, each one after that a change.
        1 => Changed { locked: bool },
    }
}

/// Event ordinal of [`LockNotice`]s on a lock watch channel.
pub const LOCK_NOTICE: u32 = 1;

union! {
    /// Notices on a channel given to [`display::Client::watch_saver`].
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum SaverNotice {
        /// The screensaver is on, or not: the first notice says how it is
        /// as the channel is taken, each one after that a change. It is on
        /// from the moment it starts (before its windows have faded in)
        /// until input or the service ends it (as they start to fade out).
        1 => Changed { on: bool },
    }
}

/// Event ordinal of [`SaverNotice`]s on a screensaver watch channel.
pub const SAVER_NOTICE: u32 = 1;

protocol! {
    /// The window system.
    pub mod display = "display" {
        /// Creates a window; returns its id and its event channel. `Denied`
        /// for the shell's kinds asked by another client, and for an
        /// application's popup while none of its windows has the focus;
        /// `NoMemory` past a process's 64 windows. A process that runs
        /// headless (`run_headless`) makes headless windows, which take no
        /// focus as they come.
        1 => fn create_window(spec: WindowSpec) -> Result<(u32, Channel), DisplayError>;
        /// Attaches `count` (at most 3) buffers of `width` x `height`
        /// pixels (at most the screen's), laid out back to back in
        /// `buffers`, each row `stride` pixels from the next (at most 64
        /// more than `width`). They are shown from the next `present` on:
        /// until then the buffers attached before are. A process attaches
        /// a few screens' worth at most (`NoMemory`).
        2 => fn attach_buffers(id: u32, buffers: Vmo, width: u32, height: u32, stride: u32, count: u8) -> Result<(), DisplayError>;
        /// Shows buffer `index` (of the buffers attached last); `damage`
        /// lists the changed rectangles (empty = everything), at most
        /// [`DAMAGE_MAX`]. From this frame on the window shows its
        /// subsurfaces where `subsurfaces` places them (none: none, at most
        /// [`PLACEMENTS_MAX`], each once), and its buffer over them within
        /// `overlays` (at most [`OVERLAYS_MAX`]), blended; elsewhere within
        /// a subsurface's rectangle its buffer is not shown. `Invalid` for
        /// another window's subsurface, and for placements or overlays that
        /// overlap one another; one that is no more shows the placement's
        /// background.
        3 => fn present(id: u32, index: u8, damage: Vec<Rect>, subsurfaces: Vec<Placement>, overlays: Vec<Rect>) -> Result<(), DisplayError>;
        4 => fn set_title(id: u32, title: String) -> Result<(), DisplayError>;
        5 => fn set_state(id: u32, state: WindowState) -> Result<(), DisplayError>;
        6 => fn destroy_window(id: u32) -> Result<(), DisplayError>;
        7 => fn set_cursor(id: u32, cursor: Cursor) -> Result<(), DisplayError>;
        9 => fn screen_info() -> ScreenInfo;
        /// Puts text on the clipboard: for the process of the focused
        /// window, and the shell (`Denied` for others); at most
        /// [`CLIPBOARD_MAX`] bytes (`Invalid` for more).
        10 => fn set_clipboard(text: String) -> Result<(), DisplayError>;
        /// The clipboard's text: for the process of the focused window
        /// (`Denied` for others).
        11 => fn get_clipboard() -> Result<String, DisplayError>;
        /// Moves a window's frame to (`x`, `y`) (e.g. to place a popup,
        /// which stays on the screen); positions are at most 2^20 from the
        /// origin.
        12 => fn set_position(id: u32, x: i32, y: i32) -> Result<(), DisplayError>;
        /// (Shell and agent) the top-level windows, bottom to top: the
        /// topmost 100 at most, headless ones among them (said so). Other
        /// clients get none.
        20 => fn list_windows() -> Vec<WindowInfo>;
        /// Raises, restores and focuses a window; a headless one comes on
        /// the screen, with the other windows of its process, which runs
        /// headless no more. The shell may activate any window, other
        /// clients only their own.
        21 => fn activate_window(id: u32) -> Result<(), DisplayError>;
        /// (Shell) minimises a window; a headless one goes to the taskbar
        /// so, with the other windows of its process, which runs headless
        /// no more, without taking the focus.
        22 => fn minimize_window(id: u32) -> Result<(), DisplayError>;
        /// (Shell) closes a window as if its close button was pressed (its
        /// client's connection, if it did not answer the last request).
        23 => fn close_window(id: u32) -> Result<(), DisplayError>;
        /// Shell only: maximises, restores or snaps any window (see
        /// [`arrangement`]), bringing it to the front.
        24 => fn arrange_window(id: u32, arrangement: u32) -> Result<(), DisplayError>;
        /// (Shell) what comes with the desktop's first appearance is ready
        /// (the startup sound, or none): the startup sequence dissolves
        /// into the desktop once it has drawn itself and the splash has
        /// been seen long enough (telling it [`WindowEvent::Appearing`]).
        /// Without it, it waits a little, then dissolves all the same.
        25 => fn desktop_ready() -> Result<(), DisplayError>;
        /// Locks the screen at once (see the module's documentation): the
        /// shell, the agent and the lock service may (`Denied` for others).
        26 => fn lock() -> Result<(), DisplayError>;
        /// The lock service only: unlocks the screen (`Denied` for others).
        27 => fn unlock() -> Result<(), DisplayError>;
        /// Sends [`LockNotice`]s (ordinal [`LOCK_NOTICE`]) on `events`:
        /// whether the screen is locked, then every change, until it is
        /// closed. System services only (`Denied` for others); `NoMemory`
        /// past a few watchers.
        28 => fn watch_lock(events: Channel) -> Result<(), DisplayError>;
        /// The lock service only (`Denied` for others): locks the screen
        /// once no input has come for `seconds` (0: never), unless a window
        /// keeps it awake (`keep_awake`). The time counts from the last
        /// input, unlock or moment the screen stopped being kept awake. It
        /// holds until it is set again, and goes with the window system:
        /// the lock service sets it again as it reconnects.
        29 => fn set_idle_timeout(seconds: u32) -> Result<(), DisplayError>;
        /// While `awake`, window `id` keeps the screen from locking for
        /// want of input, as long as it can be seen: neither minimised nor
        /// hidden whole by a window above it. For an application while
        /// something plays (a video, a slideshow, a game), not merely while
        /// it is open. A client's own normal and borderless windows only
        /// (`NoSuchWindow` for another's, `Invalid` for other kinds).
        30 => fn keep_awake(id: u32, awake: bool) -> Result<(), DisplayError>;
        /// The agent only (`Denied` for others): the user is there, though
        /// no input came (they talk with it, hands-free), which counts as
        /// input for the idle lock. It does nothing while the screen is
        /// locked.
        31 => fn user_active() -> Result<(), DisplayError>;
        /// The agent only (`Denied` for others): a token for an application
        /// it starts in the background, which the launcher hands the
        /// application (`launcher::launch_headless`); the process that
        /// presents it (`run_headless`) runs headless (see the module's
        /// documentation). A token is good for one process, and lapses
        /// after a minute unused; `NoMemory` past a few unused at once.
        32 => fn headless_token() -> Result<Event, DisplayError>;
        /// The caller's process runs headless from now on: its windows are
        /// headless until one of them is activated or minimised (see the
        /// module's documentation). `token` is one of the agent's
        /// (`headless_token`), as the launcher handed it; the process
        /// presents it before it makes any window (`Invalid` once it has
        /// one). `Denied` for a token that is not one, was used or has
        /// lapsed: the process's windows are then ordinary ones.
        33 => fn run_headless(token: Event) -> Result<(), DisplayError>;
        /// Window `id`'s client plays media, playing or paused (`Some`: a
        /// music or video player once it has something to play), or none:
        /// the media keys are for the media that plays, or played last (see
        /// the module's documentation). A client's own normal and borderless
        /// windows only (`NoSuchWindow` for another's, `Invalid` for other
        /// kinds); it holds until the window goes.
        34 => fn set_media(id: u32, state: Option<MediaState>) -> Result<(), DisplayError>;
        /// The screensaver service only (`Denied` for others): the
        /// screensaver comes on once no input has come for `seconds` (0:
        /// never), unless a window keeps the screen awake (`keep_awake`).
        /// The time counts as the idle lock's does (from the last input,
        /// unlock or moment the screen stopped being kept awake), and not
        /// before `seconds` have passed since the screensaver last ended. It
        /// holds until it is set again, and goes with the window system and
        /// with the service's last connection: the service sets it again as
        /// it reconnects.
        35 => fn set_saver_timeout(seconds: u32) -> Result<(), DisplayError>;
        /// The screensaver service only (`Denied` for others): the
        /// screensaver comes on now (a preview), until input comes; the
        /// pointer moving does not end it in its first second, so that the
        /// hand that asked for it may leave the mouse.
        36 => fn start_saver() -> Result<(), DisplayError>;
        /// The screensaver service only (`Denied` for others): the
        /// screensaver ends now, fading out (as when it cannot be shown).
        37 => fn stop_saver() -> Result<(), DisplayError>;
        /// The screensaver service only (`Denied` for others): sends
        /// [`SaverNotice`]s (ordinal [`SAVER_NOTICE`]) on `events`: whether
        /// the screensaver is on, then every change, until it is closed.
        /// `NoMemory` past a few watchers.
        38 => fn watch_saver(events: Channel) -> Result<(), DisplayError>;
        /// Makes a subsurface for window `window` (see the module's
        /// documentation), a window of the caller's process, whichever of
        /// its connections made it (`NoSuchWindow` for another's): this
        /// connection attaches its buffers and presents them, the window's
        /// frames place it. Its events go on `events` ([`SubsurfaceEvent`],
        /// ordinal [`SUBSURFACE_EVENT`]), which may be the same channel for
        /// several. It goes with the window, with this connection, or when
        /// destroyed. `NoMemory` past a process's limit.
        40 => fn create_subsurface(window: u32, events: Channel) -> Result<u32, DisplayError>;
        /// Attaches a buffer to `subsurface`, named `buffer` (not 0, nor the
        /// name of another of its buffers: `Invalid`): `width` x `height`
        /// pixels (at most the screen's) from the start of `memory`, each row
        /// `stride` pixels from the next (at most 64 more than `width`),
        /// premultiplied `0xAARRGGBB`, shown opaque. The compositor reads it
        /// only while it is the one shown. `BadBuffer` if it does not fit in
        /// `memory`; `NoMemory` past a few buffers, or a process's limit.
        41 => fn attach_subsurface_buffer(subsurface: u32, buffer: u32, memory: Vmo, width: u32, height: u32, stride: u32) -> Result<(), DisplayError>;
        /// The caller has done with `buffer` of `subsurface` (its memory is
        /// going): it is shown still, if it is the one shown, until another
        /// is presented.
        42 => fn detach_subsurface_buffer(subsurface: u32, buffer: u32) -> Result<(), DisplayError>;
        /// Shows `buffer` of `subsurface` from the next frame on, `damage`
        /// (its pixels, at most [`DAMAGE_MAX`] rectangles; empty =
        /// everything) having changed since the buffer presented before.
        /// Returns the buffer shown before, which the compositor reads no
        /// more (none if it was this one, if none was, or if it was
        /// detached); none either if the GPU may still be reading it, which a
        /// [`SubsurfaceEvent::Released`] then gives back, once it is not
        /// (within a frame). A [`SubsurfaceEvent::FrameDone`] says when the
        /// buffer presented is on the screen.
        43 => fn present_subsurface(subsurface: u32, buffer: u32, damage: Vec<Rect>) -> Result<Option<u32>, DisplayError>;
        /// Destroys `subsurface` (or a mirror): the window shows its frames'
        /// backgrounds where it was placed, until they place it no more.
        44 => fn destroy_subsurface(subsurface: u32) -> Result<(), DisplayError>;
        /// The shell only (`Denied` for others): a mirror of window `source`
        /// (a normal or borderless window, headless or not) for the shell's
        /// window `window`, which places it in its frames as a subsurface
        /// (`present`; it is destroyed as one is, `destroy_subsurface`).
        /// Where it is placed, it shows `source`'s client area as its frames
        /// show it, its subsurfaces too, scaled to fit within the placement
        /// and centred, the placement's background around it; the
        /// background alone once `source` is gone. It is drawn again as
        /// `source` changes, a few times a second at most, and `source`'s
        /// frames are acknowledged as it is, if `source` is headless: what
        /// the application draws costs no more than what is seen of it. It
        /// counts towards the shell's subsurfaces (`NoMemory` past them).
        45 => fn create_mirror(window: u32, source: u32) -> Result<u32, DisplayError>;
        /// The lock service only (`Denied` for others), as the accounts
        /// service tells it: the session at the screen ended, and what it
        /// left with the window system goes with it (the clipboard), so
        /// that the next account's programs find none of it.
        46 => fn end_session() -> Result<(), DisplayError>;
        /// The shell only (`Denied` for others): `stage`, a part of the
        /// screen, is workspace `id`'s stage (`Invalid` for a window of
        /// another kind, and for a stage too small to hold a window or not
        /// on the screen). While the workspace is on the screen,
        /// applications' windows open in the stage, and fill it when
        /// maximised and its halves when snapped; those maximised, snapped
        /// or placed by the window system take their new places as it is
        /// set, and their old ones once the workspace goes. A workspace
        /// without a stage leaves windows the screen between the panels.
        47 => fn set_stage(id: u32, stage: Rect) -> Result<(), DisplayError>;
        /// The shell only (`Denied` for others): window `id` asks the user
        /// for consent in `area` of its client area (nowhere if it is
        /// empty), and hears whether another program's window lies over any
        /// of it ([`WindowEvent::Covered`]; it is taken not to until the
        /// window hears so). What the user presses there while one does,
        /// or just after, may be meant for that window, and may answer
        /// something other than what they read.
        48 => fn guard(id: u32, area: Rect) -> Result<(), DisplayError>;
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use ipc::{Decode, Decoder, Encode, Encoder};

    use super::*;

    fn roundtrip<T: Encode + Decode>(v: T) -> T {
        let mut e = Encoder::new();
        v.encode(&mut e);
        let mut d = Decoder::new(&e.bytes, Vec::new());
        let out = T::decode(&mut d).unwrap();
        d.finish().unwrap();
        out
    }

    #[test]
    fn the_workspace_says_what_it_is_on_the_wire() {
        assert_eq!(roundtrip(WindowKind::Workspace), WindowKind::Workspace);
        let mut spec = WindowSpec::new("Workspace", 1280, 800);
        spec.kind = WindowKind::Workspace;
        assert_eq!(roundtrip(spec.clone()), spec);
        assert_eq!(roundtrip(WindowEvent::ModeKey {}), WindowEvent::ModeKey {});
        assert_eq!(roundtrip(WindowEvent::Covered { covered: true }), WindowEvent::Covered { covered: true });
    }

    #[test]
    fn the_screensaver_says_what_it_is_on_the_wire() {
        for on in [false, true] {
            assert_eq!(roundtrip(SaverNotice::Changed { on }), SaverNotice::Changed { on });
        }
        assert_eq!(roundtrip(WindowKind::Saver), WindowKind::Saver);
        let mut spec = WindowSpec::new("Screensaver", 1280, 800);
        spec.kind = WindowKind::Saver;
        assert_eq!(roundtrip(spec.clone()), spec);
    }
}
