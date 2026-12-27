// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The commands the driver gives a controller, as its queues have them, and
//! how large the controller says they may be (NVM Express Base
//! Specification 2.0, NVM Command Set Specification 1.0).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use abi::PAGE_SIZE;
use proto::block::{Command, Limits, MAX_BUFFERED, Transfer};

use crate::Dma;

/// A command, as a submission queue has it: sixteen dwords.
pub type Entry = [u32; 16];

/// Opcodes of the NVM command set.
const FLUSH: u8 = 0x00;
const WRITE: u8 = 0x01;
const READ: u8 = 0x02;
const DATASET_MANAGEMENT: u8 = 0x09;
/// Dataset Management's attribute that says its ranges hold nothing any
/// more (dword 11).
const DEALLOCATE: u32 = 1 << 2;

/// The memory every command has for what its entry has no room for: the
/// addresses of a transfer's pages after the first, or a discard's range.
pub const LIST: usize = 256;
const _: () = assert!((MAX_BUFFERED as usize / PAGE_SIZE - 1) * size_of::<u64>() <= LIST);

/// The most bytes one discard is for. A controller may name no limit. This
/// one lets each end well before its deadline, and others have their turn
/// between them.
const MOST_DISCARDED: u64 = 8 << 30;

/// The entry of command `opcode` for `namespace`, with its data pointers
/// and its dwords 10 to 15. Its identifier is put in when it is given to
/// the controller.
pub fn entry(opcode: u8, namespace: u32, pointers: [u64; 2], dwords: [u32; 6]) -> Entry {
    let mut entry = [0; 16];
    entry[0] = opcode.into();
    entry[1] = namespace;
    for (i, pointer) in pointers.into_iter().enumerate() {
        entry[6 + 2 * i] = pointer as u32;
        entry[7 + 2 * i] = (pointer >> 32) as u32;
    }
    entry[10..].copy_from_slice(&dwords);
    entry
}

/// `command` for `namespace`, of blocks of `block_size` bytes: its entry,
/// and what goes with it in the memory it has at address `list`. `None` for
/// a transfer that is not whole inside its memory, or that one command
/// cannot have: the controller would go by its addresses all the same.
pub fn encode<M: Dma>(command: &Command<M>, namespace: u32, block_size: usize, list: u64) -> Option<(Entry, Vec<u8>)> {
    match command {
        Command::Flush => Some((entry(FLUSH, namespace, [0, 0], [0; 6]), Vec::new())),
        Command::Discard { lba, count } => {
            // One range: its attributes (none), its length and its start.
            let mut range = Vec::from(0u32.to_le_bytes());
            range.extend(count.to_le_bytes());
            range.extend(lba.to_le_bytes());
            Some((entry(DATASET_MANAGEMENT, namespace, [list, 0], [0, DEALLOCATE, 0, 0, 0, 0]), range))
        }
        Command::Transfer(Transfer { write, lba, count, memory, at }) => {
            let bytes = (*count as usize).checked_mul(block_size)?;
            let end = at.checked_add(bytes).filter(|&end| end <= memory.size())?;
            if bytes == 0 || bytes > MAX_BUFFERED as usize || !at.is_multiple_of(PAGE_SIZE) {
                return None;
            }
            // The first page; the second, or where the others are listed.
            let mut pages = (*at..end).step_by(PAGE_SIZE).map(|at| memory.address() + at as u64);
            let first = pages.next()?;
            let others: Vec<u64> = pages.collect();
            let (second, listed) = match others[..] {
                [] => (0, Vec::new()),
                [second] => (second, Vec::new()),
                _ => (list, others.iter().flat_map(|page| page.to_le_bytes()).collect()),
            };
            let opcode = if *write { WRITE } else { READ };
            let dwords = [*lba as u32, (*lba >> 32) as u32, count - 1, 0, 0, 0];
            Some((entry(opcode, namespace, [first, second], dwords), listed))
        }
    }
}

/// Whether `entry` is a flush.
pub fn is_flush(entry: &Entry) -> bool {
    entry[0] as u8 == FLUSH
}

/// What `entry`, one of [`encode`]'s, does, for the log.
pub fn describe(entry: &Entry) -> String {
    let what = match entry[0] as u8 {
        FLUSH => return String::from("flush"),
        DATASET_MANAGEMENT => return String::from("discard"),
        WRITE => "write",
        _ => "read",
    };
    let lba = u64::from(entry[10]) | u64::from(entry[11]) << 32;
    format!("{what} of {} blocks at {lba}", (entry[12] & 0xFFFF) + 1)
}

/// What one command may be for, in blocks of `block_size` bytes, by what
/// the controller says of itself: `controller` is its IDENTIFY structure,
/// `nvm` the one of its NVM command set, if it has that.
pub fn limits(controller: &[u8], nvm: Option<&[u8]>, block_size: u32) -> Limits {
    let number = |structure: &[u8], at: usize, len: usize| {
        let bytes = structure.get(at..at + len).unwrap_or_default();
        bytes.iter().rev().fold(0u64, |number, &byte| number << 8 | u64::from(byte))
    };
    // MDTS: the largest transfer, in pages, as a power of two (0: any).
    let order = number(controller, 77, 1) as u32;
    let pages = if order == 0 { None } else { 1u32.checked_shl(order) };
    let transfer = pages.and_then(|pages| pages.checked_mul(PAGE_SIZE as u32)).unwrap_or(MAX_BUFFERED);
    // ONCS: whether it has Dataset Management. DMRSL and DMSL: the most
    // blocks of one of its ranges, and of all in a command (0: any).
    let discard = if number(controller, 520, 2) & 1 << 2 == 0 {
        0
    } else {
        let said = |at, len| nvm.map(|nvm| number(nvm, at, len)).filter(|&most| most != 0).unwrap_or(u64::MAX);
        let most = said(4, 4).min(said(8, 8)).min(MOST_DISCARDED / u64::from(block_size)).min(u32::MAX.into()) as u32;
        // In whole pages, where that leaves any: what a disk frees of its
        // flash is no smaller.
        let page = PAGE_SIZE as u32 / block_size;
        if most < page { most } else { most - most % page }
    };
    Limits { transfer: transfer.min(MAX_BUFFERED), discard }
}

#[cfg(test)]
#[path = "../../../../verification/unit/drivers/nvme/command/tests.rs"]
mod tests;
