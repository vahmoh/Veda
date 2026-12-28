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
    /// Read timeouts set, last first.
    pub read_timeouts: Vec<Option<Duration>>,
}

impl TestConn {
    pub fn new(input: &[u8], chunk: usize) -> TestConn {
        TestConn {
            input: input.iter().copied().collect(),
            output: Vec::new(),
            chunk: chunk.max(1),
            read_timeouts: Vec::new(),
        }
    }
}

impl Connection for TestConn {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, WebError> {
        let n = buf.len().min(self.chunk).min(self.input.len());
        for b in buf.iter_mut().take(n) {
            *b = self.input.pop_front().unwrap_or(0);
        }
        Ok(n)
    }

    fn write_all(&mut self, data: &[u8]) -> Result<(), WebError> {
        self.output.extend_from_slice(data);
        Ok(())
    }

    fn set_read_timeout(&mut self, timeout: Option<Duration>) {
        self.read_timeouts.insert(0, timeout);
    }

    fn set_write_timeout(&mut self, _timeout: Option<Duration>) {}
}
