// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that every keyword is encoded as the number that the specification assigns.

use crate::{compile, problems};

const KEYWORDS: [(&str, &str); 45] = [
    (
        "OperationRegion (ABCD, ?, 0, 1)",
        "SystemMemory=0 SystemIO=1 PCI_Config=2 EmbeddedControl=3 SMBus=4 SystemCMOS=5 PciBarTarget=6 IPMI=7 GeneralPurposeIo=8 GenericSerialBus=9 PCC=10 PlatformRtMechanism=11 FFixedHW=127",
    ),
    (
        "Field (ABCD, ?) {}",
        "AnyAcc=0 ByteAcc=1 WordAcc=2 DWordAcc=3 QWordAcc=4 BufferAcc=5",
    ),
    ("Field (ABCD, , ?) {}", "NoLock=0 Lock=1"),
    (
        "Field (ABCD, , , ?) {}",
        "Preserve=0 WriteAsOnes=1 WriteAsZeros=2",
    ),
    ("Method (ABCD, 0, ?) {}", "NotSerialized=0 Serialized=1"),
    (
        "External (ABCD, ?)",
        "UnknownObj=0 IntObj=1 StrObj=2 BuffObj=3 PkgObj=4 FieldUnitObj=5 DeviceObj=6 EventObj=7 MethodObj=8 MutexObj=9 OpRegionObj=10 PowerResObj=11 ProcessorObj=12 ThermalZoneObj=13 BuffFieldObj=14 DDBHandleObj=15",
    ),
    (
        "Return (Match (ABCD, ?, 0, 0, 0, 0))",
        "MTR=0 MEQ=1 MLE=2 MLT=3 MGE=4 MGT=5",
    ),
    (
        "Field (ABCD, BufferAcc) { AccessAs (BufferAcc, ?), EFGH, 8 }",
        "AttribQuick=2 AttribSendReceive=4 AttribByte=6 AttribWord=8 AttribBlock=10 AttribProcessCall=12 AttribBlockProcessCall=13 SMBQuick=2 SMBSendReceive=4 SMBByte=6 SMBWord=8 SMBBlock=10 SMBProcessCall=12 SMBBlockProcessCall=13",
    ),
    (
        "Return (ResourceTemplate () { WordIO (?, , , , , 0, 0, 0, 0, 1) })",
        "ResourceProducer=0 ResourceConsumer=1",
    ),
    (
        "Return (ResourceTemplate () { WordIO (, ?, , , , 0, 0, 0, 0, 1) })",
        "MinNotFixed=0 MinFixed=1",
    ),
    (
        "Return (ResourceTemplate () { WordIO (, , ?, , , 0, 0, 0, 0, 1) })",
        "MaxNotFixed=0 MaxFixed=1",
    ),
    (
        "Return (ResourceTemplate () { WordIO (, , , ?, , 0, 0, 0, 0, 1) })",
        "PosDecode=0 SubDecode=1",
    ),
    (
        "Return (ResourceTemplate () { WordIO (, , , , ?, 0, 0, 0, 0, 1) })",
        "NonISAOnlyRanges=1 ISAOnlyRanges=2 EntireRange=3",
    ),
    (
        "Return (ResourceTemplate () { WordIO (, , , , , 0, 0, 0, 0, 1, , , , ?) })",
        "TypeStatic=0 TypeTranslation=1",
    ),
    (
        "Return (ResourceTemplate () { WordIO (, , , , , 0, 0, 0, 0, 1, , , , , ?) })",
        "DenseTranslation=0 SparseTranslation=1",
    ),
    (
        "Return (ResourceTemplate () { DWordMemory (, , , , ?, ReadOnly, 0, 0, 0, 0, 1) })",
        "NonCacheable=0 Cacheable=1 WriteCombining=2 Prefetchable=3",
    ),
    (
        "Return (ResourceTemplate () { DWordMemory (, , , , , ?, 0, 0, 0, 0, 1) })",
        "ReadOnly=0 ReadWrite=1",
    ),
    (
        "Return (ResourceTemplate () { DWordMemory (, , , , , ReadOnly, 0, 0, 0, 0, 1, , , , ?) })",
        "AddressRangeMemory=0 AddressRangeReserved=1 AddressRangeACPI=2 AddressRangeNVS=3",
    ),
    (
        "Return (ResourceTemplate () { Interrupt (ResourceConsumer, ?, ActiveLow) {3} })",
        "Level=0 Edge=1",
    ),
    (
        "Return (ResourceTemplate () { GpioInt (Edge, ?, Shared, PullNone, , \"A\") {3} })",
        "ActiveHigh=0 ActiveLow=1 ActiveBoth=2",
    ),
    (
        "Return (ResourceTemplate () { GpioInt (Edge, ActiveLow, ?, PullNone, , \"A\") {3} })",
        "Exclusive=0 Shared=1 ExclusiveAndWake=2 SharedAndWake=3",
    ),
    (
        "Return (ResourceTemplate () { GpioIo (Shared, ?, , , , \"A\") {3} })",
        "PullDefault=0 PullUp=1 PullDown=2 PullNone=3",
    ),
    (
        "Return (ResourceTemplate () { GpioIo (Shared, PullNone, , , ?, \"A\") {3} })",
        "IoRestrictionNone=0 IoRestrictionInputOnly=1 IoRestrictionOutputOnly=2 IoRestrictionNoneAndPreserve=3",
    ),
    (
        "Return (ResourceTemplate () { DMA (?, NotBusMaster, Transfer8) {3} })",
        "Compatibility=0 TypeA=1 TypeB=2 TypeF=3",
    ),
    (
        "Return (ResourceTemplate () { DMA (TypeA, ?, Transfer8) {3} })",
        "NotBusMaster=0 BusMaster=1",
    ),
    (
        "Return (ResourceTemplate () { DMA (TypeA, NotBusMaster, ?) {3} })",
        "Transfer8=0 Transfer8_16=1 Transfer16=2",
    ),
    (
        "Return (ResourceTemplate () { FixedDMA (1, 2, ?) })",
        "Width8bit=0 Width16bit=1 Width32bit=2 Width64bit=3 Width128bit=4 Width256bit=5",
    ),
    (
        "Return (ResourceTemplate () { IO (?, 0, 0, 1, 1) })",
        "Decode10=0 Decode16=1",
    ),
    (
        "Return (ResourceTemplate () { I2CSerialBusV2 (1, ?, 100000, , \"A\") })",
        "ControllerInitiated=0 DeviceInitiated=1",
    ),
    (
        "Return (ResourceTemplate () { I2CSerialBusV2 (1, , 100000, ?, \"A\") })",
        "AddressingMode7Bit=0 AddressingMode10Bit=1",
    ),
    (
        "Return (ResourceTemplate () { SPISerialBusV2 (1, ?, , 8, , 9, ClockPolarityLow, ClockPhaseFirst, \"A\") })",
        "PolarityLow=0 PolarityHigh=1",
    ),
    (
        "Return (ResourceTemplate () { SPISerialBusV2 (1, , ?, 8, , 9, ClockPolarityLow, ClockPhaseFirst, \"A\") })",
        "FourWireMode=0 ThreeWireMode=1",
    ),
    (
        "Return (ResourceTemplate () { SPISerialBusV2 (1, , , 8, , 9, ?, ClockPhaseFirst, \"A\") })",
        "ClockPolarityLow=0 ClockPolarityHigh=1",
    ),
    (
        "Return (ResourceTemplate () { SPISerialBusV2 (1, , , 8, , 9, ClockPolarityLow, ?, \"A\") })",
        "ClockPhaseFirst=0 ClockPhaseSecond=1",
    ),
    (
        "Return (ResourceTemplate () { UARTSerialBusV2 (9600, ?, , 0, , , , 1, 1, \"A\") })",
        "DataBitsFive=0 DataBitsSix=1 DataBitsSeven=2 DataBitsEight=3 DataBitsNine=4",
    ),
    (
        "Return (ResourceTemplate () { UARTSerialBusV2 (9600, , ?, 0, , , , 1, 1, \"A\") })",
        "StopBitsZero=0 StopBitsOne=1 StopBitsOnePlusHalf=2 StopBitsTwo=3",
    ),
    (
        "Return (ResourceTemplate () { UARTSerialBusV2 (9600, , , 0, ?, , , 1, 1, \"A\") })",
        "LittleEndian=0 BigEndian=1",
    ),
    (
        "Return (ResourceTemplate () { UARTSerialBusV2 (9600, , , 0, , ?, , 1, 1, \"A\") })",
        "ParityTypeNone=0 ParityTypeEven=1 ParityTypeOdd=2 ParityTypeMark=3 ParityTypeSpace=4",
    ),
    (
        "Return (ResourceTemplate () { UARTSerialBusV2 (9600, , , 0, , , ?, 1, 1, \"A\") })",
        "FlowControlNone=0 FlowControlHardware=1 FlowControlXon=2",
    ),
    (
        "Return (ResourceTemplate () { ClockInput (1, 2, ?, Fixed) })",
        "Hz=0 KHz=1 MHz=2",
    ),
    (
        "Return (ResourceTemplate () { ClockInput (1, 2, Hz, ?) })",
        "Fixed=0 Variable=1",
    ),
    (
        "Return (ToPLD (PLD_Panel = ?))",
        "\"TOP\"=0 \"BOTTOM\"=1 \"LEFT\"=2 \"RIGHT\"=3 \"FRONT\"=4 \"BACK\"=5 \"UNKNOWN\"=6",
    ),
    (
        "Return (ToPLD (PLD_VerticalPosition = ?))",
        "\"UPPER\"=0 \"CENTER\"=1 \"LOWER\"=2",
    ),
    (
        "Return (ToPLD (PLD_HorizontalPosition = ?))",
        "\"LEFT\"=0 \"CENTER\"=1 \"RIGHT\"=2",
    ),
    (
        "Return (ToPLD (PLD_Shape = ?))",
        "\"ROUND\"=0 \"OVAL\"=1 \"SQUARE\"=2 \"VERTICALRECTANGLE\"=3 \"HORIZONTALRECTANGLE\"=4 \"VERTICALTRAPEZOID\"=5 \"HORIZONTALTRAPEZOID\"=6 \"UNKNOWN\"=7 \"CHAMFERED\"=8",
    ),
];

#[test]
fn keywords_are_numbers() {
    for (template, keywords) in KEYWORDS {
        let mut codes = Vec::new();
        for keyword in keywords.split(' ') {
            let (word, value) = keyword.split_once('=').unwrap();
            let expected = compile(&template.replace('?', value));
            for word in [String::from(word), word.to_uppercase(), word.to_lowercase()] {
                assert_eq!(compile(&template.replace('?', &word)), expected, "{word}");
            }
            if !word.starts_with("SMB") || template.starts_with("OperationRegion") {
                assert!(!codes.contains(&expected), "{word}");
                codes.push(expected);
            }
        }
    }
}

#[test]
fn attributes_with_a_length_are_numbers_too() {
    for (attribute, value) in [
        ("AttribBytes", 0x0B),
        ("AttribRawBytes", 0x0E),
        ("AttribRawProcessBytes", 0x0F),
    ] {
        let access = format!("AccessAs (BufferAcc, {attribute} (0x5A)), EFGH, 8");
        let code = compile(&format!("Field (ABCD, BufferAcc) {{ {access} }}"));
        assert_eq!(code[8..], *[&[3, 5, value, 0x5A][..], b"EFGH\x08"].concat());
    }
}

#[test]
fn keywords_have_a_place() {
    assert_eq!(compile("Return (MEQ)"), *b"\xA4MEQ_");
    assert_eq!(compile("Return (Edge)"), *b"\xA4EDGE");
    problems! {
        "Field (ABCD, Lock) {}" => NotConstant,
        "Field (ABCD, , AnyAcc) {}" => InvalidName,
        "Return (SystemMemory)" => InvalidName,
        "OperationRegion (ABCD, IntObj, 0, 1)" => InvalidName,
        "OperationRegion (ABCD, 256, 0, 1)" => ValueOutOfRange,
    }
}
