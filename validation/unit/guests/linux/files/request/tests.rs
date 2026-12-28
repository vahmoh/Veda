// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_files::request`.

use super::*;
use crate::wire::Writer;

/// A request of `opcode` about node `nodeid`, with `body`.
pub(crate) fn request(opcode: u32, unique: u64, nodeid: u64, body: &[u8]) -> Vec<u8> {
    let mut w = Writer::default();
    w.u32((InHeader::SIZE + body.len()) as u32);
    w.u32(opcode);
    w.u64(unique);
    w.u64(nodeid);
    // The caller: root, and some process.
    w.u32(0);
    w.u32(0);
    w.u32(77);
    w.u16(0);
    w.u16(0);
    w.bytes(body);
    w.finish()
}

/// The bytes of `fields`, each of 32 bits.
pub(crate) fn words(fields: &[u32]) -> Vec<u8> {
    fields.iter().flat_map(|f| f.to_ne_bytes()).collect()
}

/// A body: fields of 64 bits, then of 32 bits, then `tail`.
pub(crate) fn body(longs: &[u64], ints: &[u32], tail: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = longs.iter().flat_map(|f| f.to_ne_bytes()).collect();
    out.extend(words(ints));
    out.extend_from_slice(tail);
    out
}

fn decoded(opcode: u32, body: &[u8]) -> Result<Operation<'_>, Malformed> {
    // The bytes live as long as the test: leaked, for the borrow.
    let bytes: &'static [u8] = Vec::leak(request(opcode, 2, 1, body));
    decode(bytes).map(|(_, operation)| operation)
}

#[test]
fn a_request_is_taken_apart() {
    let bytes = request(opcode::LOOKUP, 8, 5, b"notes.txt\0");
    let (header, operation) = decode(&bytes).unwrap();
    assert_eq!((header.unique, header.nodeid, header.opcode, header.pid), (8, 5, opcode::LOOKUP, 77));
    assert_eq!(operation, Operation::Lookup { name: b"notes.txt" });

    assert_eq!(decoded(opcode::FORGET, &body(&[3], &[], b"")), Ok(Operation::Forget { count: 3 }));
    assert_eq!(decoded(opcode::GETATTR, &[0; 16]), Ok(Operation::Getattr));
    assert_eq!(decoded(opcode::OPEN, &words(&[2, 0])), Ok(Operation::Open { flags: 2 }));
    assert_eq!(
        decoded(opcode::CREATE, &body(&[], &[0o101, 0o644, 0o022, 0], b"new\0")),
        Ok(Operation::Create { flags: 0o101, mode: 0o644, name: b"new" })
    );
    assert_eq!(
        decoded(opcode::READ, &body(&[4, 8192], &[4096, 0, 0, 0, 0, 0], b"")),
        Ok(Operation::Read { fh: 4, offset: 8192, size: 4096 })
    );
    assert_eq!(
        decoded(opcode::READDIRPLUS, &body(&[4, 2], &[4096, 0, 0, 0, 0, 0], b"")),
        Ok(Operation::Readdir { fh: 4, offset: 2, size: 4096, plus: true })
    );
    assert_eq!(
        decoded(opcode::WRITE, &body(&[4, 10], &[5, 0, 0, 0, 0, 0], b"hello")),
        Ok(Operation::Write { fh: 4, offset: 10, data: b"hello" })
    );
    assert_eq!(decoded(opcode::RELEASE, &body(&[9], &[0, 0, 0, 0], b"")), Ok(Operation::Release { fh: 9 }));
    assert_eq!(decoded(opcode::RELEASEDIR, &body(&[9, 0], &[0, 0], b"")), Ok(Operation::Releasedir { fh: 9 }));
    assert_eq!(
        decoded(opcode::MKDIR, &body(&[], &[0o755, 0o022], b"dir\0")),
        Ok(Operation::Mkdir { mode: 0o755, name: b"dir" })
    );
    assert_eq!(
        decoded(opcode::MKNOD, &body(&[], &[0o100644, 0, 0o022, 0], b"node\0")),
        Ok(Operation::Mknod { mode: 0o100644, name: b"node" })
    );
    assert_eq!(
        decoded(opcode::SYMLINK, b"link\0../target\0"),
        Ok(Operation::Symlink { name: b"link", target: b"../target" })
    );
    assert_eq!(decoded(opcode::READLINK, b""), Ok(Operation::Readlink));
    assert_eq!(decoded(opcode::LINK, &body(&[6], &[], b"other\0")), Ok(Operation::Link { node: 6, name: b"other" }));
    assert_eq!(decoded(opcode::UNLINK, b"gone\0"), Ok(Operation::Unlink { name: b"gone" }));
    assert_eq!(decoded(opcode::RMDIR, b"gone\0"), Ok(Operation::Rmdir { name: b"gone" }));
    assert_eq!(
        decoded(opcode::RENAME, &body(&[6], &[], b"old\0new\0")),
        Ok(Operation::Rename { new_parent: 6, flags: 0, name: b"old", new_name: b"new" })
    );
    assert_eq!(
        decoded(opcode::RENAME2, &body(&[6], &[1, 0], b"old\0new\0")),
        Ok(Operation::Rename { new_parent: 6, flags: 1, name: b"old", new_name: b"new" })
    );
    assert_eq!(decoded(opcode::ACCESS, &words(&[2, 0])), Ok(Operation::Access { mask: 2 }));
    assert_eq!(decoded(opcode::STATFS, b""), Ok(Operation::Statfs));
    assert_eq!(decoded(opcode::FSYNCDIR, &[0; 16]), Ok(Operation::Sync));
    assert_eq!(decoded(opcode::DESTROY, b""), Ok(Operation::Destroy));
    // Extended attributes, locks, and whatever a newer kernel asks.
    for unknown in [21, 22, 31, 43, 52, 9999] {
        assert_eq!(decoded(unknown, &[0; 24]), Ok(Operation::Other));
    }
}

#[test]
fn forgets_come_one_or_many() {
    let many = body(&[], &[2, 0], &body(&[7, 1, 9, 4], &[], b""));
    assert_eq!(decoded(opcode::BATCH_FORGET, &many), Ok(Operation::BatchForget(vec![(7, 1), (9, 4)])));
    // A count of more nodes than the request holds.
    let short = body(&[], &[3, 0], &body(&[7, 1, 9, 4], &[], b""));
    assert!(matches!(decoded(opcode::BATCH_FORGET, &short), Err(Malformed::Body(_))));
    let huge = body(&[], &[u32::MAX, 0], b"");
    assert!(matches!(decoded(opcode::BATCH_FORGET, &huge), Err(Malformed::Body(_))));
}

#[test]
fn what_is_too_short_is_not_trusted() {
    assert_eq!(decode(&[]), Err(Malformed::Short));
    assert_eq!(decode(&[0; 39]), Err(Malformed::Short));
    // A header that says more, or less, than was read.
    let mut bytes = request(opcode::LOOKUP, 8, 1, b"name\0");
    bytes.push(0);
    assert!(matches!(decode(&bytes), Err(Malformed::Framing(h)) if h.unique == 8));
    bytes.truncate(bytes.len() - 3);
    assert!(matches!(decode(&bytes), Err(Malformed::Framing(h)) if h.unique == 8));

    // Bodies cut short, and names without their end.
    assert!(matches!(decoded(opcode::LOOKUP, b"name"), Err(Malformed::Body(_))));
    assert!(matches!(decoded(opcode::LOOKUP, b""), Err(Malformed::Body(_))));
    assert!(matches!(decoded(opcode::RENAME, &body(&[6], &[], b"old\0new")), Err(Malformed::Body(_))));
    assert!(matches!(decoded(opcode::SYMLINK, b"link\0"), Err(Malformed::Body(_))));
    assert!(matches!(decoded(opcode::LINK, b"other\0"), Err(Malformed::Body(_))));
    assert!(matches!(decoded(opcode::READ, &[0; 39]), Err(Malformed::Body(_))));
    assert!(matches!(decoded(opcode::SETATTR, &[0; 87]), Err(Malformed::Body(_))));
    assert!(matches!(decoded(opcode::INIT, &[0; 12]), Err(Malformed::Body(_))));
    assert!(matches!(decoded(opcode::CREATE, &[0; 16]), Err(Malformed::Body(_))));
    assert!(matches!(decoded(opcode::OPEN, &[0; 4]), Err(Malformed::Body(_))));
}

#[test]
fn what_is_too_large_is_not_trusted() {
    // A write that says it carries more than it does, or than any may.
    let lying = body(&[4, 0], &[6, 0, 0, 0, 0, 0], b"hello");
    assert!(matches!(decoded(opcode::WRITE, &lying), Err(Malformed::Body(_))));
    let huge = body(&[4, 0], &[MAX_TRANSFER + 1, 0, 0, 0, 0, 0], b"hello");
    assert!(matches!(decoded(opcode::WRITE, &huge), Err(Malformed::Body(_))));
    let read = body(&[4, 0], &[MAX_TRANSFER + 1, 0, 0, 0, 0, 0], b"");
    assert!(matches!(decoded(opcode::READ, &read), Err(Malformed::Body(_))));
    let read = body(&[4, 0], &[MAX_TRANSFER, 0, 0, 0, 0, 0], b"");
    assert!(matches!(decoded(opcode::READ, &read), Ok(Operation::Read { size: MAX_TRANSFER, .. })));
}

#[test]
fn extensions_after_the_body_are_passed_over() {
    // A CREATE with eight bytes of a security context behind its name.
    let mut bytes = request(opcode::CREATE, 2, 1, &body(&[], &[0o101, 0o644, 0, 0], b"new\0\0\0\0\0ABCDEFGH"));
    // `total_extlen` is at 36, in units of eight bytes.
    bytes.get_mut(36..38).unwrap().copy_from_slice(&1u16.to_ne_bytes());
    let (_, operation) = decode(&bytes).unwrap();
    assert_eq!(operation, Operation::Create { flags: 0o101, mode: 0o644, name: b"new" });
    // Extensions longer than the request.
    bytes.get_mut(36..38).unwrap().copy_from_slice(&100u16.to_ne_bytes());
    assert!(matches!(decode(&bytes), Err(Malformed::Body(_))));
}
