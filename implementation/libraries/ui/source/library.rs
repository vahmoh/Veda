// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `ui` — the Veda GUI toolkit.
//!
//! * [`window`]: client-side windows on top of the display protocol.
//! * [`app`]: the event loop ([`run`]) driving an [`App`], which gets the
//!   media keys for what it plays ([`App::media`], [`App::media_key`]).
//! * [`fonts`]: the interface's fonts and the text context the windows of
//!   a process share ([`SharedText`]).
//! * [`agent`]: offering an application's abilities to the voice agent.
//! * [`media`]: widgets for media players (seek bar, play button).
//! * [`Ui`]: the immediate-mode context passed to `App::update` each frame,
//!   with widgets ([`widgets`], [`text_input`], [`menu`]), icons
//!   ([`Icon`]) and the dark [`Theme`].
//! * [`subsurface`]: the place of a subsurface in a window's frames
//!   ([`Ui::subsurface`]), a picture of its own that reaches the screen
//!   without the window's frames, only what is drawn over it costing them.
//! * [`guard`]: asking the user to allow something, where no other program
//!   can have them answer ([`Ui::guard`]).
//! * [`status`]: the network and sound glyphs of the taskbar's tray.
//!
//! ```ignore
//! struct Hello { clicks: u32 }
//! impl ui::App for Hello {
//!     fn update(&mut self, ui: &mut ui::Ui) {
//!         let r = ui.rect().centered(160, 40);
//!         if ui.primary_button(r, "Click me") { self.clicks += 1; }
//!     }
//! }
//! ```

#![no_std]

extern crate alloc;

pub mod agent;
pub mod app;
pub mod file_dialog;
pub mod fonts;
pub mod guard;
pub mod icons;
pub mod media;
pub mod menu;
pub mod status;
pub mod subsurface;
pub mod text_input;
pub mod theme;
pub mod ui;
pub mod widgets;
pub mod window;

pub use app::{App, Host, run};
pub use file_dialog::{FileDialog, FileDialogMode, FileDialogResult};
pub use fonts::{SharedText, load_fonts};
pub use gfx::{Align, Canvas, Color, Rect};
pub use icons::{Icon, draw_logo};
pub use menu::{Menu, MenuItem};
pub use proto::display::{Cursor, MediaState, WindowKind, WindowSpec, WindowState};
pub use proto::input::MediaKey;
pub use text_input::TextInputResponse;
pub use theme::{Font, Theme};
pub use ui::{Context, Id, Input, Response, Ui, UiState};
pub use widgets::{ButtonKind, ListResponse, RowState};
pub use window::FrameTiming;
