// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The interface's text in the world's scripts: a page's title in a tab,
//! a menu's entries, what a dialog says. The interface's fonts are Latin,
//! Greek and Cyrillic; the rest are Noto's, which the system has for pages
//! (`/system/fonts/noto`), each read the first time text needs it, and
//! what is written from right to left is drawn in the order it is read
//! ([`browser::scripts`]).

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use browser::scripts::{self, FONTS};
use gfx::{Scripts, Text};
use ui::SharedText;

/// Where Noto's fonts are.
const NOTO: &str = "/system/fonts/noto";

/// The fonts of [`FONTS`] looked for already, a bit each: in the
/// interface's text now, or not there to read.
static TRIED: AtomicU32 = AtomicU32::new(0);

/// How many fonts the interface has of its own, which the window system
/// has too.
static OWN: AtomicUsize = AtomicUsize::new(0);

/// Has the interface's text, every window's of the browser, take the
/// world's scripts.
pub fn start() {
    let (text, _) = SharedText::process();
    text.with(|text| {
        OWN.store(text.font_count(), Ordering::Relaxed);
        text.set_scripts(Scripts { fonts: add, shown: scripts::visual });
    });
}

/// Whether one of the first `fonts` fonts of `text` has `c`.
fn has(text: &Text, fonts: usize, c: char) -> bool {
    (0..fonts.min(text.font_count())).any(|at| text.font(at).is_some_and(|font| font.has_glyph(c)))
}

/// Adds the fonts `line` needs that the interface does not have yet.
fn add(text: &mut Text, line: &str) {
    for c in line.chars().filter(|c| !c.is_ascii()) {
        let Some(at) = scripts::font_for(c) else { continue };
        if TRIED.load(Ordering::Relaxed) & (1 << at) != 0 || has(text, usize::MAX, c) {
            continue;
        }
        TRIED.fetch_or(1 << at, Ordering::Relaxed);
        let font = FONTS[at];
        let path = format!("{NOTO}/{}", font.file);
        // The font is the interface's for the rest of the program.
        let added = std::fs::read(&path).ok().and_then(|data| text.add_font_of(data.leak(), font.index));
        if added.is_none() {
            eprintln!("browser: {path} is not a font the interface can draw with");
        }
    }
}

/// Whether the window system can show `text`, a window's title: its fonts
/// are the interface's own, with none of Noto's.
pub fn plain(text: &str) -> bool {
    if text.is_ascii() {
        return true;
    }
    let (shared, _) = SharedText::process();
    let own = OWN.load(Ordering::Relaxed);
    shared.with(|fonts| text.chars().all(|c| c.is_ascii() || has(fonts, own, c)))
}
