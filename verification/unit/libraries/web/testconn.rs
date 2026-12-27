// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! An in-memory connection for tests: reads come from `input`, writes go
//! to `output`.

use super::*;
use alloc::collections::VecDeque;
use alloc::vec::Vec;

#[derive(Default)]
pub struct TestConn {
    pub input: VecDeque<u8>,
    pub output: Vec<u8>,
    /// Hand out at most this many bytes per read (exercises partial
    /// reads).
    pub chunk: usize,
    pub eof: bool,
    /// Bytes the server still takes before it stops reading (`None`:
    /// no limit); a blocking write beyond it times out.
    pub write_room: Option<usize>,
    /// Read timeouts set, last first.
    pub read_timeouts: Vec<Option<Duration>>,
}

impl TestConn {
    pub fn new(input: &[u8], chunk: usize) -> TestConn {
        TestConn {
            input: input.iter().copied().collect(),
            output: Vec::new(),
            chunk: chunk.max(1),
            eof: true,
            write_room: None,
            read_timeouts: Vec::new(),
        }
    }
}

impl Connection for TestConn {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, WebError> {
        match self.try_read(buf)? {
            Some(n) => Ok(n),
            None if self.eof => Ok(0),
            None => Err(WebError::TimedOut),
        }
    }

    fn try_read(&mut self, buf: &mut [u8]) -> Result<Option<usize>, WebError> {
        if self.input.is_empty() {
            return Ok(if self.eof { Some(0) } else { None });
        }
        let n = buf.len().min(self.chunk).min(self.input.len());
        for b in buf.iter_mut().take(n) {
            *b = self.input.pop_front().unwrap_or(0);
        }
        Ok(Some(n))
    }

    fn write_all(&mut self, data: &[u8]) -> Result<(), WebError> {
        if self.try_write(data)? < data.len() {
            return Err(WebError::TimedOut);
        }
        Ok(())
    }

    fn try_write(&mut self, data: &[u8]) -> Result<usize, WebError> {
        let n = data.len().min(self.write_room.unwrap_or(usize::MAX));
        if let Some(room) = &mut self.write_room {
            *room -= n;
        }
        self.output.extend_from_slice(&data[..n]);
        Ok(n)
    }

    fn set_read_timeout(&mut self, timeout: Option<Duration>) {
        self.read_timeouts.insert(0, timeout);
    }

    fn set_write_timeout(&mut self, _timeout: Option<Duration>) {}

    fn handle(&self) -> RawHandle {
        0
    }
}
