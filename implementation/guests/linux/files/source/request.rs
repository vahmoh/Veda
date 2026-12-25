// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A request, as read from the FUSE device, taken apart: its header and
//! what its opcode asks, with every length checked against the bytes that
//! are there.
//!
//! The kernel is the other side of a protocol, not this program: a request
//! is never taken at its word. One too short for its header cannot be
//! answered ([`Malformed::Short`]); one whose length is not the bytes read,
//! or whose body is not what its opcode takes, is answered with an error
//! by the request number its header gave ([`Malformed::Framing`],
//! [`Malformed::Body`]). Names are given as their bytes, for
//! [`crate::server`] to judge.

use crate::wire::{InHeader, InitIn, MAX_TRANSFER, Reader, SetattrIn, opcode};

/// What a request asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation<'a> {
    Init(InitIn),
    Destroy,
    Lookup {
        name: &'a [u8],
    },
    /// The kernel let go of `count` of its references to the node.
    Forget {
        count: u64,
    },
    /// As [`Operation::Forget`], of several nodes: each with its count.
    BatchForget(Vec<(u64, u64)>),
    Getattr,
    Setattr(SetattrIn),
    Open {
        flags: u32,
    },
    Create {
        flags: u32,
        mode: u32,
        name: &'a [u8],
    },
    Read {
        fh: u64,
        offset: u64,
        size: u32,
    },
    Write {
        fh: u64,
        offset: u64,
        data: &'a [u8],
    },
    Release {
        fh: u64,
    },
    Flush,
    /// FSYNC, FSYNCDIR and SYNCFS.
    Sync,
    Opendir,
    Readdir {
        fh: u64,
        offset: u64,
        size: u32,
        /// READDIRPLUS: each entry with its attributes.
        plus: bool,
    },
    Releasedir {
        fh: u64,
    },
    Mkdir {
        mode: u32,
        name: &'a [u8],
    },
    Mknod {
        mode: u32,
        name: &'a [u8],
    },
    Symlink {
        name: &'a [u8],
        /// The path the link is to hold.
        target: &'a [u8],
    },
    Readlink,
    /// Another name for a node's file.
    Link {
        node: u64,
        name: &'a [u8],
    },
    Unlink {
        name: &'a [u8],
    },
    Rmdir {
        name: &'a [u8],
    },
    Rename {
        new_parent: u64,
        /// `renameat2`'s flags; none for RENAME.
        flags: u32,
        name: &'a [u8],
        new_name: &'a [u8],
    },
    Statfs,
    Access {
        mask: u32,
    },
    /// A request the mount has no answer to but an error, which its opcode
    /// decides.
    Other,
}

/// A request that cannot be served as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Malformed {
    /// Too short to hold a header: there is no request to answer.
    Short,
    /// The header's length is not that of the bytes read.
    Framing(InHeader),
    /// The body is not what the opcode takes: too short, without the NUL
    /// that ends a name, or asking for more than a request may carry.
    Body(InHeader),
}

/// Takes apart the request in `bytes`, all the bytes one read of the device
/// gave.
pub fn decode(bytes: &[u8]) -> Result<(InHeader, Operation<'_>), Malformed> {
    let mut r = Reader::new(bytes);
    let header = InHeader::read(&mut r).ok_or(Malformed::Short)?;
    if header.len as usize != bytes.len() {
        return Err(Malformed::Framing(header));
    }
    // What follows the body (security contexts, groups) is not the
    // mount's to read; it has to be there, though.
    let extensions = header.total_extlen as usize * 8;
    let body = r.remaining().checked_sub(extensions).and_then(|len| r.take(len)).ok_or(Malformed::Body(header))?;
    let operation = operation(header.opcode, &mut Reader::new(body)).ok_or(Malformed::Body(header))?;
    Ok((header, operation))
}

/// What a request of `opcode` with the body in `r` asks; `None` if the
/// body is not one of that opcode.
fn operation<'a>(opcode: u32, r: &mut Reader<'a>) -> Option<Operation<'a>> {
    Some(match opcode {
        opcode::INIT => Operation::Init(InitIn::read(r)?),
        opcode::DESTROY => Operation::Destroy,
        opcode::LOOKUP => Operation::Lookup { name: r.name()? },
        opcode::FORGET => Operation::Forget { count: r.u64()? },
        opcode::BATCH_FORGET => {
            let count = r.u32()? as usize;
            r.u32()?;
            // Each is two fields of 64 bits: no more than the bytes hold.
            if count > r.remaining() / 16 {
                return None;
            }
            let mut nodes = Vec::with_capacity(count);
            for _ in 0..count {
                nodes.push((r.u64()?, r.u64()?));
            }
            Operation::BatchForget(nodes)
        }
        opcode::GETATTR => {
            // `getattr_flags`, `dummy` and `fh`: the mount goes by the node.
            r.take(16)?;
            Operation::Getattr
        }
        opcode::SETATTR => Operation::Setattr(SetattrIn::read(r)?),
        opcode::OPEN => {
            let flags = r.u32()?;
            // `open_flags`.
            r.u32()?;
            Operation::Open { flags }
        }
        opcode::CREATE => {
            let (flags, mode) = (r.u32()?, r.u32()?);
            // `umask` and `open_flags`.
            r.take(8)?;
            Operation::Create { flags, mode, name: r.name()? }
        }
        opcode::READ | opcode::READDIR | opcode::READDIRPLUS => {
            let (fh, offset, size) = (r.u64()?, r.u64()?, r.u32()?);
            // `read_flags`, `lock_owner`, `flags` and `padding`.
            r.take(4 + 8 + 4 + 4)?;
            match opcode {
                // More than the mount said a request carries.
                opcode::READ if size > MAX_TRANSFER => return None,
                opcode::READ => Operation::Read { fh, offset, size },
                _ => Operation::Readdir { fh, offset, size, plus: opcode == opcode::READDIRPLUS },
            }
        }
        opcode::WRITE => {
            let (fh, offset, size) = (r.u64()?, r.u64()?, r.u32()?);
            // `write_flags`, `lock_owner`, `flags` and `padding`.
            r.take(4 + 8 + 4 + 4)?;
            if size > MAX_TRANSFER {
                return None;
            }
            Operation::Write { fh, offset, data: r.take(size as usize)? }
        }
        opcode::RELEASE | opcode::RELEASEDIR => {
            let fh = r.u64()?;
            // `flags`, `release_flags` and `lock_owner`.
            r.take(4 + 4 + 8)?;
            if opcode == opcode::RELEASE { Operation::Release { fh } } else { Operation::Releasedir { fh } }
        }
        opcode::FLUSH => Operation::Flush,
        opcode::FSYNC | opcode::FSYNCDIR | opcode::SYNCFS => Operation::Sync,
        opcode::OPENDIR => Operation::Opendir,
        opcode::MKDIR => {
            let mode = r.u32()?;
            // `umask`, which the kernel has taken from the mode.
            r.take(4)?;
            Operation::Mkdir { mode, name: r.name()? }
        }
        opcode::MKNOD => {
            let mode = r.u32()?;
            // `rdev`, `umask` and `padding`.
            r.take(12)?;
            Operation::Mknod { mode, name: r.name()? }
        }
        opcode::SYMLINK => Operation::Symlink { name: r.name()?, target: r.name()? },
        opcode::READLINK => Operation::Readlink,
        opcode::LINK => Operation::Link { node: r.u64()?, name: r.name()? },
        opcode::UNLINK => Operation::Unlink { name: r.name()? },
        opcode::RMDIR => Operation::Rmdir { name: r.name()? },
        opcode::RENAME => {
            let new_parent = r.u64()?;
            Operation::Rename { new_parent, flags: 0, name: r.name()?, new_name: r.name()? }
        }
        opcode::RENAME2 => {
            let (new_parent, flags) = (r.u64()?, r.u32()?);
            // `padding`.
            r.u32()?;
            Operation::Rename { new_parent, flags, name: r.name()?, new_name: r.name()? }
        }
        opcode::STATFS => Operation::Statfs,
        opcode::ACCESS => {
            let mask = r.u32()?;
            Operation::Access { mask }
        }
        _ => Operation::Other,
    })
}

#[cfg(test)]
pub(crate) mod tests {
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
        assert_eq!(
            decoded(opcode::LINK, &body(&[6], &[], b"other\0")),
            Ok(Operation::Link { node: 6, name: b"other" })
        );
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
}
