// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Power sources: adapters and supplies, what they deliver and whom they feed.

use crate::device::power::battery::ThresholdOutcome;
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Result;
use crate::foundation::name::Segment;
use crate::foundation::text::Text;
use crate::machine::host::Host;
use crate::machine::object::Object;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::{Named, package};
use crate::machine::state::Machine;

const SET_THRESHOLD: Segment = Segment::literal(*b"_PST");
const THRESHOLD_REVISION: u32 = 1;

enumeration! {
    pub enum PowerSourceNotification: u64 {
        StatusChange = 0x80,
        InformationChange = 0x81,
        OutputChange = 0x83,
    }
}

bits! {
    pub struct PowerSourceState: u32 {
        is_redundant: bool = 0,
        is_shared: bool = 1,
    }
}

package! {
    pub struct PowerSourceInformation<'data> {
        state: PowerSourceState,
        maximum_output_milliwatts: Option<u32>,
        maximum_input_milliwatts: Option<u32>,
        model: Text<'data>,
        serial_number: Text<'data>,
        manufacturer: Text<'data>,
    }
}

package! {
    pub struct PowerSourceStatus {
        _: u8 = 1,
        _: u8 = 0,
        output_milliwatts: Option<u32>,
    }
}

interface! {
    pub struct PowerSource {
        is_online() -> bool = b"_PSR",
        information<'machine>() -> PowerSourceInformation<'machine> = b"_PIF",
        redundant_sources<'machine>() -> Sequence<'machine, Named<'machine>> = b"_PRL",
        status() -> PowerSourceStatus = b"_PCS",
    }
}

impl PowerSource {
    pub fn set_output_threshold(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        kind: u32,
        value: u32,
    ) -> Result<Option<ThresholdOutcome>> {
        let settings =
            [THRESHOLD_REVISION, kind, value].map(|setting| Object::Integer(setting.into()));
        machine.query(host, self.node(), SET_THRESHOLD, &settings)
    }
}

interface! {
    Device {
        power_consumers<'machine>() -> Sequence<'machine, Named<'machine>> = b"_PCL",
    }
}
