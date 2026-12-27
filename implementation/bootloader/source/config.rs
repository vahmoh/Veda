// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Parser for `\VEDA\BOOT.CFG`, a tiny `key=value` file:
//!
//! ```text
//! # comment
//! resolution=1280x800
//! menu=10
//! cmdline=log=debug
//! ```

use core::fmt;

use bootinfo::CMDLINE_MAX;

/// A short text, made without an allocator.
pub struct Text<const N: usize> {
    pub bytes: [u8; N],
    pub length: usize,
}

impl<const N: usize> Text<N> {
    pub fn new() -> Text<N> {
        Text { bytes: [0; N], length: 0 }
    }

    /// Makes it `text`; `false` if that is longer than it holds, and it
    /// is empty.
    pub fn set(&mut self, text: fmt::Arguments) -> bool {
        self.length = 0;
        let whole = fmt::write(self, text).is_ok();
        if !whole {
            self.length = 0;
        }
        whole
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.length]).unwrap_or("")
    }
}

impl<const N: usize> fmt::Write for Text<N> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let room = self.bytes.get_mut(self.length..self.length + text.len()).ok_or(fmt::Error)?;
        room.copy_from_slice(text.as_bytes());
        self.length += text.len();
        Ok(())
    }
}

pub struct Config {
    pub resolution: Option<(u32, u32)>,
    /// The boot menu's seconds without a key before the system starts by
    /// itself (`crate::menu`); `None`: no menu.
    pub menu: Option<u32>,
    pub cmdline: [u8; CMDLINE_MAX],
    pub cmdline_len: usize,
}

impl Default for Config {
    fn default() -> Self {
        Config { resolution: Some((1280, 800)), menu: None, cmdline: [0; CMDLINE_MAX], cmdline_len: 0 }
    }
}

fn parse_resolution(v: &str) -> Option<(u32, u32)> {
    let (w, h) = v.split_once(['x', 'X'])?;
    let (w, h) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    (w >= 640 && h >= 480).then_some((w, h))
}

impl Config {
    /// The kernel command line.
    pub fn cmdline(&self) -> &str {
        core::str::from_utf8(&self.cmdline[..self.cmdline_len]).unwrap_or("")
    }

    /// Adds `word` to the kernel command line; `false` if it has no room
    /// for it, and is as it was.
    pub fn add(&mut self, word: &str) -> bool {
        let gap = usize::from(self.cmdline_len > 0);
        let Some(room) = self.cmdline.get_mut(self.cmdline_len..self.cmdline_len + gap + word.len()) else {
            return false;
        };
        room[..gap].fill(b' ');
        room[gap..].copy_from_slice(word.as_bytes());
        self.cmdline_len += gap + word.len();
        true
    }

    pub fn parse(text: &str) -> Config {
        let mut cfg = Config::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            match key.trim() {
                "resolution" => cfg.resolution = parse_resolution(value),
                "menu" => cfg.menu = value.trim().parse().ok(),
                "cmdline" => {
                    let v = value.trim().as_bytes();
                    let n = v.len().min(CMDLINE_MAX);
                    cfg.cmdline[..n].copy_from_slice(&v[..n]);
                    cfg.cmdline_len = n;
                }
                _ => {}
            }
        }
        cfg
    }
}
