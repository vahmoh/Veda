// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The hardware as the library sees it: registers to read and write, and a clock.

use core::hint::spin_loop;

use crate::foundation::address::AddressSpace;
use crate::foundation::error::{Error, Result};

pub const TICKS_PER_MICROSECOND: u64 = 10;
pub const TICKS_PER_MILLISECOND: u64 = 10_000;
pub(crate) const MICROSECONDS_PER_MILLISECOND: u64 = 1_000;

const SPINS_PER_MICROSECOND: u64 = 256;
const PATIENCE: u64 = 1 << 20;
const LONGEST_STALL: u64 = 1 << 6;
const LONGEST_PAUSE: u64 = 1 << 10;
const LONGEST_WAIT: u64 = 60_000 * MICROSECONDS_PER_MILLISECOND;

const LAST_DEVICE: u8 = 31;
const LAST_FUNCTION: u8 = 7;
const EVERY_FUNCTION: [u8; 2] = [0xFF; 2];
const HIGHEST_CONFIGURATION_OFFSET: u64 = 0xFFF;

pub trait Platform {
    fn read(&mut self, location: Location, width: Width) -> Result<u64> {
        let _ = (location, width);
        Err(Error::Unsupported)
    }

    fn write(&mut self, location: Location, width: Width, value: u64) -> Result<()> {
        let _ = (location, width, value);
        Err(Error::Unsupported)
    }

    fn time(&mut self) -> u64;

    fn idle(&mut self, until: u64) {
        let _ = until;
        spin_loop();
    }

    fn stall(&mut self, microseconds: u64) {
        let patience = microseconds
            .saturating_mul(SPINS_PER_MICROSECOND)
            .min(PATIENCE);
        let mut countdown = Countdown::new(self.time(), microseconds, patience);
        while !countdown.is_over() {
            spin_loop();
            countdown.advance(self.time());
        }
    }

    fn flush(&mut self, extent: CacheExtent) {
        let _ = extent;
    }
}

#[derive(Clone, Copy, Debug)]
struct Countdown {
    latest: u64,
    end: u64,
    patience: u64,
    remaining: u64,
}

impl Countdown {
    const fn new(start: u64, microseconds: u64, patience: u64) -> Self {
        let duration = microseconds.saturating_mul(TICKS_PER_MICROSECOND);
        Self {
            latest: start,
            end: start.saturating_add(duration),
            patience,
            remaining: patience,
        }
    }

    const fn now(&self) -> u64 {
        if self.remaining == 0 {
            u64::MAX
        } else {
            self.latest
        }
    }

    const fn is_over(&self) -> bool {
        self.now() >= self.end
    }

    const fn advance(&mut self, now: u64) {
        if now > self.latest {
            self.latest = now;
            self.remaining = self.patience;
        } else {
            self.remaining = self.remaining.saturating_sub(1);
        }
    }
}

struct Observer<'platform> {
    platform: &'platform mut dyn Platform,
    countdown: Countdown,
}

impl Platform for Observer<'_> {
    fn read(&mut self, location: Location, width: Width) -> Result<u64> {
        self.platform.read(location, width)
    }

    fn write(&mut self, location: Location, width: Width, value: u64) -> Result<()> {
        self.platform.write(location, width, value)
    }

    fn time(&mut self) -> u64 {
        self.countdown.advance(self.platform.time());
        self.countdown.now()
    }

    fn idle(&mut self, until: u64) {
        self.platform.idle(until);
    }

    fn stall(&mut self, microseconds: u64) {
        self.platform.stall(microseconds);
    }

    fn flush(&mut self, extent: CacheExtent) {
        self.platform.flush(extent);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CacheExtent {
    Everything,
    Line { address: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Location {
    Memory {
        address: u64,
    },
    Port {
        address: u64,
    },
    Configuration {
        function: Function,
        offset: u16,
    },
    BaseAddressRegister {
        function: Function,
        register: u16,
        offset: u64,
    },
    EmbeddedController {
        address: u64,
    },
    RealTimeClockMemory {
        address: u64,
    },
    FixedHardware {
        address: u64,
    },
    Other {
        space: AddressSpace,
        address: u64,
    },
}

impl Location {
    #[must_use]
    pub fn advanced(self, distance: u64) -> Option<Self> {
        let advance = |address: u64| address.checked_add(distance);
        Some(match self {
            Self::Memory { address } => Self::Memory {
                address: advance(address)?,
            },
            Self::Port { address } => Self::Port {
                address: advance(address)?,
            },
            Self::Configuration { function, offset } => Self::Configuration {
                function,
                offset: offset.checked_add(distance.try_into().ok()?)?,
            },
            Self::BaseAddressRegister {
                function,
                register,
                offset,
            } => Self::BaseAddressRegister {
                function,
                register,
                offset: advance(offset)?,
            },
            Self::EmbeddedController { address } => Self::EmbeddedController {
                address: advance(address)?,
            },
            Self::RealTimeClockMemory { address } => Self::RealTimeClockMemory {
                address: advance(address)?,
            },
            Self::FixedHardware { address } => Self::FixedHardware {
                address: advance(address)?,
            },
            Self::Other { space, address } => Self::Other {
                space,
                address: advance(address)?,
            },
        })
    }

    #[must_use]
    pub fn fits(self, width: Width) -> bool {
        let (first, highest) = match self {
            Self::FixedHardware { .. } => return true,
            Self::Configuration { offset, .. } => (offset.into(), HIGHEST_CONFIGURATION_OFFSET),
            Self::Memory { address }
            | Self::Port { address }
            | Self::BaseAddressRegister {
                offset: address, ..
            }
            | Self::EmbeddedController { address }
            | Self::RealTimeClockMemory { address }
            | Self::Other { address, .. } => (address, u64::MAX),
        };
        let distance = u64::from(width.bytes()).saturating_sub(1);
        let last = first.checked_add(distance);
        last.is_some_and(|last| last <= highest)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Function {
    pub segment: u16,
    pub bus: u8,
    pub device: u8,
    pub function: u8,
}

impl Function {
    pub const fn at(self, address: u64) -> Result<Self> {
        let [low, high, device, 0, 0, 0, 0, 0] = address.to_le_bytes() else {
            return Err(Error::ValueOutOfRange);
        };
        let function = match [low, high] {
            EVERY_FUNCTION => 0,
            [function @ 0..=LAST_FUNCTION, 0] => function,
            _ => return Err(Error::ValueOutOfRange),
        };
        if device > LAST_DEVICE {
            return Err(Error::ValueOutOfRange);
        }
        Ok(Self {
            device,
            function,
            ..self
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Width {
    Byte,
    Word,
    DoubleWord,
    QuadWord,
}

impl Width {
    #[must_use]
    pub const fn bytes(self) -> u8 {
        match self {
            Self::Byte => 1,
            Self::Word => 2,
            Self::DoubleWord => 4,
            Self::QuadWord => 8,
        }
    }

    #[must_use]
    pub const fn bits(self) -> u32 {
        match self {
            Self::Byte => 8,
            Self::Word => 16,
            Self::DoubleWord => 32,
            Self::QuadWord => 64,
        }
    }

    #[must_use]
    pub const fn mask(self) -> u64 {
        u64::MAX.wrapping_shr(64_u32.wrapping_sub(self.bits()))
    }

    #[must_use]
    pub const fn covering(bits: u32) -> Self {
        match bits {
            0..=8 => Self::Byte,
            9..=16 => Self::Word,
            17..=32 => Self::DoubleWord,
            _ => Self::QuadWord,
        }
    }

    #[must_use]
    pub fn fitting(address: u64, length: u64) -> Self {
        [Self::QuadWord, Self::DoubleWord, Self::Word]
            .into_iter()
            .find(|width| {
                let size = u64::from(width.bytes());
                size <= length && address.is_multiple_of(size)
            })
            .unwrap_or(Self::Byte)
    }
}

pub(crate) fn wait(
    platform: &mut dyn Platform,
    microseconds: u64,
    mut is_ready: impl FnMut(&mut dyn Platform) -> Result<bool>,
) -> Result<()> {
    let duration = microseconds.min(LONGEST_WAIT);
    let countdown = Countdown::new(platform.time(), duration, PATIENCE);
    let mut observer = Observer {
        platform,
        countdown,
    };
    let mut pause = 1_u64;
    loop {
        let is_last = observer.countdown.is_over();
        match is_ready(&mut observer) {
            Ok(true) => return Ok(()),
            Ok(false) | Err(Error::Pending) => {}
            Err(error) => return Err(error),
        }
        if is_last {
            return Err(Error::TimeExhausted);
        }
        if pause <= LONGEST_STALL {
            observer.stall(pause);
        } else {
            let ticks = pause.saturating_mul(TICKS_PER_MICROSECOND);
            observer.idle(observer.countdown.latest.saturating_add(ticks));
        }
        pause = pause.saturating_mul(2).min(LONGEST_PAUSE);
        observer.time();
    }
}
