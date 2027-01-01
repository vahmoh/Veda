// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The resource macros: one table tells where every argument lies in its descriptor.

use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{narrow, size};
use crate::foundation::name::Segment;
use crate::foundation::slice;
use crate::language::lexicon::literal::Characters;
use crate::language::lexicon::vocabulary::{
    ACCESS_RIGHTS, ADDRESSING_MODES, BUS_MASTERS, BYTE_ORDERS, CHANNEL_TIMINGS, CHANNEL_WIDTHS,
    CLOCK_MODES, CLOCK_PHASES, CLOCK_POLARITIES, DATA_BITS, DECODE_TYPES, DENSITIES, FLOW_CONTROLS,
    FREQUENCY_SCALES, INITIATORS, MAXIMUM_TYPES, MEMORY_TYPES, MEMORY_USAGES, MINIMUM_TYPES,
    PARITIES, PIN_PULLS, PIN_RESTRICTIONS, POLARITIES, PORT_COVERAGES, PORT_DECODES, REGION_SPACES,
    RESOURCE_USAGES, SELECTION_POLARITIES, SHARE_TYPES, STOP_BITS, TRANSFER_SIZES, TRANSLATIONS,
    TRIGGERS, Vocabulary, WIRE_MODES,
};

const LARGE: u8 = 0x80;
const END_OF_DEPENDENTS: u8 = 0x38;
const SMALL_LENGTH: u8 = 0x07;
const SMALL_HEADER: usize = 1;
const LARGE_HEADER: usize = 3;
const LONGEST_HEAD: usize = 56;

pub(crate) const MOST_FIELDS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Content {
    Number(Vocabulary),
    Copy(usize),
    Index,
    Source,
    Label,
    Vendor,
    Name,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Field {
    pub(crate) content: Content,
    pub(crate) default: Option<u64>,
    pub(crate) low: u32,
    pub(crate) width: u32,
    tag: Segment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum List {
    Absent,
    Lines { low: u32, width: u32 },
    Numbers { bytes: u8 },
    Descriptors,
}

#[derive(Clone, Copy, Debug)]
enum Section {
    Counted { count: usize },
    Pins { offset: usize },
    Text { offset: usize, is_label: bool },
    Vendor { offset: usize, length: usize },
    SerialData { length: usize },
    SerialSource,
    IndexedSource,
    Bytes,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Macro {
    pub(crate) word: &'static str,
    pub(crate) fields: &'static [Field],
    pub(crate) list: List,
    prototype: &'static [u8],
    length: usize,
    list_tag: Segment,
    tail: &'static [Section],
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Arguments<'data> {
    pub(crate) numbers: [u64; MOST_FIELDS],
    pub(crate) lines: u64,
    pub(crate) index: Option<u8>,
    pub(crate) source: Option<Characters<'data>>,
    pub(crate) label: Option<Characters<'data>>,
    pub(crate) vendor: &'data [u8],
    pub(crate) list: &'data [u8],
}

const UNTAGGED: Segment = Segment::literal(*b"____");

const fn segment(tag: &str) -> Segment {
    match tag.as_bytes().first_chunk() {
        Some(tag) => Segment::literal(*tag),
        None => UNTAGGED,
    }
}

const fn number(low: u32, width: u32, tag: &str) -> Field {
    choice(&[], low, width, tag)
}

const fn choice(vocabulary: Vocabulary, low: u32, width: u32, tag: &str) -> Field {
    Field {
        content: Content::Number(vocabulary),
        default: None,
        low,
        width,
        tag: segment(tag),
    }
}

const fn special(content: Content, low: u32, width: u32) -> Field {
    Field {
        content,
        default: None,
        low,
        width,
        tag: UNTAGGED,
    }
}

impl Field {
    const fn or(self, default: u64) -> Self {
        Self {
            default: Some(default),
            ..self
        }
    }
}

const fn usage(low: u32, default: u64) -> Field {
    choice(RESOURCE_USAGES, low, 1, "").or(default)
}

const fn sharing(low: u32, width: u32) -> Field {
    choice(SHARE_TYPES, low, width, "_SHR").or(0)
}

const NAME: Field = special(Content::Name, 0, 0);
const SOURCE: Field = special(Content::Source, 0, 0);
const LABEL: Field = special(Content::Label, 0, 0);
const INDEX: Field = special(Content::Index, 0, 8);
const VENDOR: Field = Field {
    tag: Segment::literal(*b"_VEN"),
    ..special(Content::Vendor, 0, 8)
};

const fn position(low: u32) -> Field {
    number(low, 8, "").or(0)
}

const fn macro_of(
    word: &'static str,
    prototype: &'static [u8],
    length: usize,
    fields: &'static [Field],
) -> Macro {
    Macro {
        word,
        fields,
        list: List::Absent,
        prototype,
        length,
        list_tag: UNTAGGED,
        tail: &[],
    }
}

impl Macro {
    const fn with(self, tail: &'static [Section]) -> Self {
        Self { tail, ..self }
    }

    const fn listing(self, list: List, tag: &str) -> Self {
        Self {
            list,
            list_tag: segment(tag),
            ..self
        }
    }

    const fn lines(self, width: u32, tag: &str) -> Self {
        self.listing(List::Lines { low: 8, width }, tag)
    }

    const fn pins(self) -> Self {
        self.listing(List::Numbers { bytes: 2 }, "_PIN")
    }
}

const fn text(offset: usize, is_label: bool) -> Section {
    Section::Text { offset, is_label }
}

const fn vendor(offset: usize) -> Section {
    Section::Vendor {
        offset,
        length: offset.saturating_add(2),
    }
}

macro_rules! addresses {
    ($input_output:literal $memory:literal $space:literal $tag:literal $length:literal
        [$granularity:literal $minimum:literal $maximum:literal $translation:literal $size:literal]
        $width:literal [$($prefix:literal)*] [$($middle:expr),*] [$($section:expr),*]) => {
        [
            macro_of($input_output, &[$tag, 0, 0, 1, 0, 0, $($prefix),*], $length, &[
                usage(32, 1),
                choice(MINIMUM_TYPES, 34, 1, "_MIF").or(0),
                choice(MAXIMUM_TYPES, 35, 1, "_MAF").or(0),
                choice(DECODE_TYPES, 33, 1, "_DEC").or(0),
                choice(PORT_COVERAGES, 40, 2, "_RNG").or(3),
                number($granularity, $width, "_GRA"),
                number($minimum, $width, "_MIN"),
                number($maximum, $width, "_MAX"),
                number($translation, $width, "_TRA"),
                number($size, $width, "_LEN"),
                $($middle,)*
                NAME,
                choice(TRANSLATIONS, 44, 1, "_TTP").or(0),
                choice(DENSITIES, 45, 1, "_TRS").or(0),
            ]).with(&[$($section),*]),
            macro_of($memory, &[$tag, 0, 0, 0, 0, 0, $($prefix),*], $length, &[
                usage(32, 1),
                choice(DECODE_TYPES, 33, 1, "_DEC").or(0),
                choice(MINIMUM_TYPES, 34, 1, "_MIF").or(0),
                choice(MAXIMUM_TYPES, 35, 1, "_MAF").or(0),
                choice(MEMORY_TYPES, 41, 2, "_MEM").or(0),
                choice(ACCESS_RIGHTS, 40, 1, "_RW_").or(1),
                number($granularity, $width, "_GRA"),
                number($minimum, $width, "_MIN"),
                number($maximum, $width, "_MAX"),
                number($translation, $width, "_TRA"),
                number($size, $width, "_LEN"),
                $($middle,)*
                NAME,
                choice(MEMORY_USAGES, 43, 2, "_MTP").or(0),
                choice(TRANSLATIONS, 45, 1, "_TTP").or(0),
            ]).with(&[$($section),*]),
            macro_of($space, &[$tag, 0, 0, 0, 0, 0, $($prefix),*], $length, &[
                number(24, 8, ""),
                usage(32, 1),
                choice(DECODE_TYPES, 33, 1, "_DEC").or(0),
                choice(MINIMUM_TYPES, 34, 1, "_MIF").or(0),
                choice(MAXIMUM_TYPES, 35, 1, "_MAF").or(0),
                number(40, 8, ""),
                number($granularity, $width, "_GRA"),
                number($minimum, $width, "_MIN"),
                number($maximum, $width, "_MAX"),
                number($translation, $width, "_TRA"),
                number($size, $width, "_LEN"),
                $($middle,)*
                NAME,
            ]).with(&[$($section),*]),
        ]
    };
}

const CHANNEL_FIELDS: &[Field] = &[
    number(80, 32, "_MIN"),
    INDEX,
    SOURCE,
    NAME,
    special(Content::Copy(0), 112, 32),
];

const fn subspace(word: &'static str) -> Macro {
    let prototype = &[
        0x87, 0, 0, 0x0A, 0x0C, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1,
    ];
    macro_of(word, prototype, 26, CHANNEL_FIELDS).with(&[Section::IndexedSource])
}

macro_rules! serial {
    ($word:literal $revision:literal $kind:literal $length:literal $data:literal
        [$($field:expr),*] [$($sharing:expr),*]) => {
        macro_of(
            $word,
            &[0x8E, 0, 0, $revision, 0, $kind, 0, 0, 0, 1, $data],
            $length,
            &[$($field,)* SOURCE, position(32), usage(49, 1), NAME, $($sharing,)* VENDOR],
        )
        .with(&[Section::SerialData { length: 10 }, Section::SerialSource])
    };
    ($first:literal $second:literal $kind:literal $length:literal $data:literal
        [$($field:expr),*]) => {
        [
            serial!($first 1 $kind $length $data [$($field),*] []),
            serial!($second 2 $kind $length $data [$($field),*] [sharing(50, 1)]),
        ]
    };
}

const GROUPS: &[&[Macro]] = &[
    &[
        macro_of("IRQNoFlags", &[0x20], 3, &[NAME]).lines(16, "_INT"),
        macro_of(
            "IRQ",
            &[0x20],
            4,
            &[
                choice(TRIGGERS, 24, 1, "_HE_"),
                choice(POLARITIES, 27, 1, "_LL_"),
                sharing(28, 2),
                NAME,
            ],
        )
        .lines(16, "_INT"),
        macro_of(
            "DMA",
            &[0x28],
            3,
            &[
                choice(CHANNEL_TIMINGS, 21, 2, "_TYP"),
                choice(BUS_MASTERS, 18, 1, "_BM_").or(1),
                choice(TRANSFER_SIZES, 16, 2, "_SIZ"),
                NAME,
            ],
        )
        .lines(8, "_DMA"),
        macro_of("StartDependentFnNoPri", &[0x30], 1, &[]).listing(List::Descriptors, ""),
        macro_of(
            "StartDependentFn",
            &[0x30],
            2,
            &[number(8, 2, ""), number(10, 2, "")],
        )
        .listing(List::Descriptors, ""),
        macro_of("EndDependentFn", &[END_OF_DEPENDENTS], 1, &[]),
        macro_of(
            "IO",
            &[0x40],
            8,
            &[
                choice(PORT_DECODES, 8, 1, "_DEC"),
                number(16, 16, "_MIN"),
                number(32, 16, "_MAX"),
                number(48, 8, "_ALN"),
                number(56, 8, "_LEN"),
                NAME,
            ],
        ),
        macro_of(
            "FixedIO",
            &[0x48],
            4,
            &[number(8, 16, "_BAS"), number(24, 8, "_LEN"), NAME],
        ),
        macro_of(
            "FixedDMA",
            &[0x50],
            6,
            &[
                number(8, 16, "_DMA"),
                number(24, 16, "_TYP"),
                choice(CHANNEL_WIDTHS, 40, 8, "_SIZ").or(2),
                NAME,
            ],
        ),
        macro_of("VendorShort", &[0x70], 1, &[NAME])
            .listing(List::Numbers { bytes: 1 }, "")
            .with(&[Section::Bytes]),
        macro_of(
            "Memory24",
            &[0x81],
            12,
            &[
                choice(ACCESS_RIGHTS, 24, 1, "_RW_").or(1),
                number(32, 16, "_MIN"),
                number(48, 16, "_MAX"),
                number(64, 16, "_ALN"),
                number(80, 16, "_LEN"),
                NAME,
            ],
        ),
        macro_of(
            "Register",
            &[0x82],
            15,
            &[
                choice(REGION_SPACES, 24, 8, "_ASI"),
                number(32, 8, "_RBW"),
                number(40, 8, "_RBO"),
                number(56, 64, "_ADR"),
                number(48, 8, "_ASZ").or(0),
                NAME,
            ],
        ),
        macro_of("VendorLong", &[0x84], 3, &[NAME])
            .listing(List::Numbers { bytes: 1 }, "")
            .with(&[Section::Bytes]),
        macro_of(
            "Memory32",
            &[0x85],
            20,
            &[
                choice(ACCESS_RIGHTS, 24, 1, "_RW_").or(1),
                number(32, 32, "_MIN"),
                number(64, 32, "_MAX"),
                number(96, 32, "_ALN"),
                number(128, 32, "_LEN"),
                NAME,
            ],
        ),
        macro_of(
            "Memory32Fixed",
            &[0x86],
            12,
            &[
                choice(ACCESS_RIGHTS, 24, 1, "_RW_").or(1),
                number(32, 32, "_BAS"),
                number(64, 32, "_LEN"),
                NAME,
            ],
        ),
        macro_of(
            "Interrupt",
            &[0x89],
            5,
            &[
                usage(24, 1),
                choice(TRIGGERS, 25, 1, "_HE_"),
                choice(POLARITIES, 26, 1, "_LL_"),
                sharing(27, 2),
                INDEX,
                SOURCE,
                NAME,
            ],
        )
        .listing(List::Numbers { bytes: 4 }, "_INT")
        .with(&[Section::Counted { count: 4 }, Section::IndexedSource]),
        macro_of(
            "WordBusNumber",
            &[0x88, 0, 0, 2],
            16,
            &[
                usage(32, 1),
                choice(MINIMUM_TYPES, 34, 1, "_MIF").or(0),
                choice(MAXIMUM_TYPES, 35, 1, "_MAF").or(0),
                choice(DECODE_TYPES, 33, 1, "_DEC").or(0),
                number(48, 16, "_GRA"),
                number(64, 16, "_MIN"),
                number(80, 16, "_MAX"),
                number(96, 16, "_TRA"),
                number(112, 16, "_LEN"),
                INDEX,
                SOURCE,
                NAME,
            ],
        )
        .with(&[Section::IndexedSource]),
        subspace("DWordPCC"),
        subspace("WordPCC"),
        subspace("QWordPCC"),
    ],
    &addresses!("WordIO" "WordMemory" "WordSpace" 0x88 16 [48 64 80 96 112] 16
        [] [INDEX, SOURCE] [Section::IndexedSource]),
    &addresses!("DWordIO" "DWordMemory" "DWordSpace" 0x87 26 [48 80 112 144 176] 32
        [] [INDEX, SOURCE] [Section::IndexedSource]),
    &addresses!("QWordIO" "QWordMemory" "QWordSpace" 0x8A 46 [48 112 176 240 304] 64
        [] [INDEX, SOURCE] [Section::IndexedSource]),
    &addresses!("ExtendedIO" "ExtendedMemory" "ExtendedSpace" 0x8B 56 [64 128 192 256 320] 64
        [1 0] [number(384, 64, "_ATT").or(0)] []),
    &[
        macro_of(
            "GpioInt",
            &[0x8C, 0, 0, 1, 0],
            23,
            &[
                choice(TRIGGERS, 56, 1, "_MOD"),
                choice(POLARITIES, 57, 2, "_POL"),
                sharing(59, 2),
                choice(PIN_PULLS, 72, 8, "_PPI"),
                number(96, 16, "_DBT").or(0),
                SOURCE,
                position(128),
                usage(40, 1),
                NAME,
                VENDOR,
            ],
        )
        .pins()
        .with(&[Section::Pins { offset: 14 }, text(17, false), vendor(19)]),
        macro_of(
            "GpioIO",
            &[0x8C, 0, 0, 1, 1],
            23,
            &[
                sharing(59, 2),
                choice(PIN_PULLS, 72, 8, "_PPI"),
                number(96, 16, "_DBT").or(0),
                number(80, 16, "_DRS").or(0),
                choice(PIN_RESTRICTIONS, 56, 2, "_IOR").or(0),
                SOURCE,
                position(128),
                usage(40, 1),
                NAME,
                VENDOR,
            ],
        )
        .pins()
        .with(&[Section::Pins { offset: 14 }, text(17, false), vendor(19)]),
        macro_of(
            "PinFunction",
            &[0x8D, 0, 0, 1],
            18,
            &[
                sharing(32, 1),
                choice(PIN_PULLS, 48, 8, "_PPI"),
                number(56, 16, "_FUN"),
                SOURCE,
                position(88),
                choice(RESOURCE_USAGES, 0, 0, "").or(0),
                NAME,
                VENDOR,
            ],
        )
        .pins()
        .with(&[Section::Pins { offset: 9 }, text(12, false), vendor(14)]),
        macro_of(
            "PinConfig",
            &[0x8F, 0, 0, 1],
            20,
            &[
                sharing(32, 1),
                number(48, 8, "_TYP"),
                number(56, 32, "_VAL"),
                SOURCE,
                position(104),
                usage(33, 1),
                NAME,
                VENDOR,
            ],
        )
        .pins()
        .with(&[Section::Pins { offset: 11 }, text(14, false), vendor(16)]),
        macro_of(
            "PinGroup",
            &[0x90, 0, 0, 1],
            14,
            &[LABEL, usage(32, 0), NAME, VENDOR],
        )
        .pins()
        .with(&[Section::Pins { offset: 6 }, text(8, true), vendor(10)]),
        macro_of(
            "PinGroupFunction",
            &[0x91, 0, 0, 1],
            17,
            &[
                sharing(32, 1),
                number(48, 16, "_FUN"),
                SOURCE,
                position(64),
                LABEL,
                usage(33, 1),
                NAME,
                VENDOR,
            ],
        )
        .with(&[text(9, false), text(11, true), vendor(13)]),
        macro_of(
            "PinGroupConfig",
            &[0x92, 0, 0, 1],
            20,
            &[
                sharing(32, 1),
                number(48, 8, "_TYP"),
                number(56, 32, "_VAL"),
                SOURCE,
                position(88),
                LABEL,
                usage(33, 1),
                NAME,
                VENDOR,
            ],
        )
        .with(&[text(12, false), text(14, true), vendor(16)]),
        macro_of(
            "ClockInput",
            &[0x93, 0, 0, 1],
            12,
            &[
                number(64, 32, "_FQN"),
                number(48, 16, "_FQD"),
                choice(FREQUENCY_SCALES, 33, 2, ""),
                choice(CLOCK_MODES, 32, 1, ""),
                SOURCE,
                INDEX,
            ],
        )
        .with(&[Section::IndexedSource]),
        serial!("CSI2Bus" 1 4 12 0 [
            choice(INITIATORS, 48, 1, "_SLV").or(0),
            number(56, 2, "_PHY"),
            number(58, 6, "_PRT").or(0)
        ] []),
    ],
    &serial!("I2CSerialBus" "I2CSerialBusV2" 1 18 6 [
        number(128, 16, "_ADR"),
        choice(INITIATORS, 48, 1, "_SLV").or(0),
        number(96, 32, "_SPE"),
        choice(ADDRESSING_MODES, 56, 1, "_MOD").or(0)
    ]),
    &serial!("SPISerialBus" "SPISerialBusV2" 2 21 9 [
        number(152, 16, "_ADR"),
        choice(SELECTION_POLARITIES, 57, 1, "_DPL").or(0),
        choice(WIRE_MODES, 56, 1, "_MOD").or(0),
        number(128, 8, "_LEN"),
        choice(INITIATORS, 48, 1, "_SLV").or(0),
        number(96, 32, "_SPE"),
        choice(CLOCK_POLARITIES, 144, 8, "_POL"),
        choice(CLOCK_PHASES, 136, 8, "_PHA")
    ]),
    &serial!("UARTSerialBus" "UARTSerialBusV2" 3 22 10 [
        number(96, 32, "_SPE"),
        choice(DATA_BITS, 60, 3, "_LEN").or(3),
        choice(STOP_BITS, 58, 2, "_STB").or(1),
        number(168, 8, "_LIN"),
        choice(BYTE_ORDERS, 63, 1, "_END").or(0),
        choice(PARITIES, 160, 8, "_PAR").or(0),
        choice(FLOW_CONTROLS, 56, 2, "_FLC").or(0),
        number(128, 16, "_RXL"),
        number(144, 16, "_TXL")
    ]),
];

fn macros() -> impl Iterator<Item = &'static Macro> {
    GROUPS.iter().copied().flatten()
}

pub(crate) fn macro_at(index: u16) -> Option<&'static Macro> {
    macros().nth(index.into())
}

pub(crate) fn find(word: &str) -> Option<(u16, &'static Macro)> {
    (0..)
        .zip(macros())
        .find(|(_, candidate)| candidate.word.eq_ignore_ascii_case(word))
}

pub(crate) fn recognize(descriptor: &[u8]) -> Option<(&'static Macro, Arguments<'_>)> {
    macros().find_map(|candidate| {
        let arguments = candidate.extract(descriptor)?;
        let mut expected = descriptor;
        candidate
            .assemble(&arguments, |bytes| {
                let rest = expected.strip_prefix(bytes);
                expected = rest.ok_or(Error::InvalidInstruction)?;
                Ok(())
            })
            .ok()?;
        expected.is_empty().then_some((candidate, arguments))
    })
}

pub(crate) fn is_tag(name: Segment) -> bool {
    let has_tag = |entry: &Macro| {
        entry.list_tag == name || entry.fields.iter().any(|field| field.tag == name)
    };
    name != UNTAGGED && macros().any(has_tag)
}

pub(crate) fn is_end_of_dependents(descriptor: &[u8]) -> bool {
    descriptor.first() == Some(&END_OF_DEPENDENTS)
}

pub(crate) fn insert(bytes: &mut [u8], low: u32, width: u32, value: u64) {
    for bit in 0..width {
        let position = low.saturating_add(bit);
        let byte = bytes.get_mut(size(position / u8::BITS));
        if let Some(byte) = byte.filter(|_| value.wrapping_shr(bit) & 1 != 0) {
            *byte |= 1_u8.wrapping_shl(position % u8::BITS);
        }
    }
}

pub(crate) fn extract(bytes: &[u8], low: u32, width: u32) -> u64 {
    (0..width).rev().fold(0, |value, bit| {
        let position = low.saturating_add(bit);
        let byte = bytes.get(size(position / u8::BITS)).copied();
        let bit = byte.unwrap_or_default().wrapping_shr(position % u8::BITS) & 1;
        value.wrapping_shl(1) | u64::from(bit)
    })
}

fn insert_length(bytes: &mut [u8], position: usize, width: usize, length: usize) -> Result<()> {
    let value = length.to_le_bytes();
    let (written, excess) = value.split_at_checked(width).unwrap_or_default();
    if excess.iter().any(|byte| *byte != 0) {
        return Err(Error::ValueOutOfRange);
    }
    slice::copy(written, bytes.get_mut(position..).unwrap_or_default());
    Ok(())
}

fn extract_length(bytes: &[u8], position: usize) -> usize {
    let field = bytes.get(position..).and_then(<[u8]>::first_chunk);
    field.map_or(0, |field| u16::from_le_bytes(*field).into())
}

fn terminated(text: Option<&Characters<'_>>) -> usize {
    text.map_or(0, |text| text.clone().count().saturating_add(1))
}

impl Section {
    fn length(self, arguments: &Arguments<'_>) -> usize {
        match self {
            Self::Counted { .. } | Self::Pins { .. } | Self::Bytes => arguments.list.len(),
            Self::Text { is_label: true, .. } => terminated(arguments.label.as_ref()),
            Self::Text { .. } | Self::SerialSource => terminated(arguments.source.as_ref()),
            Self::Vendor { .. } | Self::SerialData { .. } => arguments.vendor.len(),
            Self::IndexedSource => {
                let index = usize::from(arguments.index.is_some());
                terminated(arguments.source.as_ref()).saturating_add(index)
            }
        }
    }

    fn describe(self, head: &mut [u8], start: usize, length: usize) -> Result<()> {
        match self {
            Self::Counted { count } => insert_length(head, count, 1, length / 4),
            Self::Pins { offset } | Self::Text { offset, .. } => {
                insert_length(head, offset, 2, start)
            }
            Self::Vendor {
                offset,
                length: position,
            } => {
                insert_length(head, offset, 2, start)?;
                insert_length(head, position, 2, length)
            }
            Self::SerialData { length: position } => {
                let content = extract_length(head, position).saturating_add(length);
                insert_length(head, position, 2, content)
            }
            Self::SerialSource | Self::IndexedSource | Self::Bytes => Ok(()),
        }
    }

    fn offset(self, descriptor: &[u8]) -> Option<usize> {
        match self {
            Self::Pins { offset } | Self::Text { offset, .. } | Self::Vendor { offset, .. } => {
                Some(extract_length(descriptor, offset))
            }
            _ => None,
        }
    }
}

fn put_text(
    text: Option<&Characters<'_>>,
    put: &mut impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let Some(characters) = text else {
        return Ok(());
    };
    let mut characters = characters.clone();
    characters.try_for_each(|character| put(&[character]))?;
    put(&[0])
}

impl Macro {
    const fn header(&self) -> usize {
        match self.prototype {
            [tag, ..] if *tag & LARGE != 0 => LARGE_HEADER,
            _ => SMALL_HEADER,
        }
    }

    pub(crate) fn assemble(
        &self,
        arguments: &Arguments<'_>,
        mut put: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let mut memory: [u8; LONGEST_HEAD] = slice::padded(self.prototype);
        let head = memory.get_mut(..self.length).unwrap_or_default();
        for (field, number) in self.fields.iter().zip(arguments.numbers) {
            let value = match field.content {
                Content::Number(_) => number,
                Content::Copy(source) => arguments.numbers.get(source).copied().unwrap_or_default(),
                _ => 0,
            };
            insert(head, field.low, field.width, value);
        }
        if let List::Lines { low, width } = self.list {
            insert(head, low, width, arguments.lines);
        }
        let mut end = self.length;
        for section in self.tail {
            let length = section.length(arguments);
            section.describe(head, end, length)?;
            end = end.saturating_add(length);
        }
        let content = end.saturating_sub(self.header());
        if self.header() == LARGE_HEADER {
            insert_length(head, SMALL_HEADER, 2, content)?;
        } else if content > SMALL_LENGTH.into() {
            return Err(Error::ValueOutOfRange);
        } else {
            insert(head, 0, 3, content.try_into().unwrap_or_default());
        }
        put(head)?;
        self.tail.iter().try_for_each(|section| match section {
            Section::Counted { .. } | Section::Pins { .. } | Section::Bytes => put(arguments.list),
            Section::Text { is_label: true, .. } => put_text(arguments.label.as_ref(), &mut put),
            Section::Text { .. } | Section::SerialSource => {
                put_text(arguments.source.as_ref(), &mut put)
            }
            Section::Vendor { .. } | Section::SerialData { .. } => put(arguments.vendor),
            Section::IndexedSource => {
                if let Some(index) = arguments.index {
                    put(&[index])?;
                }
                put_text(arguments.source.as_ref(), &mut put)
            }
        })
    }

    fn extract<'data>(&self, descriptor: &'data [u8]) -> Option<Arguments<'data>> {
        let mask = if self.header() == LARGE_HEADER {
            u8::MAX
        } else {
            !SMALL_LENGTH
        };
        let is_candidate = descriptor.first()? & mask == *self.prototype.first()?;
        let (head, mut rest) = descriptor
            .split_at_checked(self.length)
            .filter(|_| is_candidate)?;
        let mut arguments = Arguments::default();
        for (field, number) in self.fields.iter().zip(&mut arguments.numbers) {
            *number = extract(head, field.low, field.width);
        }
        if let List::Lines { low, width } = self.list {
            arguments.lines = extract(head, low, width);
        }
        let followers = self.tail.iter().skip(1).map(Some).chain([None]);
        for (section, follower) in self.tail.iter().zip(followers) {
            let distance = section
                .offset(head)
                .zip(follower.and_then(|follower| follower.offset(head)))
                .map(|(start, end)| end.saturating_sub(start));
            let length = match section {
                Section::Counted { count } => {
                    usize::from(head.get(*count).copied().unwrap_or_default()).saturating_mul(4)
                }
                Section::SerialData { length } => {
                    let fixed = self.prototype.get(*length).copied().unwrap_or_default();
                    extract_length(head, *length).checked_sub(fixed.into())?
                }
                _ => distance.unwrap_or(rest.len()),
            };
            let (part, following) = rest.split_at_checked(length)?;
            rest = following;
            match section {
                Section::Counted { .. } | Section::Pins { .. } | Section::Bytes => {
                    arguments.list = part;
                }
                Section::Text { is_label: true, .. } => arguments.label = read_text(part),
                Section::Text { .. } | Section::SerialSource => arguments.source = read_text(part),
                Section::Vendor { .. } | Section::SerialData { .. } => arguments.vendor = part,
                Section::IndexedSource => {
                    if let Some((index, text)) = part.split_first() {
                        arguments.index = Some(*index);
                        arguments.source = read_text(text);
                    }
                }
            }
        }
        let is_whole = match self.list {
            List::Numbers { bytes } => arguments.list.len().is_multiple_of(bytes.into()),
            _ => true,
        };
        is_whole.then_some(arguments)
    }

    pub(crate) fn locate(&self, descriptor: &[u8], tag: Segment) -> Option<(u32, u32)> {
        if tag == UNTAGGED {
            return None;
        }
        let bits = |position: usize| narrow(position).saturating_mul(8);
        if tag == self.list_tag {
            return match self.list {
                List::Lines { low, width } => Some((low, width)),
                List::Numbers { bytes } => Some((bits(self.length), bits(bytes.into()))),
                _ => None,
            };
        }
        let field = self.fields.iter().find(|field| field.tag == tag)?;
        if field.content != Content::Vendor {
            return Some((field.low, field.width));
        }
        let start = self.tail.iter().find_map(|section| match section {
            Section::Vendor { offset, .. } => Some(extract_length(descriptor, *offset)),
            Section::SerialData { .. } => Some(self.length),
            _ => None,
        });
        start.map(|start| (bits(start), field.width))
    }
}

fn read_text(bytes: &[u8]) -> Option<Characters<'_>> {
    let (_, text) = bytes.split_last()?;
    (!text.contains(&0)).then(|| Characters::plain(text))
}
