// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// A cursor that takes structures off the front of a byte slice and can never read past its end.

use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;

#[derive(Clone, Debug)]
pub struct Reader<'data> {
    remaining: &'data [u8],
    position: usize,
}

impl<'data> Reader<'data> {
    #[must_use]
    pub const fn new(data: &'data [u8]) -> Self {
        Self::at(data, 0)
    }

    #[must_use]
    pub const fn at(data: &'data [u8], position: usize) -> Self {
        Self {
            remaining: data,
            position,
        }
    }

    #[must_use]
    pub const fn position(&self) -> usize {
        self.position
    }

    #[must_use]
    pub const fn remaining(&self) -> &'data [u8] {
        self.remaining
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.remaining.is_empty()
    }

    #[inline]
    pub fn take(&mut self, length: usize) -> Result<&'data [u8]> {
        let (taken, remaining) = self
            .remaining
            .split_at_checked(length)
            .ok_or_else(|| self.unexpected_end())?;
        self.advance(remaining, length);
        Ok(taken)
    }

    #[inline]
    pub fn array<const LENGTH: usize>(&mut self) -> Result<[u8; LENGTH]> {
        let (taken, remaining) = self
            .remaining
            .split_first_chunk()
            .ok_or_else(|| self.unexpected_end())?;
        self.advance(remaining, LENGTH);
        Ok(*taken)
    }

    pub fn split(&mut self, length: usize) -> Result<Self> {
        let position = self.position;
        self.take(length).map(|taken| Self::at(taken, position))
    }

    pub fn skip(&mut self, length: usize) -> Result<()> {
        self.take(length).map(drop)
    }

    pub const fn rest(&mut self) -> &'data [u8] {
        let taken = self.remaining;
        self.advance(&[], taken.len());
        taken
    }

    #[inline]
    pub fn read<Value: Layout<'data>>(&mut self) -> Result<Value> {
        Value::decode(self)
    }

    #[must_use]
    pub const fn unexpected_end(&self) -> Error {
        Error::UnexpectedEnd {
            position: self.position,
        }
    }

    #[must_use]
    pub const fn invalid_structure(&self) -> Error {
        Error::InvalidStructure {
            position: self.position,
        }
    }

    const fn advance(&mut self, remaining: &'data [u8], length: usize) {
        self.remaining = remaining;
        self.position = self.position.saturating_add(length);
    }
}
