// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of thermal relations: influences between devices and the levels of active cooling.

use acpi::bytecode::assembly::Package;
use acpi::device::thermal::relation::{
    ACTIVE_LEVELS, ActiveRelation, ActiveRelations, ThermalRelation,
};
use acpi::device::thermal::zone::ThermalZone;
use acpi::machine::sequence::Sequence;
use acpi::machine::shape::Named;

use crate::{answers, assemble, name, path};

const fn passive(device: Named<'_>) -> ThermalRelation<'_> {
    ThermalRelation {
        source: device,
        target: device,
        influence: 1_000,
        sampling_tenths_of_seconds: 50,
    }
}

const fn active(device: Named<'_>) -> ActiveRelation<'_> {
    let mut level_percents = [None; ACTIVE_LEVELS];
    level_percents[0] = Some(100);
    level_percents[9] = Some(10);
    ActiveRelation {
        source: device,
        target: device,
        weight_percent: 80,
        level_percents,
    }
}

#[test]
fn relations_are_written_whole() {
    let path = path("\\DEV1");
    let device = Named::Path(path);
    let relation = (path, path, 1_000_u16, 50_u8, [0_u8; 4]);
    assert_eq!(assemble(passive(device)), assemble(Package(relation)));
    let relations = [active(device)];
    let relations = ActiveRelations {
        relations: Sequence::new(&relations),
    };
    let levels = ([100_u32], [u32::MAX; 8], [10_u32]);
    let written = Package((0_u8, Package((path, path, 80_u8, levels))));
    assert_eq!(assemble(relations), assemble(written));
}

#[test]
fn devices_heat_each_other() {
    let path = Named::Path(path("\\DEV1"));
    answers! {
        ThermalZone,
        (
            name("_TRT", Package((passive(path), passive(path)))),
            name("_ART", Package((0_u8, active(path)))),
        ),
        |device|
        relations() => Sequence::new(&[passive(device), passive(device)]),
        active_relations() => ActiveRelations {
            relations: Sequence::new(&[active(device)]),
        },
    }
}
