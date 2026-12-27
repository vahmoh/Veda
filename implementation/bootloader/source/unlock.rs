// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The files of an installed Veda whose person had them encrypted: asks for
//! the password, before anything of the system runs, and hands on the key
//! that it opens.
//!
//! The partition with the files is the one the kernel command line names
//! (`bootloader::home`). It holds the key, locked with the password, in its
//! first and its last block (`encryption::Locks`). Any other partition, and
//! one that cannot be read, is left to the system, which says what it found.
//!
//! The password and the key are wiped here once they are not needed any
//! more. What the firmware keeps of the keys that were pressed is its own;
//! the kernel wipes the memory that it is in.

use core::fmt;
use core::ptr;

use bootloader::password::{Pressed, Typed};
use encryption::password::MOST;
use encryption::{BLOCK, Key, Locks, Refused};
use zeroize::Zeroize;

use crate::console::Console;
use crate::uefi::{BLOCK_IO_PROTOCOL, BlockIo, Handle, TEXT_GREY, TEXT_WHITE, is_error};
use crate::{Buffer, Firmware, PAGE, Result, log};

/// The most disks and partitions that are looked through for the one with
/// the files.
const MOST_DISKS: usize = 512;

/// The width of what is asked, and its lines. The marks of the longest
/// password take two.
const WIDTH: usize = 64;
const TITLE: usize = 0;
const PASSWORD: usize = 2;
const MARKS: usize = 4;
const ANSWER: usize = 7;
const ESCAPE: usize = 9;
const LINES: usize = 11;
const _: () = assert!(MARKS + MOST / WIDTH < ANSWER);

const ENCRYPTED: &str = "Your files are encrypted";
/// What is said wherever Veda starts without the files.
const IN_MEMORY: &str = "What you save is then in memory, and gone when Veda ends.";

impl Firmware {
    /// The partition `partition` of a disk that the firmware reads.
    fn partition(&self, partition: &bootorder::Guid) -> Option<*mut BlockIo> {
        let look = || {
            let mut handles: [Handle; MOST_DISKS] = [ptr::null_mut(); MOST_DISKS];
            let count = self.handles(&BLOCK_IO_PROTOCOL, &mut handles);
            let is_it = |&&handle: &&Handle| {
                self.device_path(handle).and_then(bootorder::path::partition).as_ref() == Some(partition)
            };
            self.protocol(*handles[..count].iter().find(is_it)?, &BLOCK_IO_PROTOCOL).ok()
        };
        // It may be on another disk than the system, which the firmware
        // has not looked at yet.
        look().or_else(|| {
            self.connect_disks();
            look()
        })
    }
}

/// The first of a partition's blocks, as a home counts them, or the last.
fn read(fw: &Firmware, disk: *mut BlockIo, is_last: bool) -> Option<Buffer> {
    // SAFETY: the firmware's protocol of a disk, and what it says of it.
    let media = unsafe { (*disk).media.as_ref() }?;
    let size = u64::from(media.block_size);
    if size == 0 || !(BLOCK as u64).is_multiple_of(size) || media.io_align > PAGE as u32 {
        return None;
    }
    let each = BLOCK as u64 / size;
    let blocks = media.last_block.checked_add(1)? / each;
    let at = if is_last { blocks.checked_sub(1)? * each } else { 0 };
    let buffer = Buffer::new(fw, BLOCK).ok()?;
    // SAFETY: a buffer of whole pages, for `BLOCK` bytes of the disk.
    let status = unsafe { ((*disk).read_blocks)(disk, media.media_id, at, BLOCK, buffer.ptr()) };
    (!is_error(status)).then_some(buffer)
}

/// The key to the files of the system that `cmdline` starts, if they are
/// encrypted and the person types the password. Without it Veda starts all
/// the same.
pub fn home_key(fw: &Firmware, cmdline: &str) -> Option<Key> {
    let disk = fw.partition(&bootloader::home(cmdline)?)?;
    let (first, last) = (read(fw, disk, false), read(fw, disk, true));
    let locks = Locks::read(first.as_ref().map(Buffer::whole), last.as_ref().map(Buffer::whole))?;
    let Some(console) = Console::open(fw, WIDTH, LINES) else {
        log!("home: encrypted, and the firmware has no console to ask for the password");
        return None;
    };
    fw.has_asked.set(true);
    let key = Prompt { console, typed: Typed::new() }.ask(&locks);
    log!("home: {}", if key.is_some() { "opened with its password" } else { "not opened: Veda starts without it" });
    key
}

struct Prompt<'a> {
    console: Console<'a>,
    typed: Typed,
}

impl Prompt<'_> {
    /// Asks until the password is right, or the person goes on without.
    fn ask(&mut self, locks: &Locks) -> Option<Key> {
        if locks.are_newer() {
            return self.give_up("They need a newer version of Veda than this one.");
        }
        log!("home: encrypted: waiting for its password");
        self.say(TITLE, TEXT_WHITE, format_args!("{ENCRYPTED}"));
        self.say(PASSWORD, TEXT_GREY, format_args!("Type your password, then press Enter."));
        self.say(ESCAPE, TEXT_GREY, format_args!("Press Esc to start Veda without your files."));
        self.say(ESCAPE + 1, TEXT_GREY, format_args!("{IN_MEMORY}"));
        self.console.show_cursor(0, MARKS);
        loop {
            let Some(mut key) = self.console.key() else {
                self.console.pause();
                continue;
            };
            let before = self.typed.length();
            let pressed = self.typed.press(key.scan_code, key.unicode_char);
            key.unicode_char.zeroize();
            match pressed {
                Pressed::Nothing => {}
                Pressed::Changed => self.show_change(before),
                Pressed::Escape => return None,
                Pressed::Entered => {
                    self.say(ANSWER, TEXT_WHITE, format_args!("Opening your files..."));
                    let opened = locks.open(self.typed.text());
                    self.typed.clear();
                    match opened {
                        Ok(key) => return Some(key),
                        Err(Refused::WrongPassword) => {
                            // The log may be on this console too: not in
                            // the middle of the field.
                            self.console.put(0, LINES, TEXT_GREY, format_args!(""));
                            log!("home: that was not the password");
                            (MARKS..ANSWER).for_each(|line| self.say(line, TEXT_GREY, format_args!("")));
                            let again = "That is not the password. Check Caps Lock, and type it again.";
                            self.say(ANSWER, TEXT_WHITE, format_args!("{again}"));
                            self.console.show_cursor(0, MARKS);
                        }
                        Err(Refused::Newer) => {
                            return self.give_up("They need a newer version of Veda than this one.");
                        }
                        Err(Refused::NoMemory) => {
                            return self.give_up("This computer has too little memory to open them.");
                        }
                    }
                }
            }
        }
    }

    /// Says why no password opens the files, and waits for Enter.
    fn give_up(&mut self, why: &str) -> Option<Key> {
        log!("home: encrypted: {}", why);
        (0..LINES).for_each(|line| self.say(line, TEXT_GREY, format_args!("")));
        self.say(TITLE, TEXT_WHITE, format_args!("{ENCRYPTED}"));
        self.say(PASSWORD, TEXT_WHITE, format_args!("{why}"));
        self.say(ESCAPE, TEXT_GREY, format_args!("Press Enter to start Veda without your files."));
        self.say(ESCAPE + 1, TEXT_GREY, format_args!("{IN_MEMORY}"));
        loop {
            match self.console.key().map(|key| (key.scan_code, key.unicode_char)) {
                None => self.console.pause(),
                Some((_, 0x0A | 0x0D)) | Some((0x17, _)) => return None,
                Some(_) => {}
            }
        }
    }

    /// Shows a mark for each character that was typed: `before` the last
    /// key there were that many.
    fn show_change(&mut self, before: usize) {
        let now = self.typed.length();
        let (changed, mark) = if now > before { (before, '*') } else { (now, ' ') };
        self.console.put(changed % WIDTH, MARKS + changed / WIDTH, TEXT_WHITE, format_args!("{mark}"));
        self.console.show_cursor(now % WIDTH, MARKS + now / WIDTH);
    }

    /// Writes `text` on a line, in place of what was there.
    fn say(&mut self, line: usize, colours: usize, text: fmt::Arguments) {
        self.console.put(0, line, colours, format_args!("{:WIDTH$}", ""));
        self.console.put(0, line, colours, text);
    }
}

/// The key in a page of its own, where the kernel takes it from. It is
/// wiped if Veda does not start after all: whoever starts the kernel never
/// drops it.
pub struct Handed(u64);

impl Handed {
    pub fn new(fw: &Firmware, key: &Key) -> Result<Handed> {
        let page = Handed(fw.alloc_zeroed(PAGE, Some(bootinfo::MemoryKind::BootData))?);
        // SAFETY: a page of the loader's own, just allocated.
        unsafe { ptr::copy_nonoverlapping(key.bytes().as_ptr(), page.0 as *mut u8, key.bytes().len()) };
        Ok(page)
    }

    /// Where it is.
    pub fn place(&self) -> bootinfo::PhysRegion {
        bootinfo::PhysRegion { base: self.0, size: encryption::KEY as u64 }
    }
}

impl Drop for Handed {
    fn drop(&mut self) {
        // SAFETY: the page that `new` allocated, which nothing else uses.
        unsafe { core::slice::from_raw_parts_mut(self.0 as *mut u8, encryption::KEY) }.zeroize();
    }
}
