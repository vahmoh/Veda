// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

use alloc::rc::Rc;
use alloc::vec;

use super::*;
use crate::tests::Ram;

/// Where the commands' lists are.
const AT: u64 = 0x9_0000;

/// A command to read or write `count` blocks from block `lba` on, in memory
/// of `size` bytes at address 0x1_2340_0000, from its byte `at` on.
fn transfer(write: bool, lba: u64, count: u32, size: usize, at: usize) -> Command<Ram> {
    Command::Transfer(Transfer { write, lba, count, memory: Rc::new(Ram::new(0x1_2340_0000, size)), at })
}

/// The addresses `encode` lists.
fn addresses(list: &[u8]) -> Vec<u64> {
    list.as_chunks::<8>().0.iter().map(|bytes| u64::from_le_bytes(*bytes)).collect()
}

#[test]
fn a_transfer_says_where_each_of_its_pages_is() {
    let page = |i: u64| 0x1_2340_0000 + i * 4096;
    // A page; two; and more, which are listed.
    let (entry, list) = encode(&transfer(false, 0x12_3456_789A, 8, 65536, 0), 3, 512, AT).unwrap();
    assert_eq!(entry[..2], [READ.into(), 3]);
    assert_eq!(entry[2..6], [0; 4]);
    assert_eq!(entry[6..10], [0x2340_0000, 1, 0, 0]);
    assert_eq!(entry[10..], [0x3456_789A, 0x12, 7, 0, 0, 0]);
    assert_eq!(list, []);
    let (entry, list) = encode(&transfer(true, 9, 2, 65536, 8192), 1, 4096, AT).unwrap();
    assert_eq!(entry[0], WRITE.into());
    assert_eq!(entry[6..10], [0x2340_2000, 1, 0x2340_3000, 1]);
    assert_eq!((entry[10], entry[12], list), (9, 1, vec![]));
    let (entry, list) = encode(&transfer(true, 9, 3, 65536, 4096), 1, 4096, AT).unwrap();
    assert_eq!(entry[6..10], [0x2340_1000, 1, 0x9_0000, 0]);
    assert_eq!(addresses(&list), [page(2), page(3)]);
    // The largest, whose list is as long as there is room for.
    let (entry, list) = encode(&transfer(false, 0, 256, 1 << 20, 65536), 1, 512, AT).unwrap();
    assert_eq!((entry[6], entry[8], entry[12]), (0x2341_0000, 0x9_0000, 255));
    assert_eq!(addresses(&list), (17..48).map(page).collect::<Vec<u64>>());
    assert!(list.len() <= LIST);
    // Parts of a page.
    for (count, listed) in [(1, 0), (9, 0), (16, 0), (17, 2), (24, 2)] {
        let (entry, list) = encode(&transfer(false, 0, count, 65536, 0), 1, 512, AT).unwrap();
        assert_eq!((entry[8] != 0, addresses(&list).len(), entry[12]), (count > 8, listed, count - 1), "{count}");
    }
}

#[test]
fn a_transfer_that_leaves_its_memory_is_none() {
    for (count, size, at) in [
        (0, 65536, 0),
        // Past the end, at its end, and far from it.
        (9, 4096, 0),
        (8, 8192, 8192),
        (8, 8192, usize::MAX - 4095),
        (u32::MAX, 65536, 0),
        // More than there is a list for.
        (257, 1 << 20, 0),
        // Not from the start of a page.
        (1, 65536, 512),
    ] {
        assert_eq!(encode(&transfer(false, 0, count, size, at), 1, 512, AT), None, "{count} {size} {at}");
    }
}

#[test]
fn a_discard_and_a_flush_name_no_memory_of_a_client() {
    let discard = Command::<Ram>::Discard { lba: 0x12_3456_789A, count: 0x0102_0304 };
    let (entry, range) = encode(&discard, 2, 512, AT).unwrap();
    assert_eq!(entry[..2], [0x09, 2]);
    assert_eq!(entry[6..], [0x9_0000, 0, 0, 0, 0, 1 << 2, 0, 0, 0, 0]);
    assert_eq!(range, [0, 0, 0, 0, 4, 3, 2, 1, 0x9A, 0x78, 0x56, 0x34, 0x12, 0, 0, 0]);
    let (entry, list) = encode(&Command::<Ram>::Flush, 2, 512, AT).unwrap();
    assert_eq!((entry[..2].to_vec(), entry[2..].to_vec(), list), (vec![0, 2], vec![0; 14], vec![]));
    assert!(is_flush(&entry));
    // What the log says of each, whatever identifier it had.
    let described = |command: &Command<Ram>| {
        let mut entry = encode(command, 2, 512, AT).unwrap().0;
        entry[0] |= 0xFFFF_0000;
        assert_eq!(is_flush(&entry), matches!(command, Command::Flush));
        describe(&entry)
    };
    assert_eq!(described(&Command::Flush), "flush");
    assert_eq!(described(&discard), "discard");
    assert_eq!(described(&transfer(true, 1 << 32, 8, 4096, 0)), "write of 8 blocks at 4294967296");
    assert_eq!(described(&transfer(false, 7, 1, 4096, 0)), "read of 1 blocks at 7");
}

#[test]
fn a_command_is_no_larger_than_its_controller_takes() {
    // A controller's IDENTIFY structure, with its MDTS and its ONCS; and
    // its NVM command set's, with its DMRSL and its DMSL.
    let controller = |mdts: u8, oncs: u16| {
        let mut structure = vec![0xFF; PAGE_SIZE];
        structure[77] = mdts;
        structure[520..522].copy_from_slice(&oncs.to_le_bytes());
        structure
    };
    let nvm = |range: u32, all: u64| {
        let mut structure = vec![0xFF; PAGE_SIZE];
        structure[4..8].copy_from_slice(&range.to_le_bytes());
        structure[8..16].copy_from_slice(&all.to_le_bytes());
        structure
    };
    // Of a transfer: a power of two of pages, or any, but never more than
    // there is a list for.
    for (mdts, transfer) in [(0, 128), (1, 8), (3, 32), (5, 128), (7, 128), (31, 128), (32, 128), (255, 128)] {
        assert_eq!(limits(&controller(mdts, 0), None, 512), Limits { transfer: transfer * 1024, discard: 0 }, "{mdts}");
    }
    // Of a discard, if it has any use for one.
    let discard = |oncs, nvm: Option<Vec<u8>>, size| limits(&controller(5, oncs), nvm.as_deref(), size).discard;
    assert_eq!(discard(!(1 << 2), Some(nvm(0, 0)), 512), 0);
    let most = (MOST_DISCARDED / 512) as u32;
    assert_eq!(discard(1 << 2, None, 512), most);
    assert_eq!(discard(1 << 2, Some(nvm(0, 0)), 512), most);
    assert_eq!(discard(1 << 2, Some(nvm(0, 0)), 4096), most / 8);
    assert_eq!(discard(1 << 2, Some(nvm(u32::MAX, u64::MAX)), 512), most);
    // The least of what it says, in whole pages if there is one.
    assert_eq!(discard(1 << 2, Some(nvm(1003, 0)), 512), 1000);
    assert_eq!(discard(1 << 2, Some(nvm(1003, 505)), 512), 504);
    assert_eq!(discard(1 << 2, Some(nvm(1003, 0)), 4096), 1003);
    assert_eq!(discard(1 << 2, Some(nvm(0, 3)), 512), 3);
    // A structure that is not all there says nothing.
    assert_eq!(limits(&[], Some(&[]), 512), Limits { transfer: MAX_BUFFERED, discard: 0 });
}
