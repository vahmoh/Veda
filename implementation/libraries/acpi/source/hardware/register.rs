// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Registers of any width in any address space, reached the way their hardware understands.

use crate::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use crate::foundation::error::{Error, Result};
use crate::foundation::platform::{Function, Location, Platform, Width};

const WIDEST_FIELD: u32 = 64;
const FIRST_BASE_ADDRESS_REGISTER: u16 = 0x10;
const BASE_ADDRESS_REGISTER_SIZE: u16 = 4;
const BASE_ADDRESS_OFFSET: u64 = (1 << 37) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Register {
    location: Location,
    access: Width,
    offset: u32,
    width: u32,
}

#[derive(Clone, Copy, Debug)]
struct Part {
    location: Location,
    low: u32,
    position: u32,
    mask: u64,
}

impl Part {
    const fn extract(self, bits: u64) -> u64 {
        (bits.wrapping_shr(self.low) & self.mask).wrapping_shl(self.position)
    }

    const fn insert(self, value: u64) -> u64 {
        (value.wrapping_shr(self.position) & self.mask).wrapping_shl(self.low)
    }
}

impl Register {
    #[must_use]
    pub const fn at(location: Location, width: Width) -> Self {
        Self {
            location,
            access: width,
            offset: 0,
            width: width.bits(),
        }
    }

    pub fn new(address: &GenericAddress) -> Result<Self> {
        let location = locate(address)?;
        let access = choose_access(address, location);
        let width = match u32::from(address.width) {
            0 => access.bits(),
            width => width,
        };
        if width > WIDEST_FIELD {
            return Err(Error::ValueOutOfRange);
        }
        let shift = access.bits().trailing_zeros();
        let skipped = u32::from(address.offset).wrapping_shr(shift);
        let distance = u64::from(skipped).saturating_mul(access.bytes().into());
        Ok(Self {
            location: location.advanced(distance).ok_or(Error::ValueOutOfRange)?,
            access,
            offset: u32::from(address.offset) ^ skipped.wrapping_shl(shift),
            width,
        })
    }

    #[must_use]
    pub const fn location(&self) -> Location {
        self.location
    }

    pub fn read(&self, platform: &mut dyn Platform) -> Result<u64> {
        let mut value = 0;
        for part in self.parts() {
            let part = part?;
            value |= part.extract(platform.read(part.location, self.access)?);
        }
        Ok(value)
    }

    pub fn write(&self, platform: &mut dyn Platform, value: u64) -> Result<()> {
        for part in self.parts() {
            let part = part?;
            let neighbors = self.access.mask() & !part.insert(u64::MAX);
            let mut bits = part.insert(value);
            if neighbors != 0 {
                bits |= platform.read(part.location, self.access)? & neighbors;
            }
            platform.write(part.location, self.access, bits)?;
        }
        Ok(())
    }

    pub fn overwrite(&self, platform: &mut dyn Platform, value: u64) -> Result<()> {
        for part in self.parts() {
            let part = part?;
            platform.write(part.location, self.access, part.insert(value))?;
        }
        Ok(())
    }

    pub fn update(&self, platform: &mut dyn Platform, mask: u64, value: u64) -> Result<()> {
        let current = self.read(platform)?;
        self.write(platform, (current & !mask) | (value & mask))
    }

    fn parts(&self) -> impl Iterator<Item = Result<Part>> {
        let (location, unit) = (self.location, self.access.bits());
        let (size, start) = (u64::from(self.access.bytes()), self.offset);
        let end = start.saturating_add(self.width);
        (0..end.div_ceil(unit)).map(move |number| {
            let base = number.saturating_mul(unit);
            let first = base.max(start);
            let count = end.min(base.saturating_add(unit)).saturating_sub(first);
            let location = location.advanced(u64::from(number).saturating_mul(size));
            let location = location.filter(|location| location.fits(self.access));
            Ok(Part {
                location: location.ok_or(Error::ValueOutOfRange)?,
                low: first.saturating_sub(base),
                position: first.saturating_sub(start),
                mask: u64::MAX.wrapping_shr(WIDEST_FIELD.saturating_sub(count)),
            })
        })
    }
}

pub fn locate(address: &GenericAddress) -> Result<Location> {
    let value = address.address;
    Ok(match address.space {
        AddressSpace::SystemMemory => Location::Memory { address: value },
        AddressSpace::SystemPort => Location::Port { address: value },
        AddressSpace::PeripheralConfiguration => {
            let [low, high, ..] = value.to_le_bytes();
            Location::Configuration {
                function: Function::default().at(value.wrapping_shr(u16::BITS))?,
                offset: u16::from_le_bytes([low, high]),
            }
        }
        AddressSpace::BaseAddressRegister => locate_behind_register(value),
        AddressSpace::EmbeddedController => Location::EmbeddedController { address: value },
        AddressSpace::RealTimeClockMemory => Location::RealTimeClockMemory { address: value },
        AddressSpace::FixedHardware => Location::FixedHardware { address: value },
        space => Location::Other {
            space,
            address: value,
        },
    })
}

const fn locate_behind_register(value: u64) -> Location {
    let [_, _, _, _, high, slot, bus, segment] = value.to_le_bytes();
    let position = u16::from_le_bytes([high.wrapping_shr(5), 0]);
    Location::BaseAddressRegister {
        function: Function {
            segment: u16::from_le_bytes([segment, 0]),
            bus,
            device: slot.wrapping_shr(3),
            function: slot & 7,
        },
        register: position
            .wrapping_mul(BASE_ADDRESS_REGISTER_SIZE)
            .wrapping_add(FIRST_BASE_ADDRESS_REGISTER),
        offset: (value & BASE_ADDRESS_OFFSET).wrapping_shl(2),
    }
}

fn choose_access(address: &GenericAddress, location: Location) -> Width {
    let widest = match location {
        Location::FixedHardware { .. } => return Width::QuadWord,
        Location::Port { .. } | Location::Configuration { .. } => Width::DoubleWord,
        Location::EmbeddedController { .. } | Location::RealTimeClockMemory { .. } => Width::Byte,
        _ => Width::QuadWord,
    };
    let is_plain = address.offset == 0 && matches!(address.width, 8 | 16 | 32 | 64);
    let preferred = match address.access {
        AccessSize::Byte if !is_plain => Width::Byte,
        AccessSize::Word if !is_plain => Width::Word,
        AccessSize::DoubleWord if !is_plain => Width::DoubleWord,
        AccessSize::QuadWord if !is_plain => Width::QuadWord,
        _ => {
            let end = u32::from(address.offset).saturating_add(address.width.into());
            Width::fitting(address.address, Width::covering(end).bytes().into())
        }
    };
    preferred.min(widest)
}
