// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of the queues with a controller that ends its commands in the
//! order the test says ([`Controller`]).

use alloc::format;
use alloc::vec;

use proto::block::Memory;

use super::*;
use crate::tests::Ram;

/// Where the queues and the lists are in the memory.
const COMPLETIONS: usize = 4096;
const LISTS: usize = 8192;
const SECOND: u64 = 1_000_000_000;

/// A controller, as far as its queue goes.
struct Controller {
    memory: Ram,
    entries: u16,
    /// The next submission it reads, and the next completion it writes with
    /// its phase tag.
    head: u16,
    tail: u16,
    phase: u32,
    /// The commands it has.
    commands: Vec<Entry>,
}

impl Controller {
    fn new(entries: u16) -> (Controller, Queue<Ram>) {
        let memory = Ram::new(0x5000, LISTS + usize::from(entries) * LIST);
        let controller = Controller { memory, entries, head: 0, tail: 0, phase: 1, commands: Vec::new() };
        (controller, Queue::new(Ring::new(entries, 0, COMPLETIONS), LISTS))
    }

    /// Takes the commands it is told of.
    fn take(&mut self, queue: &mut Queue<Ram>) {
        if !queue.take_untold() {
            return;
        }
        while u32::from(self.head) != queue.ring().tail() {
            let at = usize::from(self.head) * SUBMISSION;
            let dwords = self.memory.bytes[at..at + SUBMISSION].as_chunks::<4>().0;
            self.commands.push(core::array::from_fn(|i| u32::from_le_bytes(dwords[i])));
            self.head = (self.head + 1) % self.entries;
        }
        assert!(self.commands.len() < usize::from(self.entries));
    }

    /// Writes a completion.
    fn complete(&mut self, id: u16, status: u16) {
        let dwords = [0, 0, 1 << 16, u32::from(id) | self.phase << 16 | u32::from(status) << 17];
        let bytes: Vec<u8> = dwords.iter().flat_map(|dword| dword.to_le_bytes()).collect();
        self.memory.write(COMPLETIONS + usize::from(self.tail) * COMPLETION, &bytes).unwrap();
        self.tail = (self.tail + 1) % self.entries;
        if self.tail == 0 {
            self.phase ^= 1;
        }
    }

    /// Ends the command at `index` of those it has: its identifier.
    fn end(&mut self, index: usize, status: u16) -> u16 {
        let id = (self.commands.remove(index)[0] >> 16) as u16;
        self.complete(id, status);
        id
    }

    /// Is reset, and starts with empty queues.
    fn reset(&mut self, queue: &mut Queue<Ram>) {
        self.commands.clear();
        (self.head, self.tail, self.phase) = (0, 0, 1);
        queue.clear(&mut self.memory).unwrap();
    }
}

fn read(memory: &Rc<Ram>, lba: u64) -> Command<Ram> {
    Command::Transfer(Transfer { write: false, lba, count: 32, memory: Rc::clone(memory), at: 0 })
}

/// Begins `command` for the first namespace, of blocks of 512 bytes, at
/// time 0.
fn begin(c: &mut Controller, queue: &mut Queue<Ram>, id: u64, command: Command<Ram>) -> bool {
    queue.begin(&mut c.memory, id, (1, 512), command, 0)
}

/// How commands ended, by what they were begun as.
fn results(queue: &mut Queue<Ram>) -> Vec<(u64, Result<(), Failure>)> {
    queue.ended().into_iter().map(|done| (done.id, done.result)).collect()
}

#[test]
fn commands_end_in_any_order_each_as_itself() {
    let (mut c, mut queue) = Controller::new(8);
    let memory = Rc::new(Ram::new(0x10_0000, 1 << 20));
    for i in 0..4 {
        assert!(begin(&mut c, &mut queue, 100 + i, read(&memory, i)));
    }
    c.take(&mut queue);
    // Each has its own identifier, its own list and its own blocks.
    for (i, entry) in c.commands.iter().enumerate() {
        assert_eq!((entry[10] as usize, entry[8] as usize), (i, 0x5000 + LISTS + i * LIST));
        let list = entry[8] as usize - 0x5000;
        assert_eq!(c.memory.bytes[list..list + 8], 0x10_1000u64.to_le_bytes());
        assert!(c.commands[..i].iter().all(|other| other[0] != entry[0]));
    }
    assert!(!queue.take_untold());
    assert!(!queue.reap(&c.memory));
    assert_eq!(results(&mut queue), []);
    c.end(2, 0);
    c.end(0, 0x2 << 8 | 0x81);
    assert!(queue.reap(&c.memory));
    assert_eq!(results(&mut queue), [(102, Ok(())), (100, Err(Failure::Status(0x281)))]);
    assert_eq!(queue.ring().head(), 2);
    assert_eq!(format!("{}", Failure::Status(0x281)), "status type 2, code 0x81");
    // The memory is let go as each ends.
    assert_eq!(Rc::strong_count(&memory), 3);
    c.end(1, 0);
    c.end(0, 0);
    assert!(queue.reap(&c.memory));
    assert_eq!(results(&mut queue), [(103, Ok(())), (101, Ok(()))]);
    assert_eq!((Rc::strong_count(&memory), queue.is_under_way()), (1, false));
}

#[test]
fn a_queue_goes_round_and_is_never_overfull() {
    for entries in [2, 3, 32, 64] {
        let (mut c, mut queue) = Controller::new(entries);
        let memory = Rc::new(Ram::new(0x10_0000, 1 << 20));
        let (mut begun, mut ended) = (0, 0);
        // Many times round, with as many under way as there can be.
        while ended < 1000 {
            while queue.has_room() {
                assert!(begin(&mut c, &mut queue, begun, read(&memory, begun)));
                begun += 1;
            }
            assert!(!begin(&mut c, &mut queue, begun, Command::Flush));
            c.take(&mut queue);
            assert_eq!(c.commands.len(), usize::from(entries) - 1);
            for _ in 0..c.commands.len().div_ceil(2) {
                c.end(0, 0);
            }
            assert!(queue.reap(&c.memory));
            for (id, result) in results(&mut queue) {
                assert_eq!((id, result), (ended, Ok(())));
                ended += 1;
            }
        }
    }
    // More entries than a queue uses are not used.
    let (mut c, mut queue) = Controller::new(100);
    let begun = (0..100).filter(|&i| begin(&mut c, &mut queue, i, Command::Flush)).count();
    assert_eq!(begun, usize::from(MOST_ENTRIES) - 1);
}

#[test]
fn an_identifier_is_not_soon_used_again() {
    let (mut c, mut queue) = Controller::new(4);
    let mut last = Vec::new();
    for i in 0..2000u64 {
        assert!(begin(&mut c, &mut queue, i, Command::Flush));
        c.take(&mut queue);
        let id = c.end(0, 0);
        assert!(queue.reap(&c.memory));
        assert_eq!(results(&mut queue), [(i, Ok(()))]);
        // The one the specification keeps for something else.
        assert_ne!(id, 0xFFFF);
        assert!(!last.contains(&id));
        last.push(id);
        if last.len() == 1000 {
            last.remove(0);
        }
    }
}

#[test]
fn a_completion_of_nothing_under_way_ends_nothing() {
    let (mut c, mut queue) = Controller::new(8);
    assert!(begin(&mut c, &mut queue, 1, Command::Flush));
    c.take(&mut queue);
    let id = c.end(0, 0);
    // A second one for the same command, before the first was read and
    // after another command has its slot; and of slots there are none of.
    c.complete(id, 0);
    assert!(queue.reap(&c.memory));
    assert_eq!(results(&mut queue), [(1, Ok(()))]);
    assert!(begin(&mut c, &mut queue, 2, Command::Flush));
    c.take(&mut queue);
    for id in [id, 7, 63, 0xFFFF] {
        c.complete(id, 0);
    }
    assert!(queue.reap(&c.memory));
    assert_eq!((results(&mut queue), queue.is_under_way()), (vec![], true));
    c.end(0, 0);
    assert!(queue.reap(&c.memory));
    assert_eq!(results(&mut queue), [(2, Ok(()))]);
}

#[test]
fn a_controller_that_writes_nonsense_ends_nothing_twice() {
    let (mut c, mut queue) = Controller::new(8);
    assert!(begin(&mut c, &mut queue, 1, Command::Flush));
    c.take(&mut queue);
    // Every completion looks new, for as long as anyone looks.
    let id = (c.commands[0][0] >> 16) as u16;
    c.memory.bytes[COMPLETIONS..COMPLETIONS + 8 * COMPLETION]
        .as_chunks_mut::<4>()
        .0
        .fill((u32::from(id) | 1 << 16).to_le_bytes());
    assert!(queue.reap(&c.memory));
    assert_eq!(results(&mut queue), [(1, Ok(()))]);
}

#[test]
fn a_command_no_controller_can_have_is_not_begun() {
    let (mut c, mut queue) = Controller::new(8);
    let memory = Rc::new(Ram::new(0x10_0000, 4096));
    assert!(!begin(&mut c, &mut queue, 1, read(&memory, 0)));
    assert!(!queue.is_under_way() && !queue.take_untold());
    assert_eq!((Rc::strong_count(&memory), results(&mut queue)), (1, vec![]));
}

#[test]
fn a_reset_fails_what_waited_too_long_and_gives_the_rest_again() {
    let (mut c, mut queue) = Controller::new(8);
    let memory = Rc::new(Ram::new(0x10_0000, 1 << 20));
    let at = |c: &mut Controller, queue: &mut Queue<Ram>, id, command, now| {
        assert!(queue.begin(&mut c.memory, id, (1, 512), command, now));
    };
    at(&mut c, &mut queue, 1, read(&memory, 1), 0);
    at(&mut c, &mut queue, 2, read(&memory, 2), 10 * SECOND);
    at(&mut c, &mut queue, 3, Command::Flush, 10 * SECOND);
    at(&mut c, &mut queue, 4, read(&memory, 4), 20 * SECOND);
    at(&mut c, &mut queue, 5, Command::Discard { lba: 5, count: 1 }, 20 * SECOND);
    c.take(&mut queue);
    let old: Vec<u32> = c.commands.iter().map(|entry| entry[0] >> 16).collect();
    assert!(!queue.is_overdue(TIMEOUT_NS - 1));
    assert!(queue.is_overdue(TIMEOUT_NS));
    // One ends as it is reset, and has ended.
    c.end(1, 0);
    assert!(queue.reap(&c.memory));
    c.reset(&mut queue);
    // What was found then counts, not how long the reset took.
    assert_eq!(queue.again(&mut c.memory, TIMEOUT_NS, 100 * SECOND), 2);
    let unanswered = Err(Failure::Unanswered);
    assert_eq!(results(&mut queue), [(2, Ok(())), (1, unanswered), (3, unanswered)]);
    c.take(&mut queue);
    let blocks: Vec<(u32, u32)> = c.commands.iter().map(|entry| (entry[0] & 0xFF, entry[10])).collect();
    assert_eq!(blocks, [(2, 4), (9, 0)]);
    // With other identifiers than they had, and as long as they had at
    // first.
    assert!(c.commands.iter().all(|entry| !old.contains(&(entry[0] >> 16))));
    assert!(!queue.is_overdue(100 * SECOND + TIMEOUT_NS - 1));
    assert!(queue.is_overdue(100 * SECOND + TIMEOUT_NS));
    c.end(0, 0);
    assert!(queue.reap(&c.memory));
    assert_eq!(results(&mut queue), [(4, Ok(()))]);
    // A second reset is one too many for what was given again, and not for
    // what is new.
    at(&mut c, &mut queue, 6, read(&memory, 6), 101 * SECOND);
    c.reset(&mut queue);
    assert_eq!(queue.again(&mut c.memory, 102 * SECOND, 102 * SECOND), 1);
    assert_eq!(results(&mut queue), [(5, unanswered)]);
    c.take(&mut queue);
    c.end(0, 0);
    assert!(queue.reap(&c.memory));
    assert_eq!((results(&mut queue), queue.is_under_way()), (vec![(6, Ok(()))], false));
    assert_eq!(Rc::strong_count(&memory), 1);
}

#[test]
fn a_controller_given_up_keeps_the_memory_of_what_it_had() {
    let (mut c, mut queue) = Controller::new(8);
    let (kept, free) = (Rc::new(Ram::new(0x10_0000, 1 << 20)), Rc::new(Ram::new(0x90_0000, 1 << 20)));
    assert!(begin(&mut c, &mut queue, 1, read(&free, 1)));
    assert!(begin(&mut c, &mut queue, 2, read(&kept, 2)));
    assert!(begin(&mut c, &mut queue, 3, Command::Flush));
    c.take(&mut queue);
    c.end(0, 0);
    assert!(queue.reap(&c.memory));
    queue.give_up();
    let unanswered = Err(Failure::Unanswered);
    assert_eq!(results(&mut queue), [(1, Ok(())), (2, unanswered), (3, unanswered)]);
    assert!(!queue.is_under_way());
    // It may still write there, so nobody gets that memory again.
    assert_eq!((Rc::strong_count(&free), Rc::strong_count(&kept)), (1, 2));
}

#[test]
fn whatever_a_controller_does_each_command_ends_once() {
    for seed in 1..=20 {
        // xorshift64: the same numbers each time.
        let mut state: u64 = seed;
        let mut random = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % n
        };
        let (mut c, mut queue) = Controller::new(2 + random(63) as u16);
        let memory = Rc::new(Ram::new(0x10_0000, 1 << 20));
        let (mut now, mut begun, mut old) = (0, 0, Vec::new());
        let mut open: Vec<u64> = Vec::new();
        for _ in 0..5000 {
            now += random(SECOND / 10);
            match random(100) {
                0..45 => {
                    let command = match random(8) {
                        0 => Command::Flush,
                        1 => Command::Discard { lba: begun, count: 1 },
                        _ => read(&memory, begun),
                    };
                    let room = queue.has_room();
                    assert_eq!(room, queue.begin(&mut c.memory, begun, (1, 512), command, now));
                    if room {
                        open.push(begun);
                        begun += 1;
                    }
                }
                45..90 if !c.commands.is_empty() => {
                    let index = random(c.commands.len() as u64) as usize;
                    old.push(c.end(index, if random(10) == 0 { 2 } else { 0 }));
                    assert!(queue.reap(&c.memory));
                }
                90..95 if !old.is_empty() => {
                    c.complete(old[random(old.len() as u64) as usize], 0);
                    assert!(queue.reap(&c.memory));
                }
                95 => {
                    c.reset(&mut queue);
                    let again = queue.again(&mut c.memory, now, now);
                    c.take(&mut queue);
                    assert_eq!(c.commands.len(), again);
                }
                _ => c.take(&mut queue),
            }
            for (id, _) in results(&mut queue) {
                let at = open.iter().position(|&open| open == id).expect("ended twice");
                open.remove(at);
            }
            assert_eq!(queue.is_under_way(), !open.is_empty());
        }
        assert!(begun > 1000, "{begun}");
        queue.give_up();
        assert_eq!(results(&mut queue).len(), open.len());
    }
}
