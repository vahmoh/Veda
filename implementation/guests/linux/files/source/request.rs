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
#[path = "../../../../../verification/unit/guests/linux/files/request/tests.rs"]
pub(crate) mod tests;
