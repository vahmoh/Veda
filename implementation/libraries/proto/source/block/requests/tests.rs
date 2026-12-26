// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of the requests' bookkeeping: messages as clients send them, and
//! disks that end their commands in the order the test says.

use alloc::vec;
use core::cell::RefMut;

use disks::memory::Memory as Image;
use ipc::{Decode, FLAG_REQUEST, Handle};

use super::super::tests::{Fake, Ram, Told, disk};
use super::*;

/// The protocol's methods.
const INFO: u32 = 1;
const READ: u32 = 2;
const WRITE: u32 = 3;
const FLUSH: u32 = 4;
const BUFFER: u32 = 5;
const READ_INTO: u32 = 6;
const WRITE_FROM: u32 = 7;
const DISCARD: u32 = 8;

const KIB: usize = 1024;
const LIMITS: Limits = Limits { transfer: 32 * KIB as u32, discard: 1000 };

type Done = Result<(), BlockError>;

/// Connections to fake disks, as [`super::super::serve`] has them, but for
/// their channels.
struct Rig {
    requests: Requests<Ram>,
    disks: Fake,
    /// The transaction id of the last request. Each has one of its own.
    sent: u32,
    /// The answers nobody has looked at, with their connections.
    answers: Vec<(u64, Message)>,
}

impl Rig {
    /// Disks as `images` are, and as many `areas` of the driver's memory for
    /// `read` and `write`.
    fn new(images: Vec<Image>, areas: usize) -> Rig {
        let mut disks = Fake::new(images);
        let areas = (0..areas).filter_map(|_| disks.memory(MAX_TRANSFER as usize)).collect();
        Rig { requests: Requests::new(areas), disks, sent: 0, answers: Vec::new() }
    }

    /// One disk of 2000 sectors of 512 bytes, and connection 1 to the 1000
    /// from sector 50 on.
    fn small() -> Rig {
        let mut rig = Rig::new(vec![Image::new(512, 2000)], 2);
        rig.connect(1, 0, 50, disk(1000, 512, false), LIMITS);
        rig
    }

    fn connect(&mut self, key: u64, disk: usize, first: u64, info: BlockInfo, limits: Limits) {
        self.requests.open(key, Target { disk, first, info, limits }, self.disks.resets);
    }

    /// Sends a request on connection `key`: its transaction id.
    fn send(&mut self, key: u64, method: u32, arguments: impl Encode) -> u32 {
        self.sent += 1;
        let mut e = Encoder::with_header(method, self.sent, FLAG_REQUEST);
        arguments.encode(&mut e);
        assert!(self.requests.takes_more(key));
        self.requests.take_in(key, Message { bytes: e.bytes, handles: e.handles }, &mut self.disks).unwrap();
        self.sent
    }

    /// Has the disks begin what they have room for, and takes the answers.
    fn turn(&mut self) {
        self.requests.begin(&mut self.disks);
        let answers = self.requests.answers();
        self.answers.extend(answers.into_iter().map(|(key, e)| (key, Message { bytes: e.bytes, handles: e.handles })));
    }

    /// Has the command at `index` of those under way done, and what follows
    /// begun.
    fn end(&mut self, index: usize) {
        let (id, result) = self.disks.end(index);
        self.requests.ended(id, result, self.disks.resets);
        self.turn();
    }

    /// The same, but the command fails.
    fn fail(&mut self, index: usize) {
        let (id, _) = self.disks.end(index);
        self.requests.ended(id, Err(BlockError::Io), self.disks.resets);
        self.turn();
    }

    /// Has everything done that was sent.
    fn finish(&mut self) {
        self.turn();
        // Far more commands than any test here has.
        for _ in 0..100_000 {
            if !self.requests.is_under_way() {
                return;
            }
            self.end(0);
        }
        panic!("the requests do not end");
    }

    /// The connection and the transaction id of each answer, in order.
    fn answered(&self) -> Vec<(u64, u32)> {
        self.answers.iter().map(|(key, msg)| (*key, Header::parse(&msg.bytes).unwrap().txid)).collect()
    }

    /// The answer to request `txid`, which is not looked at again.
    fn answer<T: Decode>(&mut self, txid: u32) -> T {
        let at = self.answered().iter().position(|&(_, id)| id == txid).expect("no answer");
        let (_, mut msg) = self.answers.remove(at);
        let (header, mut body) = ipc::open(&mut msg).unwrap();
        assert_eq!(header.flags, FLAG_RESPONSE);
        T::decode(&mut body).unwrap()
    }

    fn call<T: Decode>(&mut self, key: u64, method: u32, arguments: impl Encode) -> T {
        let txid = self.send(key, method, arguments);
        self.finish();
        self.answer(txid)
    }

    fn buffer(&mut self, key: u64, bytes: usize) -> Done {
        // The fake's memory is no kernel object: its handle is not to one.
        self.call::<Result<Handle, BlockError>>(key, BUFFER, bytes as u32).map(drop)
    }

    /// The memory connection `key` shares, as its client has it.
    fn shared(&self, key: u64) -> RefMut<'_, Vec<u8>> {
        self.requests.connections[&key].buffer.as_ref().unwrap().bytes.borrow_mut()
    }
}

#[test]
fn reads_reach_the_disk_checked() {
    let mut rig = Rig::new(vec![Image::new(512, 0), Image::new(512, 100)], 1);
    rig.connect(7, 1, 0, disk(100, 512, false), LIMITS);
    let mut read =
        |lba: u64, count: u32| rig.call::<Result<Bytes, BlockError>>(7, READ, (lba, count)).map(|b| b.0.len());
    assert_eq!(read(10, 4), Ok(2048));
    assert_eq!(read(0, 0), Err(BlockError::Invalid));
    assert_eq!(read(0, MAX_TRANSFER / 512 + 1), Err(BlockError::Invalid));
    assert_eq!(read(0, u32::MAX), Err(BlockError::Invalid));
    assert_eq!(read(97, 4), Err(BlockError::OutOfRange));
    assert_eq!(read(u64::MAX, 1), Err(BlockError::OutOfRange));
    assert_eq!(read(u64::MAX - 1, 4), Err(BlockError::OutOfRange));
    assert_eq!(read(96, 4), Ok(2048));
    let told = |lba| (1, Told::Read { lba, count: 4, at: 0 });
    assert_eq!(rig.disks.told, [told(10), told(96)]);
}

#[test]
fn writes_reach_the_disk_checked() {
    let mut rig = Rig::new(vec![Image::new(4096, 100)], 1);
    rig.connect(1, 0, 0, disk(100, 4096, false), LIMITS);
    rig.connect(2, 0, 0, disk(100, 4096, true), LIMITS);
    rig.connect(3, 0, 0, disk(100, 0, false), LIMITS);
    let write = |rig: &mut Rig, key, lba: u64, bytes| rig.call::<Done>(key, WRITE, (lba, Bytes(vec![1; bytes])));
    assert_eq!(write(&mut rig, 1, 3, 8192), Ok(()));
    assert_eq!(write(&mut rig, 1, 3, 0), Err(BlockError::Invalid));
    assert_eq!(write(&mut rig, 1, 3, 512), Err(BlockError::Invalid));
    assert_eq!(write(&mut rig, 1, 3, 4096 + 512), Err(BlockError::Invalid));
    assert_eq!(write(&mut rig, 1, 0, MAX_TRANSFER as usize + 4096), Err(BlockError::Invalid));
    assert_eq!(write(&mut rig, 1, 99, 8192), Err(BlockError::OutOfRange));
    assert_eq!(rig.call::<Done>(1, FLUSH, ()), Ok(()));
    assert_eq!(rig.disks.told, [(0, Told::Write { lba: 3, count: 2, at: 0 }), (0, Told::Flush)]);
    assert_eq!(rig.disks.images[0].at(3, 2), [1; 8192]);
    // A disk that is only read, and one of no sector size.
    assert_eq!(write(&mut rig, 2, 0, 4096), Err(BlockError::ReadOnly));
    assert_eq!(write(&mut rig, 3, 0, 4096), Err(BlockError::Invalid));
    assert_eq!(rig.call::<Result<Bytes, BlockError>>(3, READ, (0u64, 1u32)).map(|_| ()), Err(BlockError::Invalid));
    assert_eq!(rig.disks.told.len(), 2);
}

#[test]
fn shared_memory_is_read_and_written_checked() {
    let mut rig = Rig::small();
    let transfer =
        |rig: &mut Rig, method, lba: u64, count: u32, at: usize| rig.call::<Done>(1, method, (lba, count, at as u32));
    // There is none until it is asked for, in whole pages and not too much.
    assert_eq!(transfer(&mut rig, READ_INTO, 0, 8, 0), Err(BlockError::Invalid));
    for bytes in [0, 100, MAX_BUFFER as usize + 4096, u32::MAX as usize] {
        assert_eq!(rig.buffer(1, bytes), Err(BlockError::Invalid));
    }
    assert_eq!(rig.buffer(1, 256 * KIB), Ok(()));
    for (lba, count, at, why) in [
        (0, 0, 0, BlockError::Invalid),
        (0, 257, 0, BlockError::Invalid),
        (0, u32::MAX, 0, BlockError::Invalid),
        // Not at the start of a page, and past the end of the memory.
        (0, 8, 512, BlockError::Invalid),
        (0, 8, 256 * KIB, BlockError::Invalid),
        (0, 9, 252 * KIB, BlockError::Invalid),
        (0, 8, u32::MAX as usize - 4095, BlockError::Invalid),
        // Past the end of the partition, which is not the disk's.
        (993, 8, 0, BlockError::OutOfRange),
        (1000, 1, 0, BlockError::OutOfRange),
        (u64::MAX, 8, 0, BlockError::OutOfRange),
    ] {
        for method in [READ_INTO, WRITE_FROM] {
            assert_eq!(transfer(&mut rig, method, lba, count, at), Err(why), "{lba} {count} {at}");
        }
    }
    assert_eq!(rig.disks.told, []);
    // What is written is where it belongs on the disk, and read from there.
    rig.shared(1)[252 * KIB..].fill(7);
    assert_eq!(transfer(&mut rig, WRITE_FROM, 992, 8, 252 * KIB), Ok(()));
    assert_eq!(rig.disks.images[0].at(1042, 8), [7; 4096]);
    assert_eq!(rig.disks.images[0].writes, [(1042, 8)]);
    assert_eq!(transfer(&mut rig, READ_INTO, 992, 8, 4096), Ok(()));
    assert_eq!(rig.shared(1)[4096..8192], [7; 4096]);
    assert_eq!(rig.shared(1)[8192..12288], [0; 4096]);
    // A disk that is only read.
    rig.connect(2, 0, 0, disk(1000, 512, true), LIMITS);
    assert_eq!(rig.buffer(2, 4096), Ok(()));
    assert_eq!(rig.call::<Done>(2, WRITE_FROM, (0u64, 8u32, 0u32)), Err(BlockError::ReadOnly));
    assert_eq!(rig.call::<Done>(2, READ_INTO, (0u64, 8u32, 0u32)), Ok(()));
}

#[test]
fn a_large_request_is_several_commands_and_has_one_answer() {
    let mut rig = Rig::small();
    rig.buffer(1, 256 * KIB).unwrap();
    for (sector, bytes) in rig.shared(1)[8 * KIB..108 * KIB].chunks_mut(512).enumerate() {
        bytes.fill(1 + sector as u8);
    }
    let txid = rig.send(1, WRITE_FROM, (8u64, 200u32, 8 * KIB as u32));
    rig.turn();
    let told = [(58, 64, 8), (122, 64, 40), (186, 64, 72), (250, 8, 104)]
        .map(|(lba, count, at)| (0, Told::Write { lba, count, at: at * KIB }));
    assert_eq!(rig.disks.told, told);
    // They end in any order, and it is answered with the last.
    for index in [2, 0, 1] {
        rig.end(index);
        assert_eq!(rig.answered(), []);
    }
    rig.end(0);
    assert_eq!(rig.answered(), [(1, txid)]);
    let written = rig.disks.images[0].at(58, 200);
    assert!(written.chunks(512).enumerate().all(|(sector, bytes)| bytes.iter().all(|&b| b == 1 + sector as u8)));
}

#[test]
fn requests_are_begun_in_order_and_answered_as_they_are_done() {
    let mut rig = Rig::small();
    rig.connect(2, 0, 1100, disk(900, 512, false), LIMITS);
    rig.buffer(1, 64 * KIB).unwrap();
    rig.disks.room = 3;
    let sent = [
        (1, rig.send(1, READ_INTO, (0u64, 8u32, 0u32))),
        (2, rig.send(2, FLUSH, ())),
        (1, rig.send(1, READ_INTO, (8u64, 8u32, 4096u32))),
        (2, rig.send(2, READ, (0u64, 1u32))),
        (1, rig.send(1, WRITE_FROM, (16u64, 8u32, 8192u32))),
    ];
    // The disks get as many as they have room for, and then the next as
    // each ends.
    let told = [
        (0, Told::Read { lba: 50, count: 8, at: 0 }),
        (0, Told::Flush),
        (0, Told::Read { lba: 58, count: 8, at: 4096 }),
        (0, Told::Read { lba: 1100, count: 1, at: 0 }),
        (0, Told::Write { lba: 66, count: 8, at: 8192 }),
    ];
    rig.turn();
    assert_eq!(rig.disks.told, told[..3]);
    // A disk that says that others have ended, one of which waits for its
    // turn and one of which there is not, ends nothing.
    for id in [3, 99] {
        rig.requests.ended(id, Ok(()), 0);
    }
    rig.turn();
    assert_eq!((rig.answered(), rig.disks.told.len()), (vec![], 3));
    rig.end(2);
    assert_eq!((rig.answered(), rig.disks.told.len()), (vec![sent[2]], 4));
    rig.end(0);
    rig.end(1);
    assert_eq!(rig.disks.told, told);
    assert_eq!(rig.answered(), [sent[2], sent[0], sent[3]]);
    rig.end(1);
    rig.end(0);
    assert_eq!(rig.answered(), [sent[2], sent[0], sent[3], sent[4], sent[1]]);
    assert!(!rig.requests.is_under_way());
}

#[test]
fn reads_and_writes_have_the_drivers_memory_in_turn() {
    let mut rig = Rig::small();
    for (sector, bytes) in rig.disks.images[0].bytes.chunks_mut(512).enumerate() {
        bytes.fill(sector as u8);
    }
    // Two areas: a third request waits, though the disk has room.
    let reads = [0u64, 1, 2].map(|lba| rig.send(1, READ, (lba, 1u32)));
    let write = rig.send(1, WRITE, (3u64, Bytes(vec![9; 512])));
    rig.turn();
    assert_eq!(rig.disks.under_way.len(), 2);
    rig.end(1);
    assert_eq!((rig.answered(), rig.disks.under_way.len()), (vec![(1, reads[1])], 2));
    rig.end(1);
    rig.end(1);
    rig.end(0);
    // None has read what another has written to the same memory since.
    for (read, sector) in reads.into_iter().zip(50..) {
        assert_eq!(rig.answer::<Result<Bytes, BlockError>>(read).unwrap().0, [sector; 512]);
    }
    assert_eq!(rig.answer::<Done>(write), Ok(()));
    assert_eq!(rig.disks.images[0].at(53, 1), [9; 512]);
}

#[test]
fn a_request_fails_when_the_drivers_memory_is_gone() {
    let mut rig = Rig::new(vec![Image::new(512, 100)], 1);
    rig.connect(1, 0, 0, disk(100, 512, false), LIMITS);
    let read = rig.send(1, READ, (0u64, 1u32));
    rig.turn();
    // The driver gives its disk up, which may still write to its memory:
    // nobody gets that again.
    let (id, _, command) = rig.disks.under_way.remove(0);
    core::mem::forget(command);
    rig.requests.ended(id, Err(BlockError::Io), 1);
    rig.turn();
    let failed = |answer: Result<Bytes, BlockError>| answer.map(drop) == Err(BlockError::Io);
    assert!(failed(rig.answer(read)));
    // The next is answered, rather than left to wait for ever.
    assert!(failed(rig.call(1, READ, (0u64, 1u32))));
    assert_eq!(rig.disks.told.len(), 1);
}

#[test]
fn a_connection_that_closes_leaves_its_memory_until_nothing_uses_it() {
    let mut rig = Rig::small();
    let areas = rig.disks.in_use.get();
    rig.buffer(1, 1024 * KIB).unwrap();
    rig.disks.room = 3;
    rig.send(1, READ_INTO, (0u64, 8u32, 0u32));
    rig.send(1, WRITE_FROM, (8u64, 256u32, 8192u32));
    rig.send(1, READ, (0u64, 1u32));
    rig.turn();
    // Two pieces of the write are under way with the first read. The others
    // are not begun, nor is what follows.
    assert_eq!(rig.disks.told.len(), 3);
    rig.requests.close(1);
    rig.turn();
    for _ in 0..3 {
        assert!(rig.requests.is_under_way());
        assert_eq!(rig.disks.in_use.get(), areas + 1024 * KIB);
        rig.end(0);
    }
    assert!(!rig.requests.is_under_way());
    assert_eq!(rig.disks.in_use.get(), areas);
    assert_eq!((rig.disks.told.len(), rig.answered()), (3, vec![]));
    // One that closes with nothing under way leaves nothing.
    rig.connect(2, 0, 0, disk(1000, 512, false), LIMITS);
    rig.buffer(2, 1024 * KIB).unwrap();
    rig.send(2, READ_INTO, (0u64, 8u32, 0u32));
    rig.requests.close(2);
    rig.turn();
    assert_eq!((rig.disks.told.len(), rig.disks.in_use.get()), (3, areas));
    assert!(!rig.requests.takes_more(2));
}

#[test]
fn so_many_requests_of_a_connection_are_taken_in_at_a_time() {
    let mut rig = Rig::small();
    rig.connect(2, 0, 0, disk(1000, 512, false), LIMITS);
    rig.disks.room = 1;
    // What is answered at once does not count.
    for _ in 0..3 {
        rig.send(1, INFO, ());
        rig.send(1, READ, (0u64, 0u32));
    }
    for _ in 0..MOST_REQUESTS {
        rig.send(1, FLUSH, ());
    }
    assert!(!rig.requests.takes_more(1));
    // Another connection has room, and its turn once those before it had
    // theirs.
    let theirs = rig.send(2, FLUSH, ());
    rig.turn();
    assert_eq!(rig.answers.len(), 6);
    rig.end(0);
    assert!(rig.requests.takes_more(1));
    rig.send(1, FLUSH, ());
    assert!(!rig.requests.takes_more(1));
    for _ in 1..MOST_REQUESTS {
        assert!(!rig.answered().contains(&(2, theirs)));
        rig.end(0);
    }
    rig.end(0);
    assert_eq!(rig.answered().last(), Some(&(2, theirs)));
}

#[test]
fn a_connection_has_one_buffer_and_none_takes_its_place_while_it_is_used() {
    let mut rig = Rig::new(vec![Image::new(512, 100)], 0);
    rig.connect(1, 0, 0, disk(100, 512, false), LIMITS);
    // There is less than it asks for: it gets what there is.
    rig.disks.memory = 1500 * KIB;
    assert_eq!(rig.buffer(1, 4096 * KIB), Ok(()));
    assert_eq!((rig.shared(1).len(), rig.disks.in_use.get()), (1024 * KIB, 1024 * KIB));
    // The one it had goes first.
    assert_eq!(rig.buffer(1, 1500 * KIB), Ok(()));
    assert_eq!((rig.shared(1).len(), rig.disks.in_use.get()), (1500 * KIB, 1500 * KIB));
    let read = rig.send(1, READ_INTO, (0u64, 8u32, 0u32));
    // Not before the read has its turn, nor while it is under way.
    for under_way in [false, true] {
        assert_eq!(rig.requests.is_under_way(), under_way);
        let asked = rig.send(1, BUFFER, 4096u32);
        rig.turn();
        assert_eq!(rig.answer::<Result<Vmo, BlockError>>(asked).map(drop), Err(BlockError::Invalid));
    }
    rig.finish();
    assert_eq!((rig.answer::<Done>(read), rig.shared(1).len()), (Ok(()), 1500 * KIB));
    // Down to a page, and then none.
    rig.disks.memory = 4096;
    assert_eq!(rig.buffer(1, 12 * KIB), Ok(()));
    assert_eq!(rig.shared(1).len(), 4096);
    rig.disks.memory = 4095;
    assert_eq!(rig.buffer(1, 12 * KIB), Err(BlockError::Io));
    assert_eq!(rig.call::<Done>(1, READ_INTO, (0u64, 8u32, 0u32)), Err(BlockError::Invalid));
    assert_eq!(rig.disks.in_use.get(), 0);
}

#[test]
fn a_flush_fails_once_after_the_disks_were_reset() {
    let mut rig = Rig::small();
    rig.connect(2, 0, 0, disk(1000, 512, false), LIMITS);
    let flush = |rig: &mut Rig, key| rig.call::<Done>(key, FLUSH, ());
    assert_eq!(flush(&mut rig, 1), Ok(()));
    // Each connection is told of it by the next flush it sends, which no
    // disk hears of.
    rig.disks.resets = 1;
    rig.connect(3, 0, 0, disk(1000, 512, false), LIMITS);
    let told = rig.disks.told.len();
    assert_eq!(flush(&mut rig, 1), Err(BlockError::Io));
    assert_eq!(rig.disks.told.len(), told);
    assert_eq!(flush(&mut rig, 1), Ok(()));
    assert_eq!(flush(&mut rig, 2), Err(BlockError::Io));
    assert_eq!(flush(&mut rig, 2), Ok(()));
    // One made since then has nothing to be told.
    assert_eq!(flush(&mut rig, 3), Ok(()));
    // The flush that the reset stopped is the one that fails.
    let stopped = rig.send(1, FLUSH, ());
    rig.turn();
    rig.disks.resets = 2;
    rig.fail(0);
    assert_eq!(rig.answer::<Done>(stopped), Err(BlockError::Io));
    assert_eq!(flush(&mut rig, 1), Ok(()));
    // Nothing else fails for it.
    assert_eq!(rig.call::<Done>(2, WRITE, (0u64, Bytes(vec![0; 512]))), Ok(()));
    assert_eq!(flush(&mut rig, 2), Err(BlockError::Io));
}

#[test]
fn a_discard_of_any_size_is_split_and_leaves_others_their_turn() {
    let mut rig = Rig::new(vec![Image::new(512, 6000)], 1);
    rig.connect(1, 0, 50, disk(5000, 512, false), LIMITS);
    let discard = rig.send(1, DISCARD, (100u64, 2500u64));
    let read = rig.send(1, READ, (0u64, 1u32));
    rig.turn();
    let told = [
        (0, Told::Discard { lba: 150, count: 1000 }),
        (0, Told::Read { lba: 50, count: 1, at: 0 }),
        (0, Told::Discard { lba: 1150, count: 1000 }),
        (0, Told::Discard { lba: 2150, count: 500 }),
    ];
    // One command of it at a time, and others between them.
    assert_eq!(rig.disks.told, told[..2]);
    rig.end(0);
    assert_eq!(rig.disks.told, told[..3]);
    rig.finish();
    assert_eq!(rig.disks.told, told);
    assert_eq!(rig.answered(), [(1, read), (1, discard)]);
    assert_eq!(rig.answer::<Done>(discard), Ok(()));
    assert_eq!(rig.disks.images[0].at(150, 2500), [0xDD; 2500 * 512]);
    // Of nothing, and of sectors that are not the partition's.
    let ask = |rig: &mut Rig, key, lba: u64, count: u64| rig.call::<Done>(key, DISCARD, (lba, count));
    assert_eq!(ask(&mut rig, 1, 5000, 0), Ok(()));
    for (lba, count) in [(5001, 0), (4999, 2), (0, u64::MAX), (u64::MAX, 2)] {
        assert_eq!(ask(&mut rig, 1, lba, count), Err(BlockError::OutOfRange));
    }
    // A disk that is only read, and one that has no use for it.
    rig.connect(2, 0, 0, disk(5000, 512, true), LIMITS);
    assert_eq!(ask(&mut rig, 2, 0, 1), Err(BlockError::ReadOnly));
    rig.connect(3, 0, 0, disk(5000, 512, false), Limits { discard: 0, ..LIMITS });
    assert_eq!(ask(&mut rig, 3, 0, 5000), Ok(()));
    assert_eq!(ask(&mut rig, 3, 0, 5001), Err(BlockError::OutOfRange));
    assert_eq!(rig.disks.told, told);
}

#[test]
fn a_request_fails_when_one_of_its_commands_does() {
    let mut rig = Rig::small();
    rig.buffer(1, 128 * KIB).unwrap();
    rig.disks.room = 2;
    let read = rig.send(1, READ_INTO, (0u64, 256u32, 0u32));
    let flush = rig.send(1, FLUSH, ());
    rig.turn();
    // Of its four commands two are under way. No more are begun.
    rig.fail(0);
    assert_eq!((rig.disks.told.len(), rig.disks.told[2]), (3, (0, Told::Flush)));
    assert_eq!(rig.answered(), []);
    rig.finish();
    assert_eq!(rig.answered(), [(1, read), (1, flush)]);
    assert_eq!(rig.answer::<Done>(read), Err(BlockError::Io));
    assert_eq!(rig.answer::<Done>(flush), Ok(()));
    // A discard's too, of which one is under way at a time.
    let discard = rig.send(1, DISCARD, (0u64, 1000u64));
    rig.requests.connections.get_mut(&1).unwrap().target.limits.discard = 10;
    let split = rig.send(1, DISCARD, (0u64, 1000u64));
    rig.turn();
    rig.fail(1);
    rig.finish();
    assert_eq!((rig.answer::<Done>(discard), rig.answer::<Done>(split)), (Ok(()), Err(BlockError::Io)));
    assert_eq!(rig.disks.told.len(), 5);
}

#[test]
fn what_is_no_request_is_refused() {
    let mut rig = Rig::small();
    // An unknown method, and one without its arguments.
    let sent = [rig.send(1, 99, ()), rig.send(1, READ, ())];
    rig.turn();
    for ((key, msg), txid) in rig.answers.iter().zip(sent) {
        let header = Header::parse(&msg.bytes).unwrap();
        assert_eq!((*key, header.txid, header.flags), (1, txid, FLAG_RESPONSE | ipc::FLAG_ERROR));
    }
    // One that is too short to be answered.
    let message = Message { bytes: vec![1, 2, 3], handles: Vec::new() };
    assert!(rig.requests.take_in(1, message, &mut rig.disks).is_err());
    rig.turn();
    assert_eq!((rig.answers.len(), rig.requests.connections[&1].taken, rig.disks.told.len()), (2, 0, 0));
}

/// Pseudo-random numbers (xorshift64), the same each time.
struct Random(u64);

impl Random {
    /// One less than `n`, or less.
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// A connection of the test below, and what its client knows.
struct Client {
    disk: usize,
    first: u64,
    sector_size: usize,
    /// What each sector holds, as [`filled`] has it; `None` if a write to it
    /// failed or it was discarded.
    holds: Vec<Option<u64>>,
    /// How many requests under way read each sector ([`WRITTEN`]: one writes
    /// it).
    users: Vec<u32>,
    /// Which parts of its shared memory requests use.
    parts: [bool; 4],
}

const WRITTEN: u32 = u32::MAX;
const PART: usize = MAX_BUFFERED as usize;

/// A request of the test below.
struct Asked {
    client: usize,
    method: u32,
    sectors: core::ops::Range<usize>,
    /// Where in its shared memory it has its sectors.
    at: usize,
    /// What it writes.
    stamp: u64,
}

/// Sectors that hold `stamp` over and over, each one more than the one
/// before it.
fn filled(stamp: u64, sectors: usize, size: usize) -> Vec<u8> {
    (0..sectors as u64).flat_map(|i| (stamp + i).to_le_bytes().repeat(size / 8)).collect()
}

impl Client {
    /// Whether `bytes` are what `sectors` are known to hold.
    fn has(&self, sectors: &core::ops::Range<usize>, bytes: &[u8]) -> bool {
        let known = self.holds[sectors.clone()].iter().zip(bytes.chunks(self.sector_size));
        bytes.len() == sectors.len() * self.sector_size
            && known.into_iter().all(|(stamp, bytes)| stamp.is_none_or(|s| bytes == filled(s, 1, self.sector_size)))
    }
}

/// Sends a request of connection `client` at random, if it may have one:
/// none that writes what another reads or writes.
fn ask(rig: &mut Rig, clients: &mut [Client], random: &mut Random, client: usize, stamp: u64) -> Option<(u32, Asked)> {
    let key = client as u64;
    let c = &mut clients[client];
    let method = [READ, WRITE, READ_INTO, WRITE_FROM, FLUSH, DISCARD][random.below(6) as usize];
    let most = match method {
        READ | WRITE => MAX_TRANSFER as usize / c.sector_size,
        READ_INTO | WRITE_FROM => PART / c.sector_size,
        _ => 200,
    };
    let most = if random.below(3) == 0 { most } else { most.min(8) };
    let count = 1 + random.below(most as u64) as usize;
    let lba = random.below((c.holds.len() - count) as u64 + 1);
    let sectors = if method == FLUSH { 0..0 } else { lba as usize..lba as usize + count };
    let writes = matches!(method, WRITE | WRITE_FROM | DISCARD);
    let free = |&users: &u32| if writes { users == 0 } else { users != WRITTEN };
    if !rig.requests.takes_more(key) || !c.users[sectors.clone()].iter().all(free) {
        return None;
    }
    let mut at = 0;
    if matches!(method, READ_INTO | WRITE_FROM) {
        let part = c.parts.iter().position(|used| !used)?;
        c.parts[part] = true;
        let bytes = count * c.sector_size;
        at = part * PART + random.below((PART - bytes) as u64 / 4096 + 1) as usize * 4096;
        let holds = if writes { filled(stamp, count, c.sector_size) } else { vec![0xAA; bytes] };
        rig.shared(key)[at..at + bytes].copy_from_slice(&holds);
    }
    c.users[sectors.clone()].iter_mut().for_each(|users| *users = if writes { WRITTEN } else { *users + 1 });
    let txid = match method {
        READ => rig.send(key, method, (lba, count as u32)),
        WRITE => rig.send(key, method, (lba, Bytes(filled(stamp, count, c.sector_size)))),
        FLUSH => rig.send(key, method, ()),
        DISCARD => rig.send(key, method, (lba, count as u64)),
        _ => rig.send(key, method, (lba, count as u32, at as u32)),
    };
    Some((txid, Asked { client, method, sectors, at, stamp }))
}

/// Checks the answer to request `txid`, which was `asked`: whether it
/// succeeded.
fn check(rig: &mut Rig, clients: &mut [Client], txid: u32, asked: Asked) -> bool {
    let Asked { client, method, sectors, at, stamp } = asked;
    let c = &mut clients[client];
    let done = if method == READ {
        let read = rig.answer::<Result<Bytes, BlockError>>(txid);
        assert!(read.as_ref().is_ok_and(|b| c.has(&sectors, &b.0)) || read.as_ref().is_err());
        read.is_ok()
    } else {
        rig.answer::<Done>(txid).is_ok()
    };
    if matches!(method, READ_INTO | WRITE_FROM) {
        let mut memory = rig.shared(client as u64);
        let bytes = &mut memory[at..at + sectors.len() * c.sector_size];
        assert!(method != READ_INTO || !done || c.has(&sectors, bytes));
        // It is the client's again, who puts something else there.
        bytes.fill(0xBB);
        c.parts[at / PART] = false;
    }
    for (i, sector) in sectors.clone().enumerate() {
        match method {
            WRITE | WRITE_FROM if done => c.holds[sector] = Some(stamp + i as u64),
            WRITE | WRITE_FROM | DISCARD => c.holds[sector] = None,
            _ => {}
        }
        c.users[sector] = if c.users[sector] == WRITTEN { 0 } else { c.users[sector] - 1 };
    }
    done
}

#[test]
fn requests_at_random_have_the_right_sectors_and_one_answer_each() {
    for seed in 1..=12 {
        let mut random = Random(seed);
        // Two partitions of a disk, with sectors that are nobody's around
        // them, and another disk whole, of larger sectors.
        let mut rig = Rig::new(vec![Image::new(512, 3000), Image::new(4096, 300)], 3);
        rig.disks.images[0].bytes.fill(0xEE);
        rig.disks.room = 1 + random.below(12) as usize;
        let limits = Limits { transfer: 4096 << random.below(6), discard: 1 + random.below(100) as u32 };
        let mut clients: Vec<Client> = Vec::new();
        for (disk_index, first, sectors, sector_size) in [(0, 100, 1200, 512), (0, 1500, 1300, 512), (1, 0, 300, 4096)]
        {
            let key = clients.len() as u64;
            rig.connect(key, disk_index, first, disk(sectors, sector_size, false), limits);
            rig.buffer(key, 4 * PART).unwrap();
            clients.push(Client {
                disk: disk_index,
                first,
                sector_size: sector_size as usize,
                holds: vec![None; sectors as usize],
                users: vec![0; sectors as usize],
                parts: [false; 4],
            });
        }
        let mut asked: BTreeMap<u32, Asked> = BTreeMap::new();
        let (mut stamp, mut failures, mut failed, mut answered) = (1, 0, 0, 0);
        for step in 0..4000 {
            let under_way = rig.disks.under_way.len() as u64;
            match random.below(5) {
                0..=2 if step < 3800 => {
                    let client = random.below(3) as usize;
                    asked.extend(ask(&mut rig, &mut clients, &mut random, client, stamp));
                    stamp += 1000;
                }
                3 if under_way > 0 => {
                    let index = random.below(under_way) as usize;
                    if random.below(50) == 0 {
                        failures += 1;
                        rig.fail(index);
                    } else {
                        rig.end(index);
                    }
                }
                _ => rig.turn(),
            }
            if step == 3999 {
                rig.finish();
            }
            for (key, txid) in rig.answered() {
                let asked = asked.remove(&txid).expect("answered twice");
                assert_eq!(asked.client as u64, key);
                failed += usize::from(!check(&mut rig, &mut clients, txid, asked));
                answered += 1;
            }
        }
        // Each has its answer. Those of which a command failed say so, and
        // no others.
        assert!(asked.is_empty() && answered > 400, "{answered}");
        assert!((failures > 0) == (failed > 0) && failed <= failures, "{failed} of {failures}");
        for client in &clients {
            let bytes = rig.disks.images[client.disk].at(client.first, client.holds.len() as u64);
            assert!(client.has(&(0..client.holds.len()), bytes));
        }
        for (first, count) in [(0, 100), (1300, 200), (2800, 200)] {
            assert!(rig.disks.images[0].at(first, count).iter().all(|&b| b == 0xEE));
        }
        for key in 0..3 {
            rig.requests.close(key);
        }
        assert_eq!(rig.disks.in_use.get(), 3 * MAX_TRANSFER as usize);
    }
}
