// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the root of persistent memory: structures, scrubbing, repairs and translations.

use acpi::bytecode::assembly::Buffer;
use acpi::device::Device;
use acpi::device::storage::health::{Acknowledgment, FailureKind, Reply};
use acpi::device::storage::scrubbing::{
    AddressTranslation, AnnouncedEvents, DamagedPlace, ErrorInjection, ErrorInjectionCapabilities,
    ErrorOptions, FindingFlags, InjectedErrorTraits, InjectedErrors, MemoryKinds, ModulePlace,
    PersistentRoot, PersistentRootNotification, RepairedExtent, ScrubbingCapabilities,
    ScrubbingEstimate, ScrubbingFindings, ScrubbingOptions, ScrubbingProgress, ScrubbingReport,
    ScrubbingRequest, TranslationFlags,
};
use acpi::foundation::list::List;
use acpi::table::memory::persistent::{ModuleHandle, PersistenceCapabilities, PersistentStructure};
use acpi::table::memory::scrubbing::AddressExtent;

use crate::{
    Laboratory, answers, codes, declares, encode, locate, name, positions, recorded, recording,
    wire,
};

const EXTENT: AddressExtent = AddressExtent {
    address: 0x0001_0000_0000,
    length: 0x4000,
};

const MODULE: ModuleHandle = ModuleHandle {
    module: 1,
    channel: 2,
    controller: 3,
    socket: 4,
    node: 5,
};

const PERSISTENT: MemoryKinds = MemoryKinds {
    volatile: false,
    persistent: true,
};

const PLACES: [DamagedPlace; 2] = [
    DamagedPlace {
        module: MODULE,
        extent: AddressExtent {
            address: 0x0001_0000_1000,
            length: 0x100,
        },
    },
    DamagedPlace {
        module: MODULE,
        extent: AddressExtent {
            address: 0x0001_0000_2000,
            length: 0x200,
        },
    },
];

const FINDINGS: ScrubbingFindings<'_> = ScrubbingFindings {
    extent: EXTENT,
    remaining: AddressExtent {
        address: 0x0001_0000_3000,
        length: 0x1000,
    },
    memory: PERSISTENT,
    flags: FindingFlags {
        has_overflowed: true,
    },
    places: List::new(&PLACES),
};

fn call(function: u32, input: &[u8]) -> String {
    let identifier = [
        0xA4_u8, 0xE7, 0x10, 0x2F, 0x91, 0x9E, 0xE4, 0x11, 0x89, 0xD3, 0x12, 0x3B, 0x93, 0xF7,
        0x5C, 0xBA,
    ];
    let input = if input.is_empty() {
        String::new()
    } else {
        format!("Buffer({input:02X?})")
    };
    format!("Buffer({identifier:02X?}), 0x1, {function:#X}, Package[{input}]")
}

fn findings() -> Vec<u8> {
    wire![
        92_u32,
        [0x0001_0000_0000_u64, 0x4000],
        [0x0001_0000_3000_u64, 0x1000],
        [2_u16, 1],
        2_u32,
        [0x0005_4321_u32, 0],
        [0x0001_0000_1000_u64, 0x100],
        [0x0005_4321_u32, 0],
        [0x0001_0000_2000_u64, 0x200],
    ]
}

macro_rules! exchanges {
    ($(
        $function:literal $method:ident($($argument:expr)?) [$($input:expr),*]
            => $answer:expr, $content:expr;
    )*) => {
        $({
            let answer: Vec<u8> = $answer;
            answers! {
                PersistentRoot, recording("_DSM", 4, Buffer(&answer)),
                $method($($argument)?) => Reply::Success($content),
            }
            let mut laboratory = Laboratory::with_device(&recording("_DSM", 4, Buffer(&answer)));
            let (mut machine, host) = laboratory.boot();
            let root = PersistentRoot::new(locate(&machine, "DEV0"));
            assert!(root.$method(&mut machine, host $(, $argument)?).is_ok());
            let input: [Vec<u8>; _] = [$(wire![$input]),*];
            let expected = call($function, &input.concat());
            assert_eq!(recorded(&machine), expected, "{}", stringify!($method));
            for kind in 1..=7_u16 {
                let refusal = wire![[kind, 0x1234]];
                answers! {
                    PersistentRoot, recording("_DSM", 4, Buffer(&refusal)),
                    $method($($argument)?) => Reply::Failure {
                        kind: FailureKind::from(kind),
                        detail: 0x1234,
                    },
                }
            }
        })*
    };
}

#[test]
fn every_function_has_its_exchange() {
    let request = ScrubbingRequest {
        extent: EXTENT,
        memory: PERSISTENT,
        options: ScrubbingOptions {
            may_delay_accesses: true,
            repeats_previous_report: false,
        },
    };
    let injection = ErrorInjection {
        extent: EXTENT,
        options: ErrorOptions {
            is_announced: true,
            overflows_report: false,
            survives_restart: true,
        },
    };
    let places = [
        ModulePlace {
            module: MODULE,
            address: 0x8000,
        },
        ModulePlace {
            module: ModuleHandle {
                module: 2,
                ..MODULE
            },
            address: 0x9000,
        },
    ];
    let bounds = [0x0001_0000_0000_u64, 0x4000];
    exchanges! {
        1 scrubbing_capabilities(EXTENT) [bounds]
            => wire![[0_u16, 3], 0x1000_u32, 0x100_u32, 2_u16, 0_u16],
            ScrubbingCapabilities {
                memory: MemoryKinds {
                    volatile: true,
                    persistent: true,
                },
                largest_report: 0x1000,
                clearing_unit: 0x100,
                announced: AnnouncedEvents {
                    unconsumed_errors: false,
                    stopped_scrubbing: true,
                },
            };
        2 start_scrubbing(request) [bounds, 2_u16, 1_u8, [0_u8; 5]]
            => wire![0_u32, 90_u32],
            ScrubbingEstimate { seconds: 90 };
        3 scrubbing_report() []
            => wire![[0_u16, 3], findings()],
            ScrubbingReport {
                progress: ScrubbingProgress::Stopped,
                findings: Some(FINDINGS),
            };
        4 clear_errors(EXTENT) [bounds]
            => wire![0_u32, 0_u32, 0x3000_u64],
            RepairedExtent { length: 0x3000 };
        5 translate(0x0001_0000_0040) [0x0001_0000_0040_u64]
            => wire![
                0_u32, 1_u32, 0x200_u64, 2_u32,
                [0x0005_4321_u32, 0], 0x8000_u64, [0x0005_4322_u32, 0], 0x9000_u64
            ],
            AddressTranslation {
                flags: TranslationFlags { is_mirrored: true },
                length: 0x200,
                places: List::new(&places),
            };
        7 inject_errors(injection) [bounds, 5_u8]
            => wire![0_u32],
            Acknowledgment {};
        8 withdraw_errors(EXTENT) [bounds]
            => wire![0_u32],
            Acknowledgment {};
        9 injected_errors() []
            => wire![0_u32, 1_u32, bounds],
            InjectedErrors {
                extents: List::new(&[EXTENT]),
            };
        10 injection_capabilities() []
            => wire![0_u32, 1_u32, 7_u8],
            ErrorInjectionCapabilities {
                traits: InjectedErrorTraits {
                    survive_restart: true,
                },
                options: ErrorOptions {
                    is_announced: true,
                    overflows_report: true,
                    survives_restart: true,
                },
            };
    }
}

#[test]
fn functions_can_be_counted_first() {
    let answer = Buffer(&[0b1011_1111, 0b111]);
    let mut laboratory = Laboratory::with_device(&recording("_DSM", 4, answer));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    let functions = device.functions(&mut machine, host, &PersistentRoot::INTERFACE);
    let functions = functions.unwrap().unwrap();
    let supported: Vec<_> = (0..64).filter(|index| functions.contains(*index)).collect();
    assert_eq!(supported, [0, 1, 2, 3, 4, 5, 7, 8, 9, 10]);
    assert_eq!(recorded(&machine), call(0, &[]));
}

#[test]
fn reports_may_have_nothing_to_tell() {
    for (code, progress) in [
        (0_u16, ScrubbingProgress::Complete),
        (1, ScrubbingProgress::Running),
        (2, ScrubbingProgress::NeverStarted),
    ] {
        let answer = wire![[0, code]];
        answers! {
            PersistentRoot, recording("_DSM", 4, Buffer(&answer)),
            scrubbing_report() => Reply::Success(ScrubbingReport { progress, findings: None }),
        }
    }
}

#[test]
fn sizes_of_reports_are_written_but_never_trusted() {
    for size in [0_u32, 44, 96, u32::MAX] {
        let mut answer = wire![[0_u16, 3], findings()];
        answer[4..8].copy_from_slice(&size.to_le_bytes());
        answers! {
            PersistentRoot, recording("_DSM", 4, Buffer(&answer)),
            scrubbing_report() => Reply::Success(ScrubbingReport {
                progress: ScrubbingProgress::Stopped,
                findings: Some(FINDINGS),
            }),
        }
    }
    assert_eq!(encode(&FINDINGS), findings());
}

#[test]
fn counts_beyond_the_answer_end_with_it() {
    let mut answer = wire![0_u32, u32::MAX, [1_u64, 2, 3, 4]];
    answer.truncate(36);
    let mut laboratory = Laboratory::with_device(&recording("_DSM", 4, Buffer(&answer)));
    let (mut machine, host) = laboratory.boot();
    let root = PersistentRoot::new(locate(&machine, "DEV0"));
    let answer = root.injected_errors(&mut machine, host);
    let Ok(Some(Reply::Success(InjectedErrors { extents }))) = answer else {
        panic!("{answer:?}");
    };
    let mut extents = extents.iter();
    let first = AddressExtent {
        address: 1,
        length: 2,
    };
    assert_eq!(extents.next(), Some(Ok(first)));
    assert!(extents.next().unwrap().is_err());
    assert!(extents.count() < 3);
}

#[test]
fn replies_can_be_declared() {
    declares! {
        Reply<ScrubbingReport<'_>>: Reply::Success(ScrubbingReport {
            progress: ScrubbingProgress::Complete,
            findings: Some(FINDINGS),
        }) => Buffer(&wire![0_u32, findings()]),
        Reply<InjectedErrors<'_>>: Reply::Failure {
            kind: FailureKind::Unsupported,
            detail: 7,
        } => Buffer(&[1, 0, 7, 0]),
        Reply<Acknowledgment>: Reply::Success(Acknowledgment {}) => Buffer(&[0; 4]),
    }
}

#[test]
fn structures_can_change_at_run_time() {
    let structures = [PersistentStructure::Capabilities(
        PersistenceCapabilities::default(),
    )];
    let bytes = encode(&List::new(&structures));
    answers! {
        PersistentRoot, name("_FIT", Buffer(&bytes)),
        structures() => List::new(&structures),
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        PersistentRootNotification: u64 {
            StructureChange = 0x80,
            UncorrectableError = 0x81,
            ScrubbingStopped = 0x82,
        }
        ScrubbingProgress: u16 {
            Complete = 0,
            Running = 1,
            NeverStarted = 2,
            Stopped = 3,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        MemoryKinds {
            volatile = 0,
            persistent = 1,
        }
        AnnouncedEvents {
            unconsumed_errors = 0,
            stopped_scrubbing = 1,
        }
        ScrubbingOptions {
            may_delay_accesses = 0,
            repeats_previous_report = 1,
        }
        FindingFlags {
            has_overflowed = 0,
        }
        TranslationFlags {
            is_mirrored = 0,
        }
        ErrorOptions {
            is_announced = 0,
            overflows_report = 1,
            survives_restart = 2,
        }
        InjectedErrorTraits {
            survive_restart = 0,
        }
    }
}
