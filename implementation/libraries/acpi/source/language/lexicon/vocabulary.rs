// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The keywords that stand for values: every vocabulary lists its words and numbers.

pub(crate) type Vocabulary = &'static [(&'static str, u64)];

pub(crate) fn value(vocabulary: Vocabulary, word: &str) -> Option<u64> {
    let entry = vocabulary
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(word));
    entry.map(|(_, value)| *value)
}

pub(crate) fn word(vocabulary: Vocabulary, value: u64) -> Option<&'static str> {
    let entry = vocabulary.iter().find(|(_, number)| *number == value);
    entry.map(|(word, _)| *word)
}

macro_rules! vocabularies {
    ($($name:ident { $($word:ident = $value:literal,)* })*) => {
        $(pub(crate) const $name: Vocabulary = &[$((stringify!($word), $value),)*];)*
    };
}

vocabularies! {
    ACCESS_TYPES {
        AnyAcc = 0,
        ByteAcc = 1,
        WordAcc = 2,
        DWordAcc = 3,
        QWordAcc = 4,
        BufferAcc = 5,
    }
    LOCK_RULES {
        NoLock = 0,
        Lock = 1,
    }
    UPDATE_RULES {
        Preserve = 0,
        WriteAsOnes = 1,
        WriteAsZeros = 2,
    }
    SERIALIZATION_RULES {
        NotSerialized = 0,
        Serialized = 1,
    }
    REGION_SPACES {
        SystemMemory = 0x00,
        SystemIO = 0x01,
        PCI_Config = 0x02,
        EmbeddedControl = 0x03,
        SMBus = 0x04,
        SystemCMOS = 0x05,
        PciBarTarget = 0x06,
        IPMI = 0x07,
        GeneralPurposeIo = 0x08,
        GenericSerialBus = 0x09,
        PCC = 0x0A,
        PlatformRtMechanism = 0x0B,
        FFixedHW = 0x7F,
    }
    OBJECT_TYPES {
        UnknownObj = 0,
        IntObj = 1,
        StrObj = 2,
        BuffObj = 3,
        PkgObj = 4,
        FieldUnitObj = 5,
        DeviceObj = 6,
        EventObj = 7,
        MethodObj = 8,
        MutexObj = 9,
        OpRegionObj = 10,
        PowerResObj = 11,
        ProcessorObj = 12,
        ThermalZoneObj = 13,
        BuffFieldObj = 14,
        DDBHandleObj = 15,
    }
    MATCH_OPERATORS {
        MTR = 0,
        MEQ = 1,
        MLE = 2,
        MLT = 3,
        MGE = 4,
        MGT = 5,
    }
    ACCESS_ATTRIBUTES {
        AttribQuick = 0x02,
        AttribSendReceive = 0x04,
        AttribByte = 0x06,
        AttribWord = 0x08,
        AttribBlock = 0x0A,
        AttribBytes = 0x0B,
        AttribProcessCall = 0x0C,
        AttribBlockProcessCall = 0x0D,
        AttribRawBytes = 0x0E,
        AttribRawProcessBytes = 0x0F,
        SMBQuick = 0x02,
        SMBSendReceive = 0x04,
        SMBByte = 0x06,
        SMBWord = 0x08,
        SMBBlock = 0x0A,
        SMBProcessCall = 0x0C,
        SMBBlockProcessCall = 0x0D,
    }
    RESOURCE_USAGES {
        ResourceProducer = 0,
        ResourceConsumer = 1,
    }
    DECODE_TYPES {
        PosDecode = 0,
        SubDecode = 1,
    }
    MINIMUM_TYPES {
        MinNotFixed = 0,
        MinFixed = 1,
    }
    MAXIMUM_TYPES {
        MaxNotFixed = 0,
        MaxFixed = 1,
    }
    MEMORY_TYPES {
        NonCacheable = 0,
        Cacheable = 1,
        WriteCombining = 2,
        Prefetchable = 3,
    }
    ACCESS_RIGHTS {
        ReadOnly = 0,
        ReadWrite = 1,
    }
    MEMORY_USAGES {
        AddressRangeMemory = 0,
        AddressRangeReserved = 1,
        AddressRangeACPI = 2,
        AddressRangeNVS = 3,
    }
    PORT_COVERAGES {
        NonISAOnlyRanges = 1,
        ISAOnlyRanges = 2,
        EntireRange = 3,
    }
    TRANSLATIONS {
        TypeStatic = 0,
        TypeTranslation = 1,
    }
    DENSITIES {
        DenseTranslation = 0,
        SparseTranslation = 1,
    }
    TRIGGERS {
        Level = 0,
        Edge = 1,
    }
    POLARITIES {
        ActiveHigh = 0,
        ActiveLow = 1,
        ActiveBoth = 2,
    }
    SHARE_TYPES {
        Exclusive = 0,
        Shared = 1,
        ExclusiveAndWake = 2,
        SharedAndWake = 3,
    }
    CHANNEL_TIMINGS {
        Compatibility = 0,
        TypeA = 1,
        TypeB = 2,
        TypeF = 3,
    }
    BUS_MASTERS {
        NotBusMaster = 0,
        BusMaster = 1,
    }
    TRANSFER_SIZES {
        Transfer8 = 0,
        Transfer8_16 = 1,
        Transfer16 = 2,
    }
    CHANNEL_WIDTHS {
        Width8bit = 0,
        Width16bit = 1,
        Width32bit = 2,
        Width64bit = 3,
        Width128bit = 4,
        Width256bit = 5,
    }
    PORT_DECODES {
        Decode10 = 0,
        Decode16 = 1,
    }
    PIN_RESTRICTIONS {
        IoRestrictionNone = 0,
        IoRestrictionInputOnly = 1,
        IoRestrictionOutputOnly = 2,
        IoRestrictionNoneAndPreserve = 3,
    }
    PIN_PULLS {
        PullDefault = 0,
        PullUp = 1,
        PullDown = 2,
        PullNone = 3,
    }
    ADDRESSING_MODES {
        AddressingMode7Bit = 0,
        AddressingMode10Bit = 1,
    }
    INITIATORS {
        ControllerInitiated = 0,
        DeviceInitiated = 1,
    }
    WIRE_MODES {
        FourWireMode = 0,
        ThreeWireMode = 1,
    }
    SELECTION_POLARITIES {
        PolarityLow = 0,
        PolarityHigh = 1,
    }
    CLOCK_POLARITIES {
        ClockPolarityLow = 0,
        ClockPolarityHigh = 1,
    }
    CLOCK_PHASES {
        ClockPhaseFirst = 0,
        ClockPhaseSecond = 1,
    }
    DATA_BITS {
        DataBitsFive = 0,
        DataBitsSix = 1,
        DataBitsSeven = 2,
        DataBitsEight = 3,
        DataBitsNine = 4,
    }
    STOP_BITS {
        StopBitsZero = 0,
        StopBitsOne = 1,
        StopBitsOnePlusHalf = 2,
        StopBitsTwo = 3,
    }
    BYTE_ORDERS {
        LittleEndian = 0,
        BigEndian = 1,
    }
    PARITIES {
        ParityTypeNone = 0,
        ParityTypeEven = 1,
        ParityTypeOdd = 2,
        ParityTypeMark = 3,
        ParityTypeSpace = 4,
    }
    FLOW_CONTROLS {
        FlowControlNone = 0,
        FlowControlHardware = 1,
        FlowControlXon = 2,
    }
    FREQUENCY_SCALES {
        Hz = 0,
        KHz = 1,
        MHz = 2,
    }
    CLOCK_MODES {
        Fixed = 0,
        Variable = 1,
    }
    PANELS {
        TOP = 0,
        BOTTOM = 1,
        LEFT = 2,
        RIGHT = 3,
        FRONT = 4,
        BACK = 5,
        UNKNOWN = 6,
    }
    VERTICAL_POSITIONS {
        UPPER = 0,
        CENTER = 1,
        LOWER = 2,
    }
    HORIZONTAL_POSITIONS {
        LEFT = 0,
        CENTER = 1,
        RIGHT = 2,
    }
    SHAPES {
        ROUND = 0,
        OVAL = 1,
        SQUARE = 2,
        VERTICALRECTANGLE = 3,
        HORIZONTALRECTANGLE = 4,
        VERTICALTRAPEZOID = 5,
        HORIZONTALTRAPEZOID = 6,
        UNKNOWN = 7,
        CHAMFERED = 8,
    }
}
