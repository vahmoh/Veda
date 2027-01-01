// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of localities: inherited domains, distances both ways and late memory attributes.

use acpi::Error;
use acpi::bytecode::assembly::Buffer;
use acpi::device::Device;
use acpi::device::configuration::locality::LocalityDistances;
use acpi::foundation::list::List;
use acpi::machine::object::Object;
use acpi::machine::shape::Shape;

use crate::{Laboratory, answers, declares, device, locate, name};

#[test]
fn localities_have_distances() {
    let distances = LocalityDistances {
        outward: &[10, 20],
        inward: &[10, 21],
    };
    answers! {
        Device,
        (
            name("_PXM", 1_u8),
            name("_SLI", Buffer(&[10, 20, 10, 21])),
            name("_HMA", Buffer(&[])),
            name("_CCA", 1_u8),
        ),
        proximity_domain() => 1,
        locality_distances() => distances,
        memory_attributes() => List::default(),
        is_cache_coherent() => true,
    }
    declares! {
        LocalityDistances<'_>: distances,
        LocalityDistances<'_>: LocalityDistances::default(),
    }
}

#[test]
fn both_directions_have_the_same_length() {
    let odd = Object::Buffer(&[1, 2, 3]).read::<LocalityDistances<'_>>();
    assert_eq!(odd, Err(Error::UnexpectedType));
    let uneven = LocalityDistances {
        outward: &[1],
        inward: &[],
    };
    let mut writer = acpi::foundation::writer::Writer::measuring();
    assert_eq!(uneven.declare(&mut writer), Err(Error::ValueOutOfRange));
}

#[test]
fn children_live_where_their_parents_live() {
    let inner = device("DEV2", device("DEV3", ()));
    let mut laboratory = Laboratory::new(device("DEV0", (name("_PXM", 7_u8), inner)));
    let (mut machine, host) = laboratory.boot();
    let innermost = Device::new(locate(&machine, "DEV0.DEV2.DEV3"));
    assert_eq!(innermost.proximity_domain(&mut machine, host), Ok(Some(7)));
    assert_eq!(innermost.is_cache_coherent(&mut machine, host), Ok(None));
}
