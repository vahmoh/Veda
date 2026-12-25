// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The boot menu: what to do with a Veda that is not installed (`menu=`
//! in `BOOT.CFG` asks for it, as the live system's does), and which system
//! to start where an installed Veda starts first (`crate::installed`).
//!
//! It comes before the loader does anything to the screen, on the firmware's
//! text console and keyboard ([`crate::console`]).
//!
//! The first entry starts by itself once the seconds given have passed
//! without a key: a machine nobody is at, or whose keyboard the firmware
//! does not read, starts all the same.

use crate::Firmware;
use crate::console::{Console, POLLS_PER_SECOND};
use crate::uefi::{CARRIAGE_RETURN, SCAN_DOWN, SCAN_UP, TEXT_GREY, TEXT_INVERSE, TEXT_WHITE};

/// What the menu of a Veda that is not installed offers. Trying Veda goes
/// on to start the system, which is live as `BOOT.CFG`'s command line
/// says; installing it starts the same system with the installer. Where a
/// Veda is installed on the computer's disks, a third entry starts that.
/// The first entry is the one that starts by itself.
pub const INSTALL: usize = 1;
pub const DISK: usize = 2;
pub const LIVE: [&str; 3] = ["Try without installing", "Install Veda", "Start the Veda on this computer"];

/// The menu's width on the console, and the most bytes of an entry's
/// text.
const WIDTH: usize = 40;
pub const MOST_ENTRY: usize = WIDTH - 2;
/// Where the entries start in the menu; a line below them comes the hint,
/// then the countdown.
const FIRST_ENTRY: usize = 2;

/// Shows `entries`, `selected` highlighted.
fn show_entries(console: &mut Console, entries: &[&str], selected: usize) {
    for (i, entry) in entries.iter().enumerate() {
        let colours = if i == selected { TEXT_INVERSE } else { TEXT_GREY };
        console.put(0, FIRST_ENTRY + i, colours, format_args!(" {entry:<width$}", width = WIDTH - 1));
    }
}

/// Shows the menu `title` of `entries` until one is chosen, which it
/// returns: the first by itself after `seconds` if no key is pressed; for
/// as long as it takes once one is.
pub fn show(fw: &Firmware, title: &str, entries: &[&str], seconds: u32) -> usize {
    let Some(&first) = entries.first() else { return 0 };
    let (hint, countdown_line) = (FIRST_ENTRY + entries.len() + 1, FIRST_ENTRY + entries.len() + 2);
    let Some(mut console) = Console::open(fw, WIDTH, countdown_line + 1) else {
        crate::log!("menu: the firmware has no console: {} starts", first);
        return 0;
    };
    console.put(1, 0, TEXT_WHITE, format_args!("{title}"));
    console.put(1, hint, TEXT_GREY, format_args!("Up and Down to choose, Enter to start"));
    let mut selected = 0;
    show_entries(&mut console, entries, selected);
    crate::log!("menu: {} starts in {} s unless a key is pressed", first, seconds);

    // The polls until the first entry starts by itself, as long as no key
    // has been pressed.
    let mut countdown = Some(seconds as u64 * POLLS_PER_SECOND);
    loop {
        if countdown == Some(0) {
            crate::log!("menu: no key pressed: {} starts", first);
            break;
        }
        if let Some(polls) = countdown
            && polls.is_multiple_of(POLLS_PER_SECOND)
        {
            console.put(1, countdown_line, TEXT_GREY, format_args!("Starting in {} s ", polls / POLLS_PER_SECOND));
        }
        let Some(key) = console.key() else {
            countdown = countdown.map(|polls| polls - 1);
            console.pause();
            continue;
        };
        if countdown.take().is_some() {
            console.put(0, countdown_line, TEXT_GREY, format_args!("{:width$}", "", width = WIDTH));
        }
        let moved = match key.scan_code {
            SCAN_UP => selected.saturating_sub(1),
            SCAN_DOWN => (selected + 1).min(entries.len() - 1),
            _ => selected,
        };
        if moved != selected {
            selected = moved;
            show_entries(&mut console, entries, selected);
            crate::log!("menu: {} selected", entries[selected]);
        } else if key.unicode_char == CARRIAGE_RETURN {
            crate::log!("menu: {} chosen", entries[selected]);
            break;
        }
    }
    selected
}
