// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The root of persistent memory: structures, scrubbing, repairs and rehearsed errors.

use crate::device::configuration::function::FunctionInterface;
use crate::device::storage::health::{Acknowledgment, Reply};
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Result;
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::layout::Layout;
use crate::foundation::list::List;
use crate::foundation::record::{Extent, record};
use crate::foundation::variant::close_span;
use crate::foundation::writer::Writer;
use crate::machine::host::Host;
use crate::machine::object::Object;
use crate::machine::query::{Device, interface};
use crate::machine::state::Machine;
use crate::table::memory::persistent::{ModuleHandle, PersistentStructure};
use crate::table::memory::scrubbing::AddressExtent;

const LONGEST_INPUT: usize = 24;

enumeration! {
    pub enum PersistentRootNotification: u64 {
        StructureChange = 0x80,
        UncorrectableError = 0x81,
        ScrubbingStopped = 0x82,
    }
}

bits! {
    pub struct MemoryKinds: u16 {
        volatile: bool = 0,
        persistent: bool = 1,
    }
}

bits! {
    pub struct AnnouncedEvents: u16 {
        unconsumed_errors: bool = 0,
        stopped_scrubbing: bool = 1,
    }
}

record! {
    pub struct ScrubbingCapabilities {
        memory: MemoryKinds,
        largest_report: u32,
        clearing_unit: u32,
        announced: AnnouncedEvents,
        _: 2,
    }
}

bits! {
    pub struct ScrubbingOptions: u8 {
        may_delay_accesses: bool = 0,
        repeats_previous_report: bool = 1,
    }
}

record! {
    pub struct ScrubbingRequest {
        extent: AddressExtent,
        memory: MemoryKinds,
        options: ScrubbingOptions,
        _: 5,
    }
}

record! {
    pub struct ScrubbingEstimate {
        _: 2,
        seconds: u32,
    }
}

enumeration! {
    pub enum ScrubbingProgress: u16 {
        Complete = 0,
        Running = 1,
        NeverStarted = 2,
        Stopped = 3,
    }
}

record! {
    pub struct ScrubbingReport<'data> {
        progress: ScrubbingProgress,
        findings: Option<ScrubbingFindings<'data>>,
    }
}

bits! {
    pub struct FindingFlags: u16 {
        has_overflowed: bool = 0,
    }
}

record! {
    pub struct ScrubbingFindings<'data> in Measured {
        _: 4,
        extent: AddressExtent,
        remaining: AddressExtent,
        memory: MemoryKinds,
        flags: FindingFlags,
        let count: u32 = places,
        places: List<'data, DamagedPlace>[count ..],
    }
}

#[derive(Debug)]
struct Measured;

impl Extent for Measured {
    fn close(writer: &mut Writer<'_>, start: usize) -> Result<()> {
        close_span::<u32>(writer, start, 0)
    }
}

record! {
    pub struct DamagedPlace {
        module: ModuleHandle,
        _: 4,
        extent: AddressExtent,
    }
}

record! {
    pub struct RepairedExtent {
        _: 6,
        length: u64,
    }
}

bits! {
    pub struct TranslationFlags: u8 {
        is_mirrored: bool = 0,
    }
}

record! {
    pub struct AddressTranslation<'data> {
        _: 2,
        flags: TranslationFlags,
        _: 3,
        length: u64,
        let count: u32 = places,
        places: List<'data, ModulePlace>[count ..],
    }
}

record! {
    pub struct ModulePlace {
        module: ModuleHandle,
        _: 4,
        address: u64,
    }
}

bits! {
    pub struct ErrorOptions: u8 {
        is_announced: bool = 0,
        overflows_report: bool = 1,
        survives_restart: bool = 2,
    }
}

record! {
    pub struct ErrorInjection {
        extent: AddressExtent,
        options: ErrorOptions,
    }
}

record! {
    pub struct InjectedErrors<'data> {
        _: 2,
        let count: u32 = extents,
        extents: List<'data, AddressExtent>[count ..],
    }
}

bits! {
    pub struct InjectedErrorTraits: u32 {
        survive_restart: bool = 0,
    }
}

record! {
    pub struct ErrorInjectionCapabilities {
        _: 2,
        traits: InjectedErrorTraits,
        options: ErrorOptions,
    }
}

interface! {
    pub struct PersistentRoot {
        structures<'machine>() -> List<'machine, PersistentStructure<'machine>> = b"_FIT",
    }
}

macro_rules! functions {
    ($(
        $method:ident $(<$lifetime:lifetime>)? ($($input:ident: $kind:ty)?) -> $content:ty
            = $function:literal,
    )*) => {
        impl PersistentRoot {
            $(
                pub fn $method $(<$lifetime>)? (
                    self,
                    machine: &$($lifetime)? mut Machine<'_>,
                    host: &mut dyn Host,
                    $($input: $kind,)?
                ) -> Result<Option<Reply<$content>>> {
                    self.invoke(machine, host, $function, &($($input)?))
                }
            )*
        }
    };
}

functions! {
    scrubbing_capabilities(extent: AddressExtent) -> ScrubbingCapabilities = 1,
    start_scrubbing(request: ScrubbingRequest) -> ScrubbingEstimate = 2,
    scrubbing_report<'machine>() -> ScrubbingReport<'machine> = 3,
    clear_errors(extent: AddressExtent) -> RepairedExtent = 4,
    translate<'machine>(address: u64) -> AddressTranslation<'machine> = 5,
    inject_errors(injection: ErrorInjection) -> Acknowledgment = 7,
    withdraw_errors(extent: AddressExtent) -> Acknowledgment = 8,
    injected_errors<'machine>() -> InjectedErrors<'machine> = 9,
    injection_capabilities() -> ErrorInjectionCapabilities = 10,
}

impl PersistentRoot {
    pub const INTERFACE: FunctionInterface = FunctionInterface {
        identifier: UniversallyUniqueIdentifier::new(0x2F10_E7A4_9E91_11E4_89D3_123B_93F7_5CBA),
        revision: 1,
    };

    fn invoke<'machine, 'input, Content: Layout<'machine>>(
        self,
        machine: &'machine mut Machine<'_>,
        host: &mut dyn Host,
        function: u32,
        input: &impl Layout<'input>,
    ) -> Result<Option<Reply<Content>>> {
        let mut memory = [0; LONGEST_INPUT];
        let mut writer = Writer::new(&mut memory);
        writer.write(input)?;
        let input = writer.finish();
        let argument = [Object::Buffer(input)];
        let arguments = if input.is_empty() { &[] } else { &argument[..] };
        Device::new(self.node()).invoke(machine, host, &Self::INTERFACE, function, arguments)
    }
}
