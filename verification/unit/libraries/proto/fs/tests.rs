// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::fs`.

use super::*;
use alloc::format;
use alloc::string::ToString;
use alloc::vec;
use ipc::{Encode, Encoder};

fn entry(name: &str) -> DirEntry {
    DirEntry { name: name.into(), size: 1, modified: 2, inode: 3, mode: 0o644, links: 1, ..Default::default() }
}

#[test]
fn entries_know_their_size_in_a_message() {
    for name in ["a", "Notes for Monday.txt", "日本語"] {
        let mut e = Encoder::new();
        entry(name).encode(&mut e);
        assert_eq!(e.bytes.len(), entry(name).encoded_len(), "{name}");
    }
}

#[test]
fn a_full_page_fits_in_a_message() {
    // As many entries as a page holds, each with the longest name, in
    // the reply to a request.
    let long = "x".repeat(255);
    let mut entries = Vec::new();
    let mut bytes = 0;
    while bytes + entry(&long).encoded_len() <= DIR_PAGE_BYTES {
        bytes += entry(&long).encoded_len();
        entries.push(entry(&long));
    }
    let mut e = Encoder::with_header(6, 1, ipc::FLAG_RESPONSE);
    Ok::<_, FsError>(DirPage { entries, more: true }).encode(&mut e);
    assert!(e.bytes.len() <= abi::CHANNEL_MAX_BYTES);
}

#[test]
fn the_largest_datagram_fits_a_message() {
    // On its way to the VFS: the longest path, and descriptors.
    let mut e = Encoder::with_header(23, 1, 0);
    SocketAddress::path("/".to_string() + &"p".repeat(MAX_PATH - 1)).encode(&mut e);
    (1u64, 2u64).encode(&mut e);
    (Bytes(vec![0; MAX_DATAGRAM]), Bytes(vec![0; 2048]), Vec::<runtime::object::Handle>::new()).encode(&mut e);
    assert!(e.bytes.len() <= abi::CHANNEL_MAX_BYTES, "{}", e.bytes.len());
    // In the socket's inbox: who sent it, with the longest name.
    let mut e = Encoder::with_header(socket_event::DATAGRAM, 0, ipc::FLAG_EVENT);
    let from = SocketPeer { koid: 1, name: Bytes(vec![b'n'; MAX_SOCKET_NAME]) };
    SocketDatagram { from, data: Bytes(vec![0; MAX_DATAGRAM]), rights: Bytes(vec![0; 2048]), handles: vec![] }
        .encode(&mut e);
    assert!(e.bytes.len() <= abi::CHANNEL_MAX_BYTES, "{}", e.bytes.len());
}

/// Pages of `names` (sorted) after a name, `per_page` at a time.
fn pages(names: &[String], per_page: usize) -> impl FnMut(&str) -> Result<Result<DirPage, FsError>, ()> + '_ {
    move |after| {
        let rest: Vec<&String> = names.iter().filter(|n| n.as_str() > after).collect();
        let entries = rest.iter().take(per_page).map(|n| entry(n)).collect();
        Ok(Ok(DirPage { entries, more: rest.len() > per_page }))
    }
}

#[test]
fn a_listing_is_collected_page_by_page() {
    let mut names: Vec<String> = (0..1000).map(|i| format!("file {i}")).collect();
    names.sort();
    for per_page in [1, 7, 999, 1000, 5000] {
        let all = read_all_pages(pages(&names, per_page)).unwrap().unwrap();
        assert_eq!(all.iter().map(|e| &e.name).collect::<Vec<_>>(), names.iter().collect::<Vec<_>>());
    }
    assert_eq!(read_all_pages(pages(&[], 3)).unwrap().unwrap(), vec![]);
    // Errors of either layer end it.
    assert_eq!(read_all_pages(|_| Ok::<_, ()>(Err(FsError::NotDir))), Ok(Err(FsError::NotDir)));
    assert_eq!(read_all_pages(|_| Err::<Result<DirPage, FsError>, _>(7)), Err(7));
}

#[test]
fn links_are_shown_as_what_they_lead_to() {
    let link = |name: &str| DirEntry { symlink: true, size: 9, ..entry(name) };
    let folder = Stat { is_dir: true, size: 3, mode: 0o700, links: 1, inode: 8, ..Default::default() };
    let mut asked = Vec::new();
    let shown = follow_entries(vec![entry("file"), link("folder"), link("nowhere"), link("round")], |name| {
        asked.push(name.to_string());
        Ok::<_, ()>(match name {
            "folder" => Ok(folder),
            "nowhere" => Err(FsError::NotFound),
            _ => Err(FsError::Loop),
        })
    })
    .unwrap();
    // Only links are asked about, and those that lead nowhere stay.
    assert_eq!(asked, ["folder", "nowhere", "round"]);
    let led = DirEntry { is_dir: true, size: 3, mode: 0o700, inode: 8, modified: 0, ..link("folder") };
    assert_eq!(shown, [entry("file"), led, link("nowhere"), link("round")]);
    // A connection that broke is no link that leads nowhere.
    assert_eq!(follow_entries(vec![link("a")], |_| Err(7)), Err(7));
}

#[test]
fn a_listing_that_does_not_move_on_ends() {
    // A page saying more follows, without entries, or with the same
    // ones again, is not asked for for ever.
    let empty = read_all_pages(|_| Ok::<_, ()>(Ok(DirPage { entries: vec![], more: true })));
    assert_eq!(empty, Ok(Ok(vec![])));
    let same = read_all_pages(|_| Ok::<_, ()>(Ok(DirPage { entries: vec![entry("a")], more: true })));
    assert_eq!(same, Ok(Ok(vec![entry("a")])));
}
