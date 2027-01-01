// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the address spaces: configuration behind bridges, serial buses, pins and memory.

use acpi::bytecode::assembly::{Buffer, Package, Term};
use acpi::bytecode::attribute::{AccessAttribute, AccessType, UpdateRule};
use acpi::bytecode::field::FieldEntry::{self, Access, Connection, Descriptor, Gap};
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::Local;
use acpi::foundation::address::AddressSpace;
use acpi::foundation::identifier::CompressedIdentifier;
use acpi::machine::namespace::Node;
use acpi::machine::state::Machine;

use crate::machine::host::Simulator;
use crate::{
    Laboratory, compile, describe, flags, give, method, name, path, region, seal, store, trace,
    unit,
};

const PRESERVE: UpdateRule = UpdateRule::Preserve;

fn configuration_device(address: u64, inner: impl Term) -> impl Term {
    (
        name("_ADR", address),
        region("CONF", AddressSpace::PeripheralConfiguration, 0x40, 8),
        Operation::Field.of((
            "CONF",
            flags(AccessType::DoubleWord, false, PRESERVE),
            unit("REGA", 32),
        )),
        method("READ", 0, give(path("REGA"))),
        inner,
    )
}

fn accesses(laboratory: &Laboratory) -> Vec<&str> {
    let journal = laboratory
        .host
        .journal
        .iter()
        .filter(|entry| !entry.starts_with("loaded"));
    journal.map(String::as_str).collect()
}

#[test]
fn configuration_addresses_come_from_the_namespace() {
    let mut laboratory = Laboratory::new(Operation::Device.of((
        "\\_SB.PCI0",
        (
            name("_HID", CompressedIdentifier::parse("PNP0A08").unwrap()),
            name("_SEG", 1_u64),
            method("_BBN", 0, give(3_u64)),
            Operation::Device.of(("DEV0", configuration_device(0x001F_0002, ()))),
        ),
    )));
    laboratory.host.is_recording = true;
    assert_eq!(laboratory.call("\\_SB.PCI0.DEV0.READ", &[]), "0x0");
    assert_eq!(
        accesses(&laboratory),
        [
            "read Configuration { function: Function { segment: 1, bus: 3, device: 31, function: 2 }, \
            offset: 64 } DoubleWord = 0x0"
        ]
    );
}

#[test]
fn only_configuration_regions_look_for_their_function() {
    let (outcome, journal) = trace(
        "Device (DEV0) {
            Method (_ADR) {Debug = \"asked\" Return (0)}
            OperationRegion (REGI, SystemMemory, 0x1000, 8)
            Field (REGI, ByteAcc) {DATA, 8}
        }",
        "Return (\\DEV0.DATA)",
    );
    assert_eq!(outcome, "0x0");
    assert_eq!(journal, ["read Memory { address: 4096 } Byte = 0x0"]);
}

#[test]
fn bridges_lead_to_their_secondary_bus() {
    let mut laboratory = Laboratory::new(Operation::Device.of((
        "\\_SB.PCI0",
        (
            name("_HID", "ACPI0016"),
            name(
                "_CID",
                Package((CompressedIdentifier::parse("PNP0A03").unwrap(),)),
            ),
            Operation::Device.of((
                "BRDG",
                (
                    name("_ADR", 0x001C_0000_u64),
                    Operation::Device.of(("DEV0", configuration_device(0x0002_0001, ()))),
                ),
            )),
        ),
    )));
    let bridge = "Configuration { function: Function { segment: 0, bus: 0, device: 28, function: 0 }, offset: ";
    laboratory
        .host
        .registers
        .insert(format!("{bridge}14 }}"), 0x81);
    laboratory
        .host
        .registers
        .insert(format!("{bridge}25 }}"), 9);
    laboratory.host.is_recording = true;
    laboratory.call("\\_SB.PCI0.BRDG.DEV0.READ", &[]);
    assert_eq!(
        accesses(&laboratory)[2],
        "read Configuration { function: Function { segment: 0, bus: 9, device: 2, function: 1 }, \
            offset: 64 } DoubleWord = 0x0"
    );
}

fn configuration_accesses(body: &str) -> (String, Vec<String>) {
    let terms = "Device (PCI0) {
        Name (_HID, \"PNP0A08\")
        Device (BRDG) {
            Name (_ADR, 0x00010002)
            OperationRegion (REGI, PCI_Config, 0, 0x40)
            Field (REGI, ByteAcc, NoLock, Preserve) {
                Offset (0x0E), HEAD, 8, Offset (0x19), SECO, 8
            }
            Device (DEV0) {
                Name (_ADR, 0x00020003)
                OperationRegion (CONF, PCI_Config, 0, 8)
                Field (CONF, ByteAcc, NoLock, Preserve) {FLD0, 16, FLD1, 8}
                OperationRegion (BARR, PciBarTarget, 0x10, 0x100)
                Field (BARR, ByteAcc, NoLock, Preserve) {FLD2, 8}
            }
        }
    }";
    let (outcome, journal) = trace(terms, body);
    let accesses = journal.iter().map(|entry| {
        let words: Vec<_> = entry
            .split([' ', ',', '}'])
            .filter(|word| word.parse::<u32>().is_ok() || word.starts_with("0x"))
            .collect();
        let [_, bus, device, function, places @ .., value] = &words[..] else {
            panic!("{entry} is no access to a function");
        };
        let direction = entry.split(' ').next().unwrap();
        let place = places.join(" ");
        format!("{direction} {bus}:{device}.{function} {place} = {value}")
    });
    (outcome, accesses.collect())
}

#[test]
fn bridges_are_asked_before_every_transfer() {
    let (outcome, journal) = configuration_accesses(
        "\\PCI0.BRDG.HEAD = 0x81
        \\PCI0.BRDG.SECO = 5
        \\PCI0.BRDG.DEV0.FLD0 = 0x1234
        \\PCI0.BRDG.SECO = 6
        Local0 = \\PCI0.BRDG.DEV0.FLD0
        Return (\\PCI0.BRDG.DEV0.FLD2)",
    );
    assert_eq!(outcome, "0x0");
    assert_eq!(
        journal,
        [
            "write 0:1.2 14 = 0x81",
            "write 0:1.2 25 = 0x5",
            "read 0:1.2 14 = 0x81",
            "read 0:1.2 25 = 0x5",
            "write 5:2.3 0 = 0x34",
            "write 5:2.3 1 = 0x12",
            "write 0:1.2 25 = 0x6",
            "read 0:1.2 14 = 0x81",
            "read 0:1.2 25 = 0x6",
            "read 6:2.3 0 = 0x0",
            "read 6:2.3 1 = 0x0",
            "read 0:1.2 14 = 0x81",
            "read 0:1.2 25 = 0x6",
            "read 6:2.3 16 0 = 0x0",
        ]
    );
}

#[test]
fn nothing_answers_behind_a_closed_bridge() {
    let closed = [
        ("HEAD = 0xFF", vec!["read 0:1.2 14 = 0xFF"]),
        (
            "HEAD = 1",
            vec!["read 0:1.2 14 = 0x1", "read 0:1.2 25 = 0x0"],
        ),
        (
            "HEAD = 2",
            vec!["read 0:1.2 14 = 0x2", "read 0:1.2 25 = 0x0"],
        ),
    ];
    for (preparation, search) in closed {
        for (body, expected) in [
            ("Return (\\PCI0.BRDG.DEV0.FLD0)", "0xFFFF"),
            ("Return (\\PCI0.BRDG.DEV0.FLD2)", "0xFF"),
            ("\\PCI0.BRDG.DEV0.FLD1 = 7", "0x7"),
        ] {
            let body = format!("\\PCI0.BRDG.{preparation} {body}");
            let (outcome, journal) = configuration_accesses(&body);
            assert_eq!(outcome, expected, "{body}");
            assert_eq!(journal[1..], search, "{body}");
        }
    }
    let (outcome, _) = configuration_accesses(
        "\\PCI0.BRDG.HEAD = 1
        Local0 = \\PCI0.BRDG.DEV0.FLD0
        \\PCI0.BRDG.SECO = 1
        Return (Local0 - \\PCI0.BRDG.DEV0.FLD0)",
    );
    assert_eq!(outcome, "0xFFFF");
}

#[test]
fn devices_below_a_function_belong_to_it() {
    let (_, journal) = configuration_accesses(
        "Local0 = \\PCI0.BRDG.DEV0.FLD0
        Local0 = \\PCI0.BRDG.DEV0.FLD0
        \\PCI0.BRDG.DEV0.FLD2 = 1",
    );
    assert_eq!(
        journal,
        [
            "read 0:1.2 14 = 0x0",
            "read 0:1.2 0 = 0x0",
            "read 0:1.2 1 = 0x0",
            "read 0:1.2 0 = 0x0",
            "read 0:1.2 1 = 0x0",
            "read 0:1.2 14 = 0x0",
            "write 0:1.2 16 0 = 0x1",
        ]
    );
}

#[test]
fn addresses_are_searched_once() {
    let mut laboratory = Laboratory::new(Operation::Device.of((
        "\\_SB.PCI0",
        (
            name("_HID", CompressedIdentifier::parse("PNP0A03").unwrap()),
            Operation::Device.of((
                "DEV0",
                configuration_device(
                    0x0002_0000,
                    method("BOTH", 0, (store(1_u64, "REGA"), store(2_u64, "REGA"))),
                ),
            )),
        ),
    )));
    laboratory.host.is_recording = true;
    laboratory.call("\\_SB.PCI0.DEV0.BOTH", &[]);
    assert_eq!(accesses(&laboratory).len(), 2);
}

#[test]
fn devices_outside_every_host_bridge_use_the_first_bus() {
    let mut laboratory =
        Laboratory::new(Operation::Device.of(("DEV0", configuration_device(0x0002_0003, ()))));
    laboratory.host.is_recording = true;
    laboratory.call("DEV0.READ", &[]);
    assert_eq!(
        accesses(&laboratory),
        [
            "read Configuration { function: Function { segment: 0, bus: 0, device: 2, function: 3 }, \
            offset: 64 } DoubleWord = 0x0"
        ]
    );
}

#[test]
fn base_address_registers_keep_their_offset() {
    let mut laboratory = Laboratory::new((Operation::Device.of((
        "DEV0",
        (
            name("_ADR", 0x0002_0003_u64),
            region("BARR", AddressSpace::BaseAddressRegister, 0x10, 0x100),
            Operation::Field.of((
                "BARR",
                flags(AccessType::DoubleWord, false, PRESERVE),
                (Gap { bits: 0x20 * 8 }, unit("REGA", 32)),
            )),
            method("READ", 0, give(path("REGA"))),
        ),
    )),));
    laboratory.host.is_recording = true;
    laboratory.call("DEV0.READ", &[]);
    assert_eq!(
        accesses(&laboratory),
        [
            "read BaseAddressRegister { function: Function { segment: 0, bus: 0, device: 2, function: 3 }, \
            register: 16, offset: 32 } DoubleWord = 0x0"
        ]
    );
}

fn exchange(space: AddressSpace, entries: impl Term, body: impl Term) -> (String, Vec<String>) {
    let mut laboratory = Laboratory::new((
        name("LINK", Buffer(&[0x8E, 1, 2])),
        region("REGI", space, 0x100, 0x1000),
        Operation::Field.of(("REGI", flags(AccessType::Buffer, false, PRESERVE), entries)),
        method("MAIN", 0, body),
    ));
    let outcome = laboratory.call("MAIN", &[]);
    (outcome, laboratory.host.journal)
}

#[test]
fn serial_buses_exchange_whole_buffers() {
    let entries = (
        Connection(path("LINK")),
        Access {
            kind: AccessType::Buffer,
            attribute: AccessAttribute::Word,
            length: 0,
        },
        unit("FLD0", 8),
        Descriptor(&[7, 8]),
        Access {
            kind: AccessType::Buffer,
            attribute: AccessAttribute::Bytes,
            length: 5,
        },
        unit("FLD1", 8),
    );
    let (outcome, journal) = exchange(AddressSpace::GenericSerialBus, entries, give(path("FLD0")));
    assert_eq!(outcome, "Buffer([01, 01, 01, 01])");
    assert_eq!(
        journal,
        [
            "Read GenericSerialBus address 0x100 offset 0 bits 8 Word length 0 connection [142, 1, 2] \
            buffer [0, 0, 0, 0]"
        ]
    );
    let (_, journal) = exchange(
        AddressSpace::GenericSerialBus,
        entries,
        store(Buffer(&[0, 1, 2]), "FLD1"),
    );
    assert_eq!(
        journal,
        [
            "Write GenericSerialBus address 0x101 offset 1 bits 8 Bytes length 5 connection [7, 8] \
            buffer [0, 1, 2, 0, 0, 0, 0]"
        ]
    );
    let body = give(Operation::Store.of((Buffer(&[0, 1]), "FLD1")));
    let (outcome, _) = exchange(AddressSpace::GenericSerialBus, entries, body);
    assert_eq!(outcome, "Buffer([01, 02, 01, 01, 01, 01, 01])");
}

#[test]
fn exchange_buffers_have_their_protocol_size() {
    for (space, expected) in [
        (AddressSpace::SystemManagementBus, 34),
        (AddressSpace::IntelligentPlatformManagement, 66),
        (AddressSpace::PlatformRuntimeMechanism, 26),
        (AddressSpace::FixedHardware, 256),
    ] {
        let body = (
            store(path("FLD0"), Local(0)),
            give(Operation::SizeOf.of((Local(0),))),
        );
        let (outcome, _) = exchange(space, unit("FLD0", 8), body);
        assert_eq!(outcome, format!("{expected:#X}"), "{space:?}");
    }
}

#[test]
fn pins_count_from_their_connection() {
    let entries = (
        Connection(path("LINK")),
        unit("PIN0", 1),
        unit("PIN1", 2),
        Connection(path("LINK")),
        unit("PIN2", 1),
    );
    let run = |body| exchange(AddressSpace::GeneralPurposePins, entries, body);
    let (outcome, journal) = run(give(path("PIN1")));
    assert_eq!(outcome, "0x1");
    assert!(journal[0].starts_with("Read GeneralPurposePins address 0x101 offset 0 bits 2"));
    let (_, journal) = exchange(
        AddressSpace::GeneralPurposePins,
        entries,
        store(1_u64, "PIN2"),
    );
    assert!(journal[0].starts_with("Write GeneralPurposePins address 0x100 offset 0 bits 1"));
    assert!(journal[0].ends_with("buffer [1]"));
}

#[test]
fn communication_channels_share_one_memory() {
    let body = (
        store(0x11_u64, "FLD0"),
        store(0x22_u64, "FLD1"),
        give(Operation::Add.of((path("FLD0"), Operation::ShiftLeft.of((path("FLD1"), 8_u64))))),
    );
    let mut laboratory = Laboratory::new((
        region("REGI", AddressSpace::PlatformCommunicationsChannel, 5, 4),
        Operation::Field.of((
            "REGI",
            flags(AccessType::Byte, false, PRESERVE),
            (
                unit("FLD0", 8),
                unit("FLD1", 8),
                Gap { bits: 16 },
                unit("EVIL", 8),
            ),
        )),
        method("MAIN", 0, body),
        method("FAIL", 0, give(path("EVIL"))),
    ));
    assert_eq!(laboratory.call("MAIN", &[]), "0x2313");
    assert_eq!(
        laboratory.host.journal[0].split(" bits").next().unwrap(),
        "Write PlatformCommunicationsChannel address 0x5 offset 0"
    );
    assert_eq!(laboratory.call("FAIL", &[]), "IndexOutOfBounds");
}

#[test]
fn missing_connections_are_reported() {
    let entries: (FieldEntry<'_>, FieldEntry<'_>) = (Connection(path("GONE")), unit("PIN0", 1));
    let mut laboratory = Laboratory::new((
        region("REGI", AddressSpace::GeneralPurposePins, 0, 8),
        Operation::Field.of(("REGI", flags(AccessType::Byte, false, PRESERVE), entries)),
    ));
    laboratory.boot();
    assert_eq!(laboratory.host.faults[0].error, acpi::Error::UndefinedName);
}

fn journal(terms: &str, body: &str) -> Vec<String> {
    let mut laboratory = Laboratory::from_source(&format!("{terms} Method (MAIN) {{{body}}}"));
    laboratory.host.is_recording = true;
    laboratory.call("MAIN", &[]);
    accesses(&laboratory)
        .into_iter()
        .map(str::to_owned)
        .collect()
}

#[test]
fn narrow_spaces_are_accessed_byte_by_byte() {
    let fields = |space: &str| {
        format!(
            "OperationRegion (REGI, {space}, 0x10, 8)
            Field (REGI, DWordAcc, NoLock, Preserve) {{Offset (2), FLD0, 16}}"
        )
    };
    assert_eq!(
        journal(&fields("EmbeddedControl"), "FLD0 = 0x1234"),
        [
            "write EmbeddedController { address: 18 } Byte = 0x34",
            "write EmbeddedController { address: 19 } Byte = 0x12",
        ]
    );
    assert_eq!(
        journal(&fields("SystemCMOS"), "Local0 = FLD0"),
        [
            "read RealTimeClockMemory { address: 18 } Byte = 0x0",
            "read RealTimeClockMemory { address: 19 } Byte = 0x0",
        ]
    );
    assert_eq!(
        journal(&fields("SystemIO"), "FLD0 = 0x1234"),
        [
            "read Port { address: 16 } DoubleWord = 0x0",
            "write Port { address: 16 } DoubleWord = 0x12340000",
        ]
    );
}

#[test]
fn only_bridges_lead_to_another_bus() {
    let terms = |identifier: &str| {
        format!(
            "Device (PCI0) {{
                {identifier}
                Name (_BBN, 4)
                Device (MULT) {{
                    Name (_ADR, 0x00030000)
                    Device (DEV0) {{
                        Name (_ADR, 0x00020001)
                        OperationRegion (REGI, PCI_Config, 0, 8)
                        Field (REGI, WordAcc, NoLock, Preserve) {{FLD0, 16}}
                    }}
                }}
            }}"
        )
    };
    let body = "Local0 = \\PCI0.MULT.DEV0.FLD0";
    let location = |bus: u8, device: u8, function: u8, offset: u16| {
        format!(
            "read Configuration {{ function: Function {{ segment: 0, bus: {bus}, device: {device}, \
            function: {function} }}, offset: {offset} }}"
        )
    };
    for identifier in [
        "Name (_HID, EisaId (\"PNP0A08\"))",
        "Name (_HID, \"PNP0A03\")",
        "Name (_HID, Buffer () {1}) Name (_CID, \"PNP0A08\")",
        "Name (_CID, Package () {Buffer () {1}, 5, \"PNP0A03\"})",
        "Method (_HID) {Return (EisaId (\"PNP0A03\"))}",
    ] {
        assert_eq!(
            journal(&terms(identifier), body),
            [
                format!("{} Byte = 0x0", location(4, 3, 0, 14)),
                format!("{} Word = 0x0", location(4, 3, 0, 0)),
            ],
            "{identifier}"
        );
    }
    assert_eq!(
        journal(&terms("Name (_CID, Package () {Buffer () {1}, 5})"), body),
        [
            format!("{} Byte = 0x0", location(0, 3, 0, 14)),
            format!("{} Word = 0x0", location(0, 3, 0, 0)),
        ]
    );
}

#[test]
fn serial_buffers_follow_their_protocol() {
    let size = |attribute: &str| {
        let terms = format!(
            "Name (LINK, Buffer () {{0x8E, 1}})
            OperationRegion (REGI, GenericSerialBus, 0, 0x100)
            Field (REGI, BufferAcc, NoLock, Preserve) {{
                Connection (LINK), AccessAs (BufferAcc, {attribute}), FLD0, 8
            }}
            Method (GIVE) {{Return (FLD0)}}
            Method (MAIN) {{Return (SizeOf (GIVE ()))}}"
        );
        Laboratory::from_source(&terms).call("MAIN", &[])
    };
    for (attribute, expected) in [
        ("AttribQuick", 2),
        ("AttribSendReceive", 3),
        ("AttribByte", 3),
        ("AttribWord", 4),
        ("AttribProcessCall", 4),
        ("AttribBlock", 257),
        ("AttribBlockProcessCall", 257),
        ("AttribBytes (7)", 9),
        ("AttribRawBytes (6)", 8),
        ("AttribRawProcessBytes (5)", 7),
    ] {
        assert_eq!(size(attribute), format!("{expected:#X}"), "{attribute}");
    }
}

#[test]
fn fields_keep_their_region_alive() {
    let mut laboratory = Laboratory::from_source("Method (MAIN) {Return (FLD0)}");
    let (mut machine, host) = laboratory.boot();
    let region = "OperationRegion (\\REGI, PCC, 1, 8)";
    let fields = "Field (\\REGI, ByteAcc, NoLock, Preserve) {FLD0, 8}";
    let [region, fields] = [region, fields].map(|terms| seal(*b"SSDT", 2, &compile(terms)));
    let region = machine.load(host, &region).unwrap();
    machine.load(host, &fields).unwrap();
    let mut call =
        |machine: &mut Machine<'_>| describe(machine.call(host, Node::ROOT, "MAIN", &[]));
    assert_eq!(call(&mut machine), "0x0");
    machine.unload(&mut Simulator::default(), region).unwrap();
    machine.compact();
    assert_eq!(call(&mut machine), "0x0");
}

#[test]
fn host_bridges_have_a_function_of_their_own() {
    let terms = |address: &str| {
        format!(
            "Device (PCI0) {{
                Name (_HID, EisaId (\"PNP0A03\"))
                Name (_SEG, 1)
                Name (_BBN, 2)
                {address}
                OperationRegion (REGI, PCI_Config, 0x10, 8)
                Field (REGI, DWordAcc, NoLock, Preserve) {{FLD0, 32}}
                Device (DEV0) {{
                    OperationRegion (REGI, PCI_Config, 0x20, 8)
                    Field (REGI, DWordAcc, NoLock, Preserve) {{FLD0, 32}}
                }}
                Device (DEV1) {{
                    Name (_ADR, 0x00030001)
                    OperationRegion (REGI, PCI_Config, 0x30, 8)
                    Field (REGI, DWordAcc, NoLock, Preserve) {{FLD0, 32}}
                }}
            }}"
        )
    };
    let body = "Local0 = \\PCI0.FLD0 Local0 = \\PCI0.DEV0.FLD0 Local0 = \\PCI0.DEV1.FLD0";
    let location = |device: u8, function: u8, offset: u16| {
        format!(
            "read Configuration {{ function: Function {{ segment: 1, bus: 2, device: {device}, \
            function: {function} }}, offset: {offset} }} DoubleWord = 0x0"
        )
    };
    let last = location(3, 1, 0x30);
    let expected = [location(0, 0, 0x10), location(0, 0, 0x20), last.clone()];
    assert_eq!(journal(&terms(""), body), expected);
    let expected = [location(24, 0, 0x10), location(24, 0, 0x20), last];
    assert_eq!(journal(&terms("Name (_ADR, 0x00180000)"), body), expected);
}

#[test]
fn impossible_functions_are_refused() {
    let terms = "Device (DEV0) {
        Name (_ADR, 0x00200000)
        OperationRegion (REGI, PCI_Config, 0, 8)
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD0, 8}
        Method (MAIN) {Return (FLD0)}
    }";
    let outcome = Laboratory::from_source(terms).call("\\DEV0.MAIN", &[]);
    assert_eq!(outcome, "ValueOutOfRange");
}

#[test]
fn accesses_stay_inside_of_their_space() {
    let outcome = |region: &str, access: &str, offset: u32| {
        let terms = format!(
            "OperationRegion (REGI, {region})
            Field (REGI, {access}, NoLock, Preserve) {{Offset ({offset}), FLD0, 8}}
            Method (MAIN) {{FLD0 = 1 Return (FLD0)}}"
        );
        Laboratory::from_source(&terms).call("MAIN", &[])
    };
    for (region, access, offset, is_possible) in [
        ("SystemMemory, 0xFFFFFFFFFFFFFFF0, 8", "ByteAcc", 7, true),
        ("SystemMemory, 0xFFFFFFFFFFFFFFF0, 8", "QWordAcc", 7, true),
        ("SystemMemory, 0xFFFFFFFFFFFFFFFC, 3", "ByteAcc", 2, true),
        ("SystemMemory, 0xFFFFFFFFFFFFFFFC, 3", "DWordAcc", 0, true),
        ("SystemMemory, 0xFFFFFFFFFFFFFFFD, 3", "DWordAcc", 0, false),
        ("SystemMemory, 0xFFFFFFFFFFFFFFFF, 1", "ByteAcc", 0, true),
        ("SystemMemory, 0xFFFFFFFFFFFFFFFC, 8", "ByteAcc", 4, false),
        ("SystemIO, 0xFFFFFFFFFFFFFFFE, 1", "WordAcc", 0, true),
        ("SystemIO, 0xFFFFFFFFFFFFFFFF, 1", "WordAcc", 0, false),
        ("PCI_Config, 0, 0x1000", "DWordAcc", 0xFFF, true),
        ("PCI_Config, 0, 0x2000", "ByteAcc", 0xFFF, true),
        ("PCI_Config, 0, 0x2000", "ByteAcc", 0x1000, false),
        ("PCI_Config, 0xFFE, 0x1000", "DWordAcc", 0, false),
        ("PCI_Config, 0, 0x20000", "ByteAcc", 0x1_0000, false),
        ("SMBus, 0xFFFFFFFFFFFFFFFF, 2", "BufferAcc", 1, false),
    ] {
        let expected = if is_possible {
            "0x1"
        } else {
            "IndexOutOfBounds"
        };
        let outcome = outcome(region, access, offset);
        assert_eq!(outcome, expected, "{region} {access} {offset:#X}");
    }
}

fn function(bus: u8, device: u8, function: u8) -> String {
    format!(
        "read Configuration {{ function: Function {{ segment: 0, bus: {bus}, device: {device}, \
        function: {function} }}, offset: 0 }} Byte = 0x0"
    )
}

const CONFIGURATION: &str = "OperationRegion (CONF, PCI_Config, 0, 8)
    Field (CONF, ByteAcc, NoLock, Preserve) {FLD0, 8}";

#[test]
fn the_root_is_no_host_bridge() {
    let terms = format!(
        "Name (_HID, \"PNP0A08\")
        Name (_BBN, 9)
        Name (_ADR, 0x00050001)
        Device (DEV0) {{Name (_ADR, 0x00020003) {CONFIGURATION}}}
        {CONFIGURATION}"
    );
    let (_, journal) = trace(&terms, "Return (\\DEV0.FLD0)");
    assert_eq!(journal, [function(0, 2, 3)]);
    let (_, journal) = trace(&terms, "Return (FLD0)");
    assert_eq!(journal, [function(0, 0, 0)]);
}

#[test]
fn searches_start_at_the_region() {
    let terms = format!(
        "Device (PCI1) {{
            Name (_HID, \"PNP0A08\")
            Name (_BBN, 7)
            Device (DEV1) {{Name (_ADR, 0x00040000)}}
        }}
        Device (DEV0) {{Name (_ADR, 0x00020003) {CONFIGURATION}}}
        Method (WORK, 7) {{}}"
    );
    let device = "\\PCI1.DEV1";
    let devices = [device; 7].join(", ");
    let (_, journal) = trace(&terms, &format!("WORK ({devices}) Return (\\DEV0.FLD0)"));
    assert_eq!(journal, [function(0, 2, 3)]);
}

#[test]
fn containers_are_no_host_bridges() {
    let terms = |identifiers: &str| {
        format!(
            "Device (PCI0) {{
                Name (_HID, \"PNP0A08\")
                Name (_BBN, 4)
                Device (CONT) {{
                    {identifiers}
                    Name (_BBN, 6)
                    Device (DEV0) {{Name (_ADR, 0x00020001) {CONFIGURATION}}}
                }}
            }}"
        )
    };
    let body = "Return (\\PCI0.CONT.DEV0.FLD0)";
    for (identifiers, bus) in [
        ("Name (_HID, \"PNP0C02\")", 4),
        ("Name (_HID, \"PNP0C02\") Name (_CID, \"PNP0C01\")", 4),
        ("Name (_HID, 5) Name (_CID, Package () {6, \"PNP0A0\"})", 4),
        ("Name (_CID, Package () {\"PNP0A03\", \"PNP0C01\"})", 6),
        ("Name (_CID, Package () {\"PNP0C01\", \"PNP0A03\"})", 6),
    ] {
        let (_, journal) = trace(&terms(identifiers), body);
        assert_eq!(journal, [function(bus, 2, 1)], "{identifiers}");
    }
}

#[test]
fn devices_without_an_address_use_the_first_function_of_their_bus() {
    let terms = format!(
        "Device (PCI0) {{
            Name (_HID, \"PNP0A08\")
            Device (BRDG) {{
                Name (_ADR, 0x00010002)
                Device (DEV0) {{{CONFIGURATION}}}
            }}
        }}
        Method (MAIN) {{Return (\\PCI0.BRDG.DEV0.FLD0)}}"
    );
    let mut laboratory = Laboratory::from_source(&terms);
    let bridge = "Configuration { function: Function { segment: 0, bus: 0, device: 1, function: 2 }, offset: ";
    let registers = &mut laboratory.host.registers;
    registers.insert(format!("{bridge}14 }}"), 1);
    registers.insert(format!("{bridge}25 }}"), 5);
    laboratory.host.is_recording = true;
    laboratory.call("MAIN", &[]);
    assert_eq!(laboratory.host.journal[3], function(5, 0, 0));
}

#[test]
fn exchanges_carry_whatever_was_written() {
    let terms = |space: &str, bits: u32| {
        format!(
            "OperationRegion (REGI, {space}, 0x40, 0x100)
            Field (REGI, BufferAcc, NoLock, Preserve) {{
                Connection (RawDataBuffer () {{1}}), AccessAs (BufferAcc, AttribByte), FLD0, {bits}
            }}"
        )
    };
    let long = [9_u8; 40].map(|byte| byte.to_string()).join(", ");
    let sent = |space: &str, bits: u32, value: &str| {
        let (outcome, journal) = trace(&terms(space, bits), &format!("Return (FLD0 = {value})"));
        let buffer = journal[0].split("buffer ").nth(1).unwrap();
        (outcome, buffer.to_owned())
    };
    let (_, buffer) = sent("GenericSerialBus", 8, &format!("Buffer () {{{long}}}"));
    assert_eq!(buffer, format!("[{long}]"));
    let (_, buffer) = sent("GenericSerialBus", 8, "\"abcd\"");
    assert_eq!(buffer, "[97, 98, 99, 100]");
    let (_, buffer) = sent("GenericSerialBus", 8, "0x030201");
    assert_eq!(buffer, "[1, 2, 3]");
    let (outcome, buffer) = sent("GenericSerialBus", 8, "Buffer (0) {}");
    assert_eq!(
        (outcome.as_str(), buffer.as_str()),
        ("Buffer([01, 01, 01])", "[0, 0, 0]")
    );
    let (outcome, buffer) = sent("GeneralPurposeIo", 72, "5");
    assert_eq!(
        (outcome.as_str(), buffer.as_str()),
        ("0x5", "[5, 0, 0, 0, 0, 0, 0, 0, 0]")
    );
    let (outcome, buffer) = sent("GeneralPurposeIo", 1, "1");
    assert_eq!((outcome.as_str(), buffer.as_str()), ("0x1", "[1]"));
}

#[test]
fn hosts_judge_the_extent_of_exchanges() {
    for space in ["SMBus", "GenericSerialBus", "GeneralPurposeIo", "IPMI"] {
        let terms = format!(
            "OperationRegion (REGI, {space}, 0x40, 1)
            Field (REGI, BufferAcc, NoLock, Preserve) {{Offset (3), FLD0, 8}}"
        );
        let (_, journal) = trace(&terms, "Return (FLD0)");
        let distance = if space == "GeneralPurposeIo" { 24 } else { 3 };
        let expected = format!("address {:#X} ", 0x40 + distance);
        assert!(journal[0].contains(&expected), "{journal:?}");
    }
}

#[test]
fn many_pins_are_read_as_a_buffer() {
    let read = |revision, bits| {
        let mut laboratory = Laboratory::with_revision(
            revision,
            (
                region("REGI", AddressSpace::GeneralPurposePins, 0, 0x100),
                Operation::Field.of((
                    "REGI",
                    flags(AccessType::Byte, false, PRESERVE),
                    (Descriptor(&[1]), unit("PINS", bits)),
                )),
                method("MAIN", 0, give(path("PINS"))),
            ),
        );
        laboratory.call("MAIN", &[])
    };
    assert_eq!(read(2, 64), "0x101010101010101");
    assert_eq!(read(2, 65), "Buffer([01, 01, 01, 01, 01, 01, 01, 01, 01])");
    assert_eq!(read(1, 32), "0x1010101");
    assert_eq!(read(1, 33), "Buffer([01, 01, 01, 01, 01])");
}

#[test]
fn channels_know_what_was_written() {
    let terms = "OperationRegion (CHAN, PCC, 5, 6)
        Field (CHAN, ByteAcc, NoLock, Preserve) {, 16, FLD0, 12, FLD1, 20, FLD2, 1}";
    let (outcome, journal) = trace(terms, "Return (FLD0 = 0x123)");
    assert_eq!(outcome, "0x123");
    assert_eq!(
        journal,
        [
            "Write PlatformCommunicationsChannel address 0x5 offset 2 bits 12 Normal length 0 \
            connection [] buffer [0, 0, 35, 1, 0, 0]"
        ]
    );
    let (outcome, journal) = trace(terms, "FLD1 = 0xABCDE Return (FLD1)");
    assert_eq!(outcome, "0xACCEE");
    assert_eq!(
        journal,
        [
            "Write PlatformCommunicationsChannel address 0x5 offset 3 bits 20 Normal length 0 \
            connection [] buffer [0, 0, 0, 224, 205, 171]"
        ]
    );
    assert_eq!(trace(terms, "FLD2 = 1").0, "IndexOutOfBounds");
}

#[test]
fn searching_for_a_function_costs_its_way() {
    let search = |depth: usize| {
        let names: Vec<_> = (0..depth).map(|level| format!("T{level:03}")).collect();
        let opening = names
            .iter()
            .map(|name| format!("ThermalZone ({name}) {{"))
            .collect::<Vec<_>>()
            .concat();
        crate::price(&format!(
            "Device (DEV0) {{{opening} {CONFIGURATION} {} }}
            Method (MAIN) {{Return (\\DEV0.{}.FLD0)}}",
            "}".repeat(depth),
            names.join(".")
        ))
    };
    let difference = search(200) - search(100);
    assert!((500..600).contains(&difference), "{difference}");
    let identify = |count: usize| {
        let identifiers = vec!["1"; count].join(", ");
        crate::price(&format!(
            "Device (DEV0) {{
                Name (_CID, Package () {{{identifiers}}})
                {CONFIGURATION}
            }}
            Method (MAIN) {{Return (\\DEV0.FLD0)}}"
        ))
    };
    assert!(identify(200) > identify(1) + 190);
}
