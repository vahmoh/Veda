// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// A cursor that appends structures to a byte slice, or measures them, within its bounds.

use core::fmt::{self, Write};

use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::slice;

const HEAP_ALIGNMENT: usize = 16;

#[derive(Debug)]
pub struct Writer<'memory> {
    memory: &'memory mut [u8],
    position: usize,
    is_measuring: bool,
    heap: Option<usize>,
}

impl<'memory> Writer<'memory> {
    #[must_use]
    pub const fn new(memory: &'memory mut [u8]) -> Self {
        Self {
            memory,
            position: 0,
            is_measuring: false,
            heap: None,
        }
    }

    #[must_use]
    pub const fn measuring() -> Self {
        Self {
            memory: &mut [],
            position: 0,
            is_measuring: true,
            heap: None,
        }
    }

    pub(crate) const fn outlining(position: usize) -> Self {
        Self {
            memory: &mut [],
            position,
            is_measuring: true,
            heap: Some(0),
        }
    }

    #[must_use]
    pub const fn position(&self) -> usize {
        self.position
    }

    #[must_use]
    pub fn written(&self) -> &[u8] {
        self.memory.get(..self.position).unwrap_or_default()
    }

    pub fn append(&mut self, bytes: &[u8]) -> Result<()> {
        slice::copy(bytes, self.extend(bytes.len())?);
        Ok(())
    }

    pub fn fill(&mut self, value: u8, count: usize) -> Result<()> {
        self.extend(count)?.fill(value);
        Ok(())
    }

    pub fn overwrite(&mut self, position: usize, bytes: &[u8]) -> Result<()> {
        let end = position.saturating_add(bytes.len());
        if end > self.position {
            return Err(Error::ValueOutOfRange);
        }
        slice::copy(bytes, self.region(position, end));
        Ok(())
    }

    pub fn insert(&mut self, position: usize, bytes: &[u8]) -> Result<()> {
        if position > self.position {
            return Err(Error::ValueOutOfRange);
        }
        self.extend(bytes.len())?;
        let region = self.region(position, self.position);
        if region.len() >= bytes.len() {
            region.rotate_right(bytes.len());
        }
        self.overwrite(position, bytes)
    }

    pub fn write<'data, Value: Layout<'data>>(&mut self, value: &Value) -> Result<()> {
        value.encode(self)
    }

    pub fn nest(
        &mut self,
        start: usize,
        write: impl FnOnce(&mut Writer<'_>) -> Result<()>,
    ) -> Result<()> {
        let written = self.position.checked_sub(start);
        let mut nested = Writer {
            position: written.ok_or(Error::ValueOutOfRange)?,
            memory: self.memory.get_mut(start..).unwrap_or_default(),
            is_measuring: self.is_measuring,
            heap: None,
        };
        write(&mut nested)?;
        self.position = nested.position.saturating_add(start);
        Ok(())
    }

    pub(crate) fn with_heap(&mut self, write: impl Fn(&mut Self) -> Result<()>) -> Result<usize> {
        let mut outline = Self::outlining(self.position);
        write(&mut outline)?;
        self.heap = Some(outline.position);
        write(self)?;
        self.position = self.heap.take().unwrap_or(outline.position);
        Ok(outline.position)
    }

    pub(crate) fn in_heap(&mut self, write: impl FnOnce(&mut Self) -> Result<()>) -> Result<usize> {
        let position = self.position;
        let heap = self.heap.take();
        let end = heap.unwrap_or(position);
        let start = end.checked_next_multiple_of(HEAP_ALIGNMENT);
        let start = start.ok_or(Error::ValueOutOfRange)?;
        self.position = end;
        self.fill(0, start.saturating_sub(end))?;
        write(self)?;
        self.fill(0, 1)?;
        if heap.is_some() {
            self.heap = Some(self.position);
            self.position = position;
        }
        Ok(start)
    }

    #[must_use]
    pub fn finish(self) -> &'memory mut [u8] {
        self.memory.get_mut(..self.position).unwrap_or_default()
    }

    fn extend(&mut self, count: usize) -> Result<&mut [u8]> {
        let start = self.position;
        let end = start.saturating_add(count);
        if !self.is_measuring && end > self.memory.len() {
            return Err(Error::InsufficientSpace);
        }
        self.position = end;
        Ok(self.region(start, end))
    }

    fn region(&mut self, start: usize, end: usize) -> &mut [u8] {
        self.memory.get_mut(start..end).unwrap_or_default()
    }
}

impl Write for Writer<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.append(text.as_bytes()).map_err(|_| fmt::Error)
    }
}
