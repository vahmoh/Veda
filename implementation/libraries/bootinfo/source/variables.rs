// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The firmware's variables, as the loader hands them over.
//!
//! A PC's UEFI firmware keeps variables, some of which an operating system
//! may read while it runs (those with runtime access): the boot options,
//! and what the PC's maker keeps there for its drivers, such as a laptop's
//! speaker amplifiers' calibration. Veda runs no firmware code once it has
//! started: the loader reads those variables before it leaves the
//! firmware's boot services, into memory of their own
//! ([`BootInfo::firmware_variables`](crate::BootInfo::firmware_variables)),
//! and the kernel hands them to user space as they are, read-only.
//!
//! Layout (little-endian; each record starts 8-byte aligned):
//!
//! ```text
//! u32 magic = "EVAR", u32 count, u64 size (bytes, this header's included)
//! count x record:
//!     [u8; 16] its vendor (a GUID, as UEFI lays it out), u32 attributes,
//!     u32 its name's length (UTF-16 code units, no NUL), u32 its data's
//!     size, u32 0, the name (UTF-16LE), the data, zeros to the next record
//! ```

use core::fmt;

/// `"EVAR"`
pub const MAGIC: u32 = u32::from_le_bytes(*b"EVAR");
/// Bytes of the header before the records.
pub const HEADER_SIZE: usize = 16;
/// Bytes of a record before its name.
const RECORD_HEADER_SIZE: usize = 32;

/// UEFI's attributes of a variable.
pub mod attributes {
    pub const NON_VOLATILE: u32 = 1 << 0;
    pub const BOOTSERVICE_ACCESS: u32 = 1 << 1;
    /// An operating system may read it while it runs.
    pub const RUNTIME_ACCESS: u32 = 1 << 2;
}

/// The bytes the record of a variable takes, its name `name_len` UTF-16
/// code units long and its data `data_len` bytes (`None`: more than memory
/// holds).
pub const fn record_size(name_len: usize, data_len: usize) -> Option<usize> {
    let Some(name) = name_len.checked_mul(2) else { return None };
    let Some(size) = RECORD_HEADER_SIZE.checked_add(name) else { return None };
    let Some(size) = size.checked_add(data_len) else { return None };
    size.checked_next_multiple_of(8)
}

/// Writes variables' records into memory (the loader's side).
pub struct Writer<'a> {
    out: &'a mut [u8],
    len: usize,
    count: u32,
}

impl<'a> Writer<'a> {
    /// Writes into `out` (`None`: it cannot hold the header).
    pub fn new(out: &'a mut [u8]) -> Option<Writer<'a>> {
        (out.len() >= HEADER_SIZE).then_some(Writer { out, len: HEADER_SIZE, count: 0 })
    }

    /// Adds a variable: its vendor, its attributes, its name (without the
    /// NUL) and its data. `false` if there is no room for it.
    pub fn push(&mut self, guid: &[u8; 16], attributes: u32, name: &[u16], data: &[u8]) -> bool {
        let (Ok(name_len), Ok(data_len)) = (u32::try_from(name.len()), u32::try_from(data.len())) else {
            return false;
        };
        let Some(end) = record_size(name.len(), data.len()).and_then(|size| self.len.checked_add(size)) else {
            return false;
        };
        let Some(record) = self.out.get_mut(self.len..end) else { return false };
        let (header, rest) = record.split_at_mut(RECORD_HEADER_SIZE);
        header[..16].copy_from_slice(guid);
        for (i, v) in [attributes, name_len, data_len, 0].into_iter().enumerate() {
            header[16 + i * 4..20 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        let (name_bytes, rest) = rest.split_at_mut(name.len() * 2);
        for (b, unit) in name_bytes.as_chunks_mut::<2>().0.iter_mut().zip(name) {
            *b = unit.to_le_bytes();
        }
        let (data_bytes, padding) = rest.split_at_mut(data.len());
        data_bytes.copy_from_slice(data);
        padding.fill(0);
        self.len = end;
        self.count += 1;
        true
    }

    /// Writes the header; returns the bytes written.
    pub fn finish(self) -> usize {
        self.out[..4].copy_from_slice(&MAGIC.to_le_bytes());
        self.out[4..8].copy_from_slice(&self.count.to_le_bytes());
        self.out[8..16].copy_from_slice(&(self.len as u64).to_le_bytes());
        self.len
    }
}

/// Variables' records, checked (user space's side).
#[derive(Clone, Copy, Debug, Default)]
pub struct Variables<'a> {
    records: &'a [u8],
    count: u32,
}

impl<'a> Variables<'a> {
    /// The variables `bytes` holds (memory may follow them); `None` if they
    /// are not records of this layout, every one whole.
    pub fn parse(bytes: &'a [u8]) -> Option<Variables<'a>> {
        if u32_at(bytes, 0)? != MAGIC {
            return None;
        }
        let count = u32_at(bytes, 4)?;
        let size = usize::try_from(u64::from_le_bytes(bytes.get(8..16)?.try_into().ok()?)).ok()?;
        let records = bytes.get(HEADER_SIZE..size)?;
        let mut at = 0;
        for _ in 0..count {
            at = record_at(records, at)?.1;
        }
        (at == records.len()).then_some(Variables { records, count })
    }

    pub fn len(&self) -> usize {
        self.count as usize
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The variables, in the order the firmware listed them.
    pub fn iter(&self) -> impl Iterator<Item = Variable<'a>> + 'a {
        let records = self.records;
        let mut at = 0;
        core::iter::from_fn(move || {
            let (v, next) = record_at(records, at)?;
            at = next;
            Some(v)
        })
    }

    /// The variable named `name` (UTF-16LE, without the NUL) of vendor
    /// `guid`.
    pub fn find(&self, guid: &[u8; 16], name: &[u8]) -> Option<Variable<'a>> {
        self.iter().find(|v| v.is(guid, name))
    }
}

/// One of the firmware's variables.
#[derive(Clone, Copy, Debug)]
pub struct Variable<'a> {
    /// Its vendor (a GUID, as UEFI lays it out).
    pub guid: [u8; 16],
    /// Its attributes ([`attributes`]).
    pub attributes: u32,
    /// Its name, UTF-16LE, without the NUL.
    pub name: &'a [u8],
    pub data: &'a [u8],
}

impl Variable<'_> {
    /// Whether it is the variable named `name` (UTF-16LE, without the NUL)
    /// of vendor `guid`.
    pub fn is(&self, guid: &[u8; 16], name: &[u8]) -> bool {
        self.guid == *guid && self.name == name
    }
}

/// `NAME-GUID`, as Linux's efivarfs names it.
impl fmt::Display for Variable<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Name { name: self.name, guid: &self.guid }.fmt(f)
    }
}

/// A variable's name (UTF-16LE, without the NUL) and vendor, written as
/// Linux's efivarfs names the variable: `NAME-GUID`.
pub struct Name<'a> {
    pub name: &'a [u8],
    pub guid: &'a [u8; 16],
}

impl fmt::Display for Name<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let units = self.name.as_chunks::<2>().0.iter().map(|&b| u16::from_le_bytes(b));
        for c in char::decode_utf16(units) {
            write!(f, "{}", c.unwrap_or(char::REPLACEMENT_CHARACTER))?;
        }
        write!(f, "-{}", Guid(self.guid))
    }
}

/// A GUID as UEFI lays it out (its first three fields little-endian),
/// written as one is: `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`.
pub struct Guid<'a>(pub &'a [u8; 16]);

impl fmt::Display for Guid<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let g = self.0;
        let a = u32::from_le_bytes([g[0], g[1], g[2], g[3]]);
        let b = u16::from_le_bytes([g[4], g[5]]);
        let c = u16::from_le_bytes([g[6], g[7]]);
        write!(f, "{a:08x}-{b:04x}-{c:04x}-{:02x}{:02x}-", g[8], g[9])?;
        g[10..].iter().try_for_each(|x| write!(f, "{x:02x}"))
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// The record at `at` of `records`, and where the next starts.
fn record_at(records: &[u8], at: usize) -> Option<(Variable<'_>, usize)> {
    let header = records.get(at..at.checked_add(RECORD_HEADER_SIZE)?)?;
    let (name_len, data_len) = (u32_at(header, 20)? as usize, u32_at(header, 24)? as usize);
    let end = at.checked_add(record_size(name_len, data_len)?)?;
    let record = records.get(at..end)?;
    let name_end = RECORD_HEADER_SIZE + name_len * 2;
    let variable = Variable {
        guid: header[..16].try_into().ok()?,
        attributes: u32_at(header, 16)?,
        name: &record[RECORD_HEADER_SIZE..name_end],
        data: &record[name_end..name_end + data_len],
    };
    Some((variable, end))
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/bootinfo/variables/tests.rs"]
mod tests;
