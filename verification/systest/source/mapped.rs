// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Files as memory (`file::pages`): what who maps a file sees of it, as it
//! is written into, cut, given other contents, or loses its name. What
//! POSIX programs see of all this, `verification/c/posix.c` and
//! `verification/linux/checks.c` check.

use alloc::vec::Vec;

use abi::map_flags;
use ipc::Bytes;
use proto::fs::{FsError, file, open_flags};
use runtime::object::Vmo;
use runtime::vm::Mapping;

use crate::links::{Files, done, everywhere, refused};
use crate::{TestResult, check};

const PAGE: usize = abi::PAGE_SIZE;
const CHANGE: u32 = open_flags::READ | open_flags::WRITE | open_flags::CREATE;
/// More than the VFS reads of a file as one of its pages is touched, and
/// less than it makes the memory of any file.
const PART: usize = 256 << 10;

/// An open file, and memory that has its first bytes.
struct Mapped {
    file: file::Client,
    memory: Mapping,
}

impl Mapped {
    fn new(file: file::Client, len: usize) -> Result<Mapped, alloc::string::String> {
        let pages = done("a file's pages", file.pages(0, len as u64))?;
        let memory = Mapping::new(pages, len, map_flags::READ).map_err(|e| alloc::format!("map them: {e}"))?;
        Ok(Mapped { file, memory })
    }

    /// Bytes of the memory. No others are touched.
    fn bytes(&self, at: usize, count: usize) -> Vec<u8> {
        assert!(at + count <= self.memory.len());
        // SAFETY: bytes of the mapping, which is readable. The VFS may
        // change them, though not as it answers this program.
        (at..at + count).map(|i| unsafe { self.memory.as_ptr().add(i).read_volatile() }).collect()
    }

    /// Checks that the memory is what reads of the file give, and zeros past
    /// its end.
    fn is_the_file(&self, when: &str) -> TestResult {
        let mut at = 0;
        while at < self.memory.len() {
            let count = (self.memory.len() - at).min(32 << 10);
            let mut read = done("a read", self.file.read_at(at as u64, count as u32))?.0;
            read.resize(count, 0);
            let differs = self.bytes(at, count).iter().zip(&read).position(|(there, is)| there != is);
            if let Some(first) = differs {
                return Err(alloc::format!("{when}: the memory is not the file from byte {}", at + first));
            }
            at += count;
        }
        Ok(())
    }
}

/// Bytes that differ from page to page, and by their `seed`.
fn contents(seed: usize, len: usize) -> Vec<u8> {
    (0..len).map(|i| (seed + i % 251 + i / PAGE) as u8).collect()
}

fn write(file: &file::Client, at: usize, bytes: &[u8]) -> TestResult {
    let mut at = at as u64;
    for piece in bytes.chunks(32 << 10) {
        let written = done("a write", file.write_at(at, Bytes(piece.to_vec())))?;
        check(written as usize == piece.len(), "a write was cut short")?;
        at += piece.len() as u64;
    }
    Ok(())
}

/// Gives the file at `name` these contents, whole.
fn put(t: &Files, name: &str, bytes: &[u8]) -> TestResult {
    let vmo = Vmo::create(bytes.len().max(1)).map_err(|e| alloc::format!("{e}"))?;
    vmo.write(0, bytes).map_err(|e| alloc::format!("{e}"))?;
    done(name, t.fs.write_file(t.at(name), vmo, bytes.len() as u64))
}

pub fn test_files_as_memory() -> TestResult {
    everywhere(what_is_written)?;
    everywhere(where_it_ends)?;
    everywhere(other_contents)?;
    everywhere(without_its_name)?;
    everywhere(what_cannot_be)
}

/// What is written into a file shows in its memory, in pages that were
/// touched before and in others.
fn what_is_written(t: &Files) -> TestResult {
    let file = done("a file", t.open("file", CHANGE))?;
    write(&file, 0, &contents(1, 2 * PART + 100))?;
    let m = Mapped::new(file, 2 * PART)?;
    // The first part is there now, and the other is not.
    check(m.bytes(0, PAGE) == contents(1, PAGE), "the contents as the file was mapped")?;
    write(&m.file, 5, b"in a page")?;
    write(&m.file, 2 * PAGE - 3, b"over the end of a page")?;
    write(&m.file, 4 * PAGE, &contents(7, PART))?;
    check(m.bytes(5, 9) == b"in a page", "a write into a page that was touched does not show")?;
    m.is_the_file("written into")?;

    // All of that is there now, and the file grows.
    let m = Mapped::new(done("the file again", t.open("file", CHANGE))?, 3 * PART)?;
    write(&m.file, 2 * PART + 90, b"over the end of the file")?;
    m.is_the_file("longer")?;
    write(&m.file, PART - 100, &contents(9, PART + 200))?;
    write(&m.file, 2 * PART + 5 * PAGE, b"past the end of the file")?;
    m.is_the_file("written into again")?;

    // Who maps more than the memory has gets other memory: what is written
    // shows in both.
    let more = Mapped::new(done("the file again", t.open("file", CHANGE))?, 16 * PART)?;
    check(more.bytes(0, PAGE) == m.bytes(0, PAGE), "more of the file is mapped")?;
    write(&m.file, 7, b"in both")?;
    write(&more.file, 15 * PART, b"far")?;
    m.is_the_file("mapped twice")?;
    more.is_the_file("mapped twice, more of it")
}

/// What is cut from a file is zeros in its memory, also once the file is
/// longer again.
fn where_it_ends(t: &Files) -> TestResult {
    let file = done("a file", t.open("file", CHANGE))?;
    write(&file, 0, &contents(1, 2 * PART + 100))?;
    let m = Mapped::new(file, 3 * PART)?;
    m.is_the_file("mapped")?;
    for len in [2 * PART + 50, PART + PAGE + 1, 3 * PAGE, 2 * PART, 10, 3 * PART] {
        done("a cut", m.file.truncate(len as u64))?;
        m.is_the_file("cut short, or made longer")?;
    }
    write(&m.file, 0, &contents(3, PART))?;
    let same = done("the file emptied as it is opened", t.open("file", CHANGE | open_flags::TRUNCATE))?;
    m.is_the_file("emptied as it was opened")?;
    write(&same, 100, b"by another")?;
    m.is_the_file("written into by another")
}

/// Who maps a file keeps what it had when it is given other contents,
/// whole, and all who open it have the others.
fn other_contents(t: &Files) -> TestResult {
    let sizes = [(2 * PART + 100, 10), (100, 5 * PART), (100, 200), (5 * PART, 4 * PART)];
    for (old, new) in sizes.map(|(old, new)| (contents(1, old), contents(5, new))) {
        put(t, "file", &old)?;
        let m = Mapped::new(done("the file", t.open("file", CHANGE))?, old.len())?;
        // (Some of a long one's pages are not there yet.)
        check(m.bytes(0, 100) == old[..100], "the contents as the file was mapped")?;
        put(t, "file", &new)?;
        check(m.bytes(0, old.len()) == old, "who maps a file does not keep the contents it had")?;
        let now = Mapped::new(done("the file", t.open("file", CHANGE))?, new.len())?;
        check(now.bytes(0, new.len()) == new, "who maps it later has others than it was given")?;
        write(&m.file, 3, b"new")?;
        now.is_the_file("written into by who had it open before")?;
        check(m.bytes(0, old.len()) == old, "what the file had was written into")?;
        // Once more, with memory of both.
        put(t, "file", b"last")?;
        check(m.bytes(0, old.len()) == old, "who maps a file does not keep the first contents")?;
        check(now.bytes(0, 6) == [&new[..3], b"new"].concat(), "who maps a file does not keep the second contents")?;
    }
    Ok(())
}

/// The memory is the file's as long as someone has it, whatever its name
/// leads to.
fn without_its_name(t: &Files) -> TestResult {
    for is_replaced in [false, true] {
        let text = contents(1, 2 * PART + 100);
        put(t, "file", &text)?;
        let m = Mapped::new(done("the file", t.open("file", CHANGE))?, 3 * PART)?;
        check(m.bytes(0, 100) == text[..100], "the contents as the file was mapped")?;
        if is_replaced {
            put(t, "other", b"other")?;
            done("a rename", t.fs.replace(t.at("other"), t.at("file")))?;
        } else {
            t.remove("file")?;
        }
        check(m.bytes(0, text.len()) == text, "who maps a file loses it with its name")?;
        write(&m.file, PART - 5, b"without a name")?;
        m.is_the_file("without its name")?;
        // The memory alone keeps it.
        let Mapped { file, memory } = m;
        drop(file);
        runtime::time::sleep(runtime::time::Duration::from_millis(50));
        // SAFETY: a byte of the mapping, which is readable.
        let there = unsafe { memory.as_ptr().add(PART - 5).read_volatile() };
        check(there == b'w', "the memory of a file that no one has open")?;
    }
    Ok(())
}

/// Pages that cannot be mapped are refused, for a reason that tells whether
/// a copy does.
fn what_cannot_be(t: &Files) -> TestResult {
    let file = done("a file", t.open("file", CHANGE))?;
    for (offset, len) in [(1, 10), (0, 0), (PAGE as u64, u64::MAX)] {
        refused("pages that cannot be", file.pages(offset, len), FsError::Invalid)?;
    }
    refused("more memory than there is", file.pages(0, 1 << 60), FsError::NoSpace)?;
    let (zero, _) = done("/dev/zero", t.fs.open_file("/dev/zero".into(), open_flags::READ))?;
    refused("the pages of a device", file::Client::new(zero).pages(0, 10), FsError::Invalid)
}
