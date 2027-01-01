// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of persistent memory health: replies, refusals, states and rehearsed failures.

use acpi::bytecode::assembly::Buffer;
use acpi::device::storage::health::{
    Acknowledgment, FailureKind, HealthAttributes, HealthFlags, HealthInjection, HealthValidity,
    InjectionCapabilities, InjectionRequest, ModuleHealth, ModuleStartup,
    PersistentModuleNotification, Reply, StartupValidity,
};
use acpi::device::storage::label::PersistentModule;
use acpi::foundation::error::Error;

use crate::{answers, assert_encoding, codes, declares, name, positions, recording, refuse, wire};

const FLAGS: HealthFlags = HealthFlags {
    needs_maintenance: true,
    has_degraded_performance: false,
    loses_writes_at_power_loss: false,
    loses_writes_at_shutdown: true,
    loses_writes_soon: false,
    loses_data_at_power_loss: true,
    loses_data_at_shutdown: false,
    loses_data_soon: false,
};

const HEALTH: ModuleHealth = ModuleHealth {
    validity: HealthValidity {
        has_flags: true,
        has_attributes: true,
    },
    flags: FLAGS,
    attributes: HealthAttributes { is_permanent: true },
};

const STARTUP: ModuleStartup = ModuleStartup {
    validity: StartupValidity {
        has_loss_count: true,
    },
    data_loss_count: 3,
};

const CAPABILITIES: InjectionCapabilities = InjectionCapabilities {
    flags: FLAGS,
    attributes: HealthAttributes {
        is_permanent: false,
    },
};

const INJECTION: HealthInjection = HealthInjection {
    request: InjectionRequest::Inject,
    flags: FLAGS,
    attributes: HealthAttributes { is_permanent: true },
};

#[test]
fn modules_report_their_health() {
    let health = wire![0_u16, 0_u16, 3_u16, 0x0001_0201_u32, 1_u32, [0_u8; 50]];
    let startup = wire![0_u16, 0_u16, 1_u16, 3_u32, [0_u8; 54]];
    let capabilities = wire![0_u16, 0_u16, 0x0001_0201_u32, 0_u32, [0_u8; 52]];
    assert_eq!(
        (health.len(), startup.len(), capabilities.len()),
        (64, 64, 64)
    );
    answers! {
        PersistentModule,
        (
            name("_NCH", Buffer(&health)),
            name("_NBS", Buffer(&startup)),
            name("_NIC", Buffer(&capabilities)),
            name("_NIG", Buffer(&health)),
        ),
        health() => Reply::Success(HEALTH),
        startup() => Reply::Success(STARTUP),
        injection_capabilities() => Reply::Success(CAPABILITIES),
        injected_health() => Reply::Success(HEALTH),
    }
    declares! {
        Reply<ModuleHealth>: Reply::Success(HEALTH) => Buffer(&health),
        Reply<ModuleStartup>: Reply::Success(STARTUP) => Buffer(&startup),
        Reply<InjectionCapabilities>: Reply::Success(CAPABILITIES) => Buffer(&capabilities),
    }
}

#[test]
fn refusals_need_only_four_bytes() {
    for kind in 1..=7_u16 {
        let refusal = wire![kind, 0x0203_u16];
        let failure = FailureKind::from(kind);
        for length in [4, 64] {
            let mut answer = refusal.clone();
            answer.resize(length, 0xFF);
            let answer = Buffer(&answer);
            answers! {
                PersistentModule,
                (
                    name("_NCH", answer),
                    name("_NBS", answer),
                    name("_NIC", answer),
                    name("_NIG", answer),
                ),
                health() => Reply::Failure { kind: failure, detail: 0x0203 },
                startup() => Reply::Failure { kind: failure, detail: 0x0203 },
                injection_capabilities() => Reply::Failure { kind: failure, detail: 0x0203 },
                injected_health() => Reply::Failure { kind: failure, detail: 0x0203 },
            }
        }
        answers! {
            PersistentModule, name("_NCH", 0x0203_0000_u32 | u32::from(kind)),
            health() => Reply::Failure { kind: failure, detail: 0x0203 },
        }
        declares! {
            Reply<ModuleHealth>: Reply::Failure {
                kind: failure,
                detail: 0x0203,
            } => Buffer(&refusal),
        }
    }
}

#[test]
fn successes_need_their_content() {
    for length in [0, 1, 2, 3, 4, 6, 13] {
        let answer = vec![0; length];
        let mut laboratory = crate::Laboratory::with_device(&name("_NCH", Buffer(&answer)));
        let (mut machine, host) = laboratory.boot();
        let module = PersistentModule::new(crate::locate(&machine, "DEV0"));
        let answer = module.health(&mut machine, host);
        assert!(
            matches!(answer, Err(Error::UnexpectedEnd { .. })),
            "{answer:?}"
        );
    }
    let nothing: Reply<Acknowledgment> = Reply::Failure {
        kind: FailureKind::Unknown(0),
        detail: 0,
    };
    assert_eq!(refuse(&nothing), Error::ValueOutOfRange);
}

#[test]
fn failures_can_be_simulated() {
    let bytes = wire![1_u8, [0_u8; 3], 0x0001_0201_u32, 1_u32, [0_u8; 52]];
    assert_encoding(&INJECTION, &bytes);
    let recorded = format!("Buffer({bytes:02X?})");
    let refusal = Reply::Failure {
        kind: FailureKind::InvalidArgument,
        detail: 1,
    };
    let outcomes = [
        ([0, 0, 0, 0], Reply::Success(Acknowledgment {})),
        ([2, 0, 1, 0], refusal),
    ];
    for (answer, outcome) in outcomes {
        let answer = Buffer(&answer);
        let mut laboratory = crate::Laboratory::with_device(&recording("_NIH", 1, answer));
        let (mut machine, host) = laboratory.boot();
        let module = PersistentModule::new(crate::locate(&machine, "DEV0"));
        let answer = module.inject(&mut machine, host, &INJECTION);
        assert_eq!(answer, Ok(Some(outcome)));
        assert_eq!(crate::recorded(&machine), recorded);
    }
    declares! {
        HealthInjection: INJECTION => Buffer(&bytes),
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        PersistentModuleNotification: u64 {
            HealthChange = 0x81,
        }
        FailureKind: u16 {
            Unsupported = 1,
            InvalidArgument = 2,
            HardwareError = 3,
            RetrySuggested = 4,
            UnknownError = 5,
            FunctionSpecific = 6,
        }
        InjectionRequest: u8 {
            Inject = 1,
            Clear = 2,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        HealthFlags {
            needs_maintenance = 0,
            has_degraded_performance = 1,
            loses_writes_at_power_loss = 8,
            loses_writes_at_shutdown = 9,
            loses_writes_soon = 10,
            loses_data_at_power_loss = 16,
            loses_data_at_shutdown = 17,
            loses_data_soon = 18,
        }
        HealthValidity {
            has_flags = 0,
            has_attributes = 1,
        }
    }
}
