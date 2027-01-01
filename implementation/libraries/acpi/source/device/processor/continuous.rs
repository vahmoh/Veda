// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Continuous performance: abstract levels that the platform turns into speed as it sees fit.

use crate::bytecode::field::enclose;
use crate::device::processor::quantity::Quantity;
use crate::foundation::error::{Error, Result};
use crate::foundation::writer::Writer;
use crate::machine::object::Object;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::{Elements, Shape, open_package, package, terms};

const LEADING_ELEMENTS: usize = 2;
const LATEST_REVISION: u8 = 4;
const LATEST_ELEMENTS: usize = 25;

package! {
    pub struct ResourcePriority<'data> {
        resources: Sequence<'data, u32>,
        enable_value: Quantity,
        enable: Quantity,
        priority_count: Quantity,
        priority: Quantity,
    }
}

macro_rules! quantities {
    ($($field:ident,)*) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct ContinuousPerformance<'data> {
            pub revision: u8,
            $(pub $field: Quantity,)*
            pub priorities: Sequence<'data, ResourcePriority<'data>>,
        }

        impl<'data> ContinuousPerformance<'data> {
            fn gather(revision: u8, mut elements: Elements<'data>) -> Result<Self> {
                $(let $field = elements.take_or(Quantity::ABSENT)?;)*
                let priorities = elements.take_or(Sequence::default())?;
                Ok(Self {
                    revision,
                    $($field,)*
                    priorities,
                })
            }

            fn quantities(&self) -> impl Iterator<Item = Quantity> {
                [$(self.$field),*].into_iter()
            }
        }
    };
}

quantities! {
    highest_performance,
    nominal_performance,
    lowest_efficient_performance,
    lowest_performance,
    guaranteed_performance,
    desired_performance,
    minimum_performance,
    maximum_performance,
    reduction_tolerance,
    time_window,
    seconds_until_wraparound,
    reference_counter,
    delivered_counter,
    limited_performance,
    enable,
    autonomous_selection,
    autonomous_window,
    energy_preference,
    reference_performance,
    lowest_megahertz,
    nominal_megahertz,
    system_nominal_performance,
}

impl ContinuousPerformance<'_> {
    const fn element_count(revision: u8) -> Result<usize> {
        match revision {
            1 => Ok(17),
            2 => Ok(21),
            3 => Ok(23),
            LATEST_REVISION => Ok(LATEST_ELEMENTS),
            _ => Err(Error::ValueOutOfRange),
        }
    }
}

impl<'data> Shape<'data> for ContinuousPerformance<'data> {
    const IS_PACKAGE: bool = true;

    fn from_object(object: Object<'data>) -> Result<Self> {
        let mut elements = Elements::open(object)?;
        elements.skip(1);
        let revision = elements.take()?;
        let count = Self::element_count(revision).unwrap_or(LATEST_ELEMENTS);
        let following = elements.limited_to(count.saturating_sub(LEADING_ELEMENTS));
        Self::gather(revision, following)
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        let count = Self::element_count(self.revision)?;
        let start = open_package(count, writer)?;
        u8::try_from(count)?.declare(writer)?;
        self.revision.declare(writer)?;
        let mut quantities = self.quantities();
        let following = count.saturating_sub(LEADING_ELEMENTS);
        for quantity in quantities.by_ref().take(following) {
            quantity.declare(writer)?;
        }
        if count == LATEST_ELEMENTS {
            self.priorities.declare(writer)?;
        } else if quantities.any(|quantity| quantity.is_present()) || !self.priorities.is_empty() {
            return Err(Error::ValueOutOfRange);
        }
        enclose(start, writer)
    }
}

terms!(ContinuousPerformance<'data>,);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PerformanceCounters {
    pub reference: u64,
    pub delivered: u64,
}

impl PerformanceCounters {
    #[must_use]
    pub fn performance_since(&self, earlier: &Self, reference_performance: u64) -> Option<u64> {
        let elapsed = |earlier: u64, later: u64| {
            let mask = if earlier.max(later) > u32::MAX.into() {
                u64::MAX
            } else {
                u32::MAX.into()
            };
            u128::from(later.wrapping_sub(earlier) & mask)
        };
        elapsed(earlier.delivered, self.delivered)
            .checked_mul(reference_performance.into())?
            .checked_div(elapsed(earlier.reference, self.reference))?
            .try_into()
            .ok()
    }
}

interface! {
    Device {
        continuous_performance<'machine>() -> ContinuousPerformance<'machine> = b"_CPC",
    }
}
