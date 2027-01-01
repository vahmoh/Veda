// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The system locality distance table (SLIT), a square matrix of relative memory distances.

use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{Layout, size};
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;
use crate::table::system::header::Description;

pub const LOCAL_DISTANCE: u8 = 10;
pub const UNREACHABLE_DISTANCE: u8 = 255;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalityDistances<'data> {
    pub distances: &'data [u8],
}

impl LocalityDistances<'_> {
    #[must_use]
    pub const fn localities(&self) -> usize {
        self.distances.len().isqrt()
    }

    #[must_use]
    pub fn distance(&self, from: usize, to: usize) -> Option<u8> {
        let localities = self.localities();
        let row = from.checked_mul(localities)?;
        let position = row.checked_add(to)?;
        self.distances
            .get(position)
            .filter(|_| to < localities)
            .copied()
    }
}

impl<'data> Layout<'data> for LocalityDistances<'data> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        let localities = size(reader.read::<u64>()?);
        let distances = reader.take(localities.saturating_mul(localities))?;
        Ok(Self { distances })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        let localities = self.localities();
        if localities.saturating_mul(localities) != self.distances.len() {
            return Err(Error::ValueOutOfRange);
        }
        writer.write(&u64::try_from(localities)?)?;
        writer.append(self.distances)
    }
}

impl<'data> Description<'data> for LocalityDistances<'data> {
    const SIGNATURE: [u8; 4] = *b"SLIT";
    const REVISION: u8 = 1;
}
