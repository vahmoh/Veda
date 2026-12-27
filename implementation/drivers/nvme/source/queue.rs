// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The queue pairs the driver shares with its controller ([`Ring`]), and
//! what is under way in the one for reads and writes ([`Queue`]).
//!
//! A command has a slot from when it is begun until it has ended, and an
//! identifier that names the slot and changes each time the slot is used. A
//! completion that names no command under way, such as a second one for the
//! same command, is known by that and dropped.
//!
//! A controller that stops answering is reset, which drops every command it
//! has. Those that waited too long then fail, and the others are given to
//! it again, once ([`Queue::again`]). So each command ends once, whatever
//! the controller does. The memory a command reads or writes is held until
//! then, so that the controller never writes to memory that has gone to
//! someone else.

use alloc::rc::Rc;
use alloc::vec::Vec;

use abi::Error;
use proto::block::{Command, Transfer};

use crate::Dma;
use crate::command::{self, Entry, LIST};

/// The bytes of an entry of a submission queue and of a completion queue.
pub const SUBMISSION: usize = 64;
pub const COMPLETION: usize = 16;

/// The most entries [`Queue`] uses. As many commands as fit keep any disk
/// busy.
pub const MOST_ENTRIES: u16 = 1 << SLOT_BITS;

/// The bits of a command's identifier that name its slot. The others count
/// how often the slot was used.
const SLOT_BITS: u32 = 6;

/// How long a command may take.
const TIMEOUT_NS: u64 = 30_000_000_000;

/// A completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Completion {
    /// The identifier of the command that ended.
    pub id: u16,
    /// Its status, type and code: 0 if it succeeded.
    pub status: u16,
}

/// A queue pair in the driver's memory. The controller is told of new
/// entries by [`Ring::tail`], and of what was read of its completions by
/// [`Ring::head`], in registers that the program writes.
#[derive(Debug)]
pub struct Ring {
    /// Entries of each queue, and where they begin in the memory.
    entries: u16,
    submissions: usize,
    completions: usize,
    tail: u16,
    head: u16,
    /// What the phase tag of a completion that is new says. It changes each
    /// time round the queue.
    phase: bool,
}

impl Ring {
    pub fn new(entries: u16, submissions: usize, completions: usize) -> Ring {
        Ring { entries, submissions, completions, tail: 0, head: 0, phase: true }
    }

    pub fn entries(&self) -> u16 {
        self.entries
    }

    pub fn tail(&self) -> u32 {
        self.tail.into()
    }

    pub fn head(&self) -> u32 {
        self.head.into()
    }

    /// Empties both queues, for a controller that was reset and starts at
    /// their first entries again. No completion left there looks new.
    pub fn clear<Q: Dma>(&mut self, memory: &mut Q) -> Result<(), Error> {
        let entries = usize::from(self.entries);
        memory.write(self.submissions, &alloc::vec![0; entries * SUBMISSION])?;
        memory.write(self.completions, &alloc::vec![0; entries * COMPLETION])?;
        *self = Ring::new(self.entries, self.submissions, self.completions);
        Ok(())
    }

    /// Puts `entry` in the submission queue.
    pub fn push<Q: Dma>(&mut self, memory: &mut Q, entry: &Entry) -> Result<(), Error> {
        let bytes: Vec<u8> = entry.iter().flat_map(|dword| dword.to_le_bytes()).collect();
        memory.write(self.submissions + usize::from(self.tail) * SUBMISSION, &bytes)?;
        self.tail = (self.tail + 1) % self.entries;
        Ok(())
    }

    /// The next completion, if the controller has written one.
    pub fn pop<Q: Dma>(&mut self, memory: &Q) -> Option<Completion> {
        // The controller writes an entry whole before its phase tag, which
        // is beside the status in its last dword.
        let last = memory.read32(self.completions + usize::from(self.head) * COMPLETION + 12).ok()?;
        if (last & 1 << 16 != 0) != self.phase {
            return None;
        }
        // The data of the command is read after its phase tag.
        memory.observe();
        self.head = (self.head + 1) % self.entries;
        if self.head == 0 {
            self.phase = !self.phase;
        }
        Some(Completion { id: last as u16, status: (last >> 17) as u16 & 0x7FF })
    }
}

/// Why a command failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The controller's status: its type and code.
    Status(u16),
    /// The controller did not answer in time, or was reset before it did.
    Unanswered,
}

impl core::fmt::Display for Failure {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Failure::Status(status) => write!(f, "status type {}, code {:#04x}", status >> 8, status & 0xFF),
            Failure::Unanswered => f.write_str("no answer"),
        }
    }
}

/// How a command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    /// What it was begun as (see [`Queue::begin`]).
    pub id: u64,
    pub entry: Entry,
    pub result: Result<(), Failure>,
}

/// A command the controller has.
struct UnderWay<M> {
    id: u64,
    entry: Entry,
    /// The memory it reads or writes, which nobody else gets until it ended.
    memory: Option<Rc<M>>,
    deadline: u64,
    /// It was given to the controller a second time, after a reset.
    again: bool,
}

struct Slot<M> {
    /// The identifier of its last command.
    identifier: u16,
    under_way: Option<UnderWay<M>>,
}

/// The queue pair for reads and writes, and the commands under way in it.
pub struct Queue<M> {
    ring: Ring,
    /// Where in the memory the slots have [`LIST`] bytes each.
    lists: usize,
    slots: Vec<Slot<M>>,
    ended: Vec<Ended>,
    /// The controller was not told yet of the last entries.
    untold: bool,
}

impl<M: Dma> Queue<M> {
    /// Commands in `ring`, of at most [`MOST_ENTRIES`] entries.
    pub fn new(ring: Ring, lists: usize) -> Queue<M> {
        // One less than there are entries: a queue with all of them used
        // would look empty.
        let slots = (1..ring.entries.min(MOST_ENTRIES)).map(|i| Slot { identifier: i - 1, under_way: None }).collect();
        Queue { ring, lists, slots, ended: Vec::new(), untold: false }
    }

    pub fn ring(&self) -> &Ring {
        &self.ring
    }

    /// Whether another command can be begun.
    pub fn has_room(&self) -> bool {
        self.slots.iter().any(|slot| slot.under_way.is_none())
    }

    pub fn is_under_way(&self) -> bool {
        self.slots.iter().any(|slot| slot.under_way.is_some())
    }

    /// Begins `command` for `namespace`, of blocks of `block_size` bytes, at
    /// time `now`. How it ended is told by `id`. The queue and its lists are
    /// in `memory`. False if it was not begun: there is no room, or no
    /// controller can have it ([`command::encode`]).
    pub fn begin<Q: Dma>(
        &mut self,
        memory: &mut Q,
        id: u64,
        (namespace, block_size): (u32, usize),
        command: Command<M>,
        now: u64,
    ) -> bool {
        let Some(slot) = self.slots.iter().position(|slot| slot.under_way.is_none()) else { return false };
        let list = self.lists + slot * LIST;
        let encoded = command::encode(&command, namespace, block_size, memory.address() + list as u64);
        let Some((entry, listed)) = encoded else { return false };
        if memory.write(list, &listed).is_err() {
            return false;
        }
        let held = match command {
            Command::Transfer(Transfer { memory, .. }) => Some(memory),
            Command::Flush | Command::Discard { .. } => None,
        };
        self.slots[slot].under_way = Some(UnderWay { id, entry, memory: held, deadline: 0, again: false });
        let begun = self.submit(memory, slot, now);
        if !begun {
            self.slots[slot].under_way = None;
        }
        begun
    }

    /// Puts the command of `slot` in the queue, under an identifier the
    /// slot did not have last. False if it is not there.
    fn submit<Q: Dma>(&mut self, memory: &mut Q, slot: usize, now: u64) -> bool {
        let Slot { identifier, under_way: Some(command) } = &mut self.slots[slot] else { return false };
        *identifier = identifier.wrapping_add(1 << SLOT_BITS);
        command.entry[0] = command.entry[0] & 0xFFFF | u32::from(*identifier) << 16;
        command.deadline = now.saturating_add(TIMEOUT_NS);
        let put = self.ring.push(memory, &command.entry).is_ok();
        self.untold |= put;
        put
    }

    /// Whether there are new entries since it was last asked, of which the
    /// controller is then to be told.
    pub fn take_untold(&mut self) -> bool {
        core::mem::take(&mut self.untold)
    }

    /// Takes the completions there are. Whether there were any, of which
    /// the controller is then to be told.
    pub fn reap<Q: Dma>(&mut self, memory: &Q) -> bool {
        let mut any = false;
        // No more than a controller can have written, whatever it does.
        for _ in 0..self.ring.entries {
            let Some(done) = self.ring.pop(memory) else { break };
            any = true;
            let slot = usize::from(done.id % MOST_ENTRIES);
            if self.slots.get(slot).is_some_and(|slot| slot.identifier == done.id) {
                self.end(slot, if done.status == 0 { Ok(()) } else { Err(Failure::Status(done.status)) });
            }
        }
        any
    }

    fn end(&mut self, slot: usize, result: Result<(), Failure>) {
        if let Some(UnderWay { id, entry, .. }) = self.slots[slot].under_way.take() {
            self.ended.push(Ended { id, entry, result });
        }
    }

    /// How commands ended since it was last asked.
    pub fn ended(&mut self) -> Vec<Ended> {
        core::mem::take(&mut self.ended)
    }

    /// Whether a command has waited too long at time `now`.
    pub fn is_overdue(&self, now: u64) -> bool {
        self.slots.iter().filter_map(|slot| slot.under_way.as_ref()).any(|command| command.deadline <= now)
    }

    /// Empties the queues, for a controller that was reset.
    pub fn clear<Q: Dma>(&mut self, memory: &mut Q) -> Result<(), Error> {
        self.ring.clear(memory)
    }

    /// Gives a controller that was reset for what was found at time `found`
    /// the commands again that it had, now that it is `now`: how many. Those
    /// that had waited too long fail, as do those it had a second time
    /// already. A flush fails too: what its disk had in its cache may be
    /// gone.
    pub fn again<Q: Dma>(&mut self, memory: &mut Q, found: u64, now: u64) -> usize {
        for slot in 0..self.slots.len() {
            let Some(command) = &mut self.slots[slot].under_way else { continue };
            let lasts = !command.again && command.deadline > found && !command::is_flush(&command.entry);
            command.again = true;
            if !lasts || !self.submit(memory, slot, now) {
                self.end(slot, Err(Failure::Unanswered));
            }
        }
        self.slots.iter().filter(|slot| slot.under_way.is_some()).count()
    }

    /// Fails every command under way, for a controller that does not even
    /// reset. It may still read and write their memory, so that is never
    /// freed.
    pub fn give_up(&mut self) {
        for slot in 0..self.slots.len() {
            if let Some(command) = &mut self.slots[slot].under_way {
                core::mem::forget(command.memory.take());
                self.end(slot, Err(Failure::Unanswered));
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/drivers/nvme/queue/tests.rs"]
mod tests;
