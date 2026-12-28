// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! An EBML reader for the tests.

/// An element of a file.
#[derive(Clone, Copy, Debug)]
pub struct Element<'a> {
    pub id: u32,
    /// Where its ID starts in the data given to [`children`].
    pub offset: usize,
    /// Where its data starts.
    pub data_offset: usize,
    pub data: &'a [u8],
}

impl<'a> Element<'a> {
    pub fn children(&self) -> Vec<Element<'a>> {
        let mut list = children(self.data).expect("well-formed children");
        for e in &mut list {
            e.offset += self.data_offset;
            e.data_offset += self.data_offset;
        }
        list
    }

    pub fn uint(&self) -> u64 {
        assert!(self.data.len() <= 8);
        self.data.iter().fold(0, |v, &b| v << 8 | b as u64)
    }

    pub fn float(&self) -> f64 {
        match self.data.len() {
            4 => f32::from_be_bytes(self.data.try_into().unwrap()) as f64,
            8 => f64::from_be_bytes(self.data.try_into().unwrap()),
            n => panic!("a float of {n} bytes"),
        }
    }

    pub fn string(&self) -> &'a str {
        std::str::from_utf8(self.data).expect("UTF-8")
    }

    /// The first child with this ID.
    pub fn child(&self, id: u32) -> Element<'a> {
        self.children().into_iter().find(|e| e.id == id).unwrap_or_else(|| panic!("no element {id:x}"))
    }
}

/// The elements one after another in `data`.
pub fn children(data: &[u8]) -> Result<Vec<Element<'_>>, String> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let offset = at;
        let first = data[at];
        let len = first.leading_zeros() as usize + 1;
        if len > 4 || at + len > data.len() {
            return Err(format!("a bad ID at {at}"));
        }
        let id = data[at..at + len].iter().fold(0u32, |v, &b| v << 8 | b as u32);
        at += len;
        let first = *data.get(at).ok_or("no size")?;
        let len = first.leading_zeros() as usize + 1;
        if len > 8 || at + len > data.len() {
            return Err(format!("a bad size at {at}"));
        }
        let mut size = (first as u64) & (0xFF >> len);
        for &b in &data[at + 1..at + len] {
            size = size << 8 | b as u64;
        }
        if size == (1u64 << (7 * len)) - 1 {
            return Err(format!("an unknown size at {at}"));
        }
        at += len;
        let end = at + size as usize;
        if end > data.len() {
            return Err(format!("element {id:x} at {offset} runs past the end"));
        }
        out.push(Element { id, offset, data_offset: at, data: &data[at..end] });
        at = end;
    }
    Ok(out)
}

/// A SimpleBlock: (track, relative time, flags, frame).
pub fn simple_block(data: &[u8]) -> (u8, i16, u8, &[u8]) {
    assert!(data[0] & 0x80 != 0, "a one-byte track number");
    (data[0] & 0x7F, i16::from_be_bytes([data[1], data[2]]), data[3], &data[4..])
}
