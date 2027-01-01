// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Kinds of devices: every device the specification names, with the identifiers it goes by.

use crate::device::identity::identifier::Identifier;
use crate::foundation::error::Result;
use crate::machine::host::Host;
use crate::machine::query::Device;
use crate::machine::state::Machine;

macro_rules! kinds {
    ($($kind:ident = $identifiers:tt,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum DeviceKind {
            $($kind,)*
        }

        impl DeviceKind {
            pub const ALL: &'static [Self] = &[$(Self::$kind),*];

            #[must_use]
            pub const fn identifiers(self) -> &'static [&'static str] {
                match self {
                    $(Self::$kind => &$identifiers,)*
                }
            }
        }
    };
}

kinds! {
    PeripheralBus = ["PNP0A08", "PNP0A03"],
    Container = ["PNP0A05", "PNP0A06"],
    RealTimeClock = ["PNP0B00", "PNP0B01", "PNP0B02"],
    FixedHardware = ["PNP0C08"],
    EmbeddedController = ["PNP0C09"],
    Battery = ["PNP0C0A"],
    Fan = ["PNP0C0B"],
    PowerButton = ["PNP0C0C"],
    Lid = ["PNP0C0D"],
    SleepButton = ["PNP0C0E"],
    InterruptLink = ["PNP0C0F"],
    ErrorDevice = ["PNP0C33"],
    MemoryDevice = ["PNP0C80"],
    ControllerBus = ["ACPI0001", "ACPI0005"],
    SmartBattery = ["ACPI0002"],
    PowerSource = ["ACPI0003"],
    Module = ["ACPI0004"],
    EventBlock = ["ACPI0006"],
    Processor = ["ACPI0007"],
    LightSensor = ["ACPI0008"],
    InterruptController = ["ACPI0009", "ACPI000A", "ACPI000B"],
    ProcessorAggregator = ["ACPI000C"],
    PowerMeter = ["ACPI000D"],
    Clock = ["ACPI000E"],
    PresenceSensor = ["ACPI000F"],
    ProcessorContainer = ["ACPI0010"],
    DescribedButtons = ["ACPI0011"],
    PersistentRoot = ["ACPI0012"],
    GenericEventDevice = ["ACPI0013"],
    RadioCalibrator = ["ACPI0014"],
    SerialBusHost = ["ACPI0015"],
    ComputeLinkBridge = ["ACPI0016"],
    ComputeLinkRoot = ["ACPI0017"],
    AudioComposition = ["ACPI0018"],
    FirmwareInventory = ["ACPI0019"],
    MethodBus = ["SMBUS01"],
    ManagementController = ["IPI0001"],
}

impl DeviceKind {
    #[must_use]
    pub fn of(identifier: Identifier<'_>) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|kind| identifier.is_any_of(kind.identifiers()))
    }
}

impl Device {
    pub fn kind(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
    ) -> Result<Option<DeviceKind>> {
        self.identify(machine, host, DeviceKind::of)
    }
}
