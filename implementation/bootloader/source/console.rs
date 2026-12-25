// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The firmware's text console and keyboard, where the loader asks
//! something: which system to start ([`crate::menu`]), and the password of
//! an encrypted home ([`crate::unlock`]).
//!
//! Every PC has them, and they take no font or driver of the loader's. A
//! serial console that the firmware has is a part of them. The loader sets
//! its own mode and clears the screen afterwards (`blank`), whatever was
//! left there.

use core::fmt::{self, Write as _};

use crate::Firmware;
use crate::uefi::{InputKey, SimpleTextInput, SimpleTextOutput, TEXT_GREY, is_error};

/// How many times a second the keyboard is looked at.
pub const POLLS_PER_SECOND: u64 = 50;

/// The console, with a field of the loader's in the middle of it.
pub struct Console<'a> {
    fw: &'a Firmware,
    input: *mut SimpleTextInput,
    output: *mut SimpleTextOutput,
    left: usize,
    top: usize,
}

impl<'a> Console<'a> {
    /// Clears the console, for a field of `width` columns and `height`
    /// lines; `None` if the firmware has none.
    pub fn open(fw: &'a Firmware, width: usize, height: usize) -> Option<Console<'a>> {
        let (input, output) = (fw.st.con_in, fw.st.con_out);
        if input.is_null() || output.is_null() {
            return None;
        }
        let (columns, rows) = size(output);
        let (left, top) = (columns.saturating_sub(width) / 2, rows.saturating_sub(height) / 2);
        // SAFETY: the firmware's console.
        unsafe {
            ((*output).set_attribute)(output, TEXT_GREY);
            ((*output).clear_screen)(output);
            ((*output).enable_cursor)(output, false);
        }
        let console = Console { fw, input, output, left, top };
        // A key still on its way, from the firmware's own menus, is no
        // answer to what is asked now.
        console.forget_keys();
        Some(console)
    }

    /// Prints `text` on line `line` of the field from `column` on, in the
    /// colours `attribute`.
    pub fn put(&mut self, column: usize, line: usize, attribute: usize, text: fmt::Arguments) {
        // SAFETY: the firmware's console, valid while boot services are.
        unsafe {
            ((*self.output).set_attribute)(self.output, attribute);
            ((*self.output).set_cursor_position)(self.output, self.left + column, self.top + line);
        }
        let _ = self.write_fmt(text);
    }

    /// Shows the cursor in column `column` of line `line`, where something
    /// is typed.
    pub fn show_cursor(&mut self, column: usize, line: usize) {
        // SAFETY: the firmware's console.
        unsafe {
            ((*self.output).set_cursor_position)(self.output, self.left + column, self.top + line);
            ((*self.output).enable_cursor)(self.output, true);
        }
    }

    /// The next key pressed, if there is one.
    pub fn key(&self) -> Option<InputKey> {
        let mut key = InputKey::default();
        // SAFETY: the firmware's console, and room for its key.
        let s = unsafe { ((*self.input).read_key_stroke)(self.input, &mut key) };
        (!is_error(s)).then_some(key)
    }

    /// Waits until the keyboard is looked at again.
    pub fn pause(&self) {
        // SAFETY: stalling is always safe during boot services.
        unsafe { (self.fw.bs.stall)(1_000_000 / POLLS_PER_SECOND as usize) };
    }

    /// Drops the keys that were pressed and not read yet.
    pub fn forget_keys(&self) {
        // SAFETY: the firmware's console.
        unsafe { ((*self.input).reset)(self.input, false) };
    }
}

/// The console is left as it was, for the messages of a start that fails.
impl Drop for Console<'_> {
    fn drop(&mut self) {
        // SAFETY: the firmware's console.
        unsafe {
            ((*self.output).enable_cursor)(self.output, false);
            ((*self.output).set_attribute)(self.output, TEXT_GREY);
            ((*self.output).clear_screen)(self.output);
        }
    }
}

impl fmt::Write for Console<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.fw.print(s);
        Ok(())
    }
}

/// The size of the console `output`: its columns and rows.
fn size(output: *mut SimpleTextOutput) -> (usize, usize) {
    let (mut columns, mut rows) = (0, 0);
    // SAFETY: the firmware's console, and its current mode.
    let s = unsafe { ((*output).query_mode)(output, (*(*output).mode).mode as usize, &mut columns, &mut rows) };
    // What the specification has every console offer.
    if is_error(s) { (80, 25) } else { (columns, rows) }
}
