// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Copies between physical memory and buffers, made of the widest accesses that stay aligned.

use crate::foundation::error::{Error, Result};
use crate::foundation::layout::wide;
use crate::foundation::platform::{Location, Platform, Width};
use crate::foundation::slice;

const CHUNK: u64 = 256;
const CHUNK_LENGTH: usize = 256;
const LONGEST_TRANSFER: u64 = 1 << 30;

pub fn read(platform: &mut dyn Platform, address: u64, buffer: &mut [u8]) -> Result<()> {
    ensure_space(address, wide(buffer.len()))?;
    let (mut address, mut rest) = (address, buffer);
    while !rest.is_empty() {
        let width = Width::fitting(address, wide(rest.len()));
        let value = platform.read(Location::Memory { address }, width)?;
        let (target, following) = split(rest, width)?;
        slice::copy(&value.to_le_bytes(), target);
        rest = following;
        address = address.wrapping_add(width.bytes().into());
    }
    Ok(())
}

pub fn write(platform: &mut dyn Platform, address: u64, bytes: &[u8]) -> Result<()> {
    ensure_space(address, wide(bytes.len()))?;
    let (mut address, mut rest) = (address, bytes);
    while !rest.is_empty() {
        let width = Width::fitting(address, wide(rest.len()));
        let size = usize::from(width.bytes());
        let (source, following) = rest
            .split_at_checked(size)
            .ok_or(Error::InsufficientSpace)?;
        let value = u64::from_le_bytes(slice::padded(source));
        platform.write(Location::Memory { address }, width, value)?;
        rest = following;
        address = address.wrapping_add(width.bytes().into());
    }
    Ok(())
}

pub fn transfer(platform: &mut dyn Platform, source: u64, target: u64, length: u64) -> Result<()> {
    if length > LONGEST_TRANSFER {
        return Err(Error::ValueOutOfRange);
    }
    ensure_space(source, length)?;
    ensure_space(target, length)?;
    let is_descending = (source..source.saturating_add(length)).contains(&target);
    let mut buffer = [0; CHUNK_LENGTH];
    let count = length.div_ceil(CHUNK);
    for number in 0..count {
        let number = if is_descending {
            count.wrapping_sub(1).wrapping_sub(number)
        } else {
            number
        };
        let position = number.wrapping_mul(CHUNK);
        let size = length.saturating_sub(position).min(CHUNK);
        let size = usize::try_from(size).unwrap_or(CHUNK_LENGTH);
        let chunk = buffer.get_mut(..size).unwrap_or_default();
        read(platform, source.wrapping_add(position), chunk)?;
        write(platform, target.wrapping_add(position), chunk)?;
    }
    Ok(())
}

fn ensure_space(address: u64, length: u64) -> Result<()> {
    let end = address.checked_add(length);
    end.map(drop).ok_or(Error::ValueOutOfRange)
}

fn split(bytes: &mut [u8], width: Width) -> Result<(&mut [u8], &mut [u8])> {
    bytes
        .split_at_mut_checked(width.bytes().into())
        .ok_or(Error::InsufficientSpace)
}
