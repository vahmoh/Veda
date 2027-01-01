// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of continuous performance: every revision, priorities and counter arithmetic.

use acpi::Error;
use acpi::device::Device;
use acpi::device::processor::continuous::{
    ContinuousPerformance, PerformanceCounters, ResourcePriority,
};
use acpi::device::processor::quantity::Quantity;
use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::foundation::writer::Writer;
use acpi::machine::object::Object;
use acpi::machine::sequence::Sequence;
use acpi::machine::shape::Shape;

use crate::{answers, declares, name};

const REGISTER: Quantity = Quantity::Register(GenericAddress {
    space: AddressSpace::FixedHardware,
    width: 32,
    offset: 0,
    access: AccessSize::Undefined,
    address: 0x771,
});

fn performance(revision: u8) -> ContinuousPerformance<'static> {
    ContinuousPerformance {
        revision,
        highest_performance: Quantity::Number(255),
        nominal_performance: Quantity::Number(100),
        lowest_efficient_performance: Quantity::Number(40),
        lowest_performance: Quantity::Number(1),
        desired_performance: REGISTER,
        delivered_counter: REGISTER,
        limited_performance: REGISTER,
        ..ContinuousPerformance::default()
    }
}

#[test]
fn every_revision_has_its_own_length() {
    let priority = ResourcePriority {
        resources: Sequence::new(&[1, 2]),
        enable_value: Quantity::Number(1),
        enable: REGISTER,
        priority_count: Quantity::Number(8),
        priority: REGISTER,
    };
    let priorities = [priority];
    let latest = ContinuousPerformance {
        reference_performance: Quantity::Number(90),
        nominal_megahertz: Quantity::Number(3_000),
        system_nominal_performance: Quantity::Number(7),
        priorities: Sequence::new(&priorities),
        ..performance(4)
    };
    declares! {
        ContinuousPerformance<'_>: performance(1),
        ContinuousPerformance<'_>: performance(2),
        ContinuousPerformance<'_>: performance(3),
        ContinuousPerformance<'_>: latest,
        ResourcePriority<'_>: priority,
    }
    answers! {
        Device, name("_CPC", latest),
        continuous_performance() => latest,
    }
    assert_eq!(length(&performance(0)), Err(Error::ValueOutOfRange));
    assert_eq!(length(&performance(5)), Err(Error::ValueOutOfRange));
    assert_eq!(length(&performance(1)), Ok(Some(17)));
    assert_eq!(length(&performance(2)), Ok(Some(21)));
    assert_eq!(length(&performance(3)), Ok(Some(23)));
}

fn length(performance: &ContinuousPerformance<'_>) -> Result<Option<u8>, Error> {
    let mut memory = [0; 2048];
    let mut writer = Writer::new(&mut memory);
    performance.declare(&mut writer)?;
    Ok(writer.finish().get(3).copied())
}

#[test]
fn nothing_is_lost_in_an_earlier_revision() {
    let priorities = [ResourcePriority {
        resources: Sequence::default(),
        enable_value: Quantity::ABSENT,
        enable: Quantity::ABSENT,
        priority_count: Quantity::ABSENT,
        priority: Quantity::ABSENT,
    }];
    let change = |change: fn(&mut ContinuousPerformance<'_>)| {
        let mut performance = performance(0);
        change(&mut performance);
        performance
    };
    let earliest: [(u8, ContinuousPerformance<'_>); 4] = [
        (2, change(|it| it.autonomous_selection = REGISTER)),
        (3, change(|it| it.nominal_megahertz = Quantity::Number(0))),
        (4, change(|it| it.system_nominal_performance = REGISTER)),
        (
            4,
            ContinuousPerformance {
                priorities: Sequence::new(&priorities),
                ..performance(0)
            },
        ),
    ];
    for (first, performance) in earliest {
        for revision in 1..=4 {
            let performance = ContinuousPerformance {
                revision,
                ..performance
            };
            assert_eq!(
                length(&performance).is_ok(),
                revision >= first,
                "{performance:?}"
            );
        }
    }
}

#[test]
fn short_packages_leave_quantities_absent() {
    let elements = [4, 2, 200, 100].map(Object::from);
    let performance = Object::from(elements.as_slice()).read::<ContinuousPerformance<'_>>();
    let expected = ContinuousPerformance {
        revision: 2,
        highest_performance: Quantity::Number(200),
        nominal_performance: Quantity::Number(100),
        ..ContinuousPerformance::default()
    };
    assert_eq!(performance, Ok(expected));
    assert!(!expected.lowest_performance.is_present());
    assert!(expected.highest_performance.is_present());
    let mut elements = [5, 2, 200, 100, 7].map(Object::from);
    elements[3] = Object::Uninitialized;
    let performance = Object::from(elements.as_slice()).read::<ContinuousPerformance<'_>>();
    let expected = ContinuousPerformance {
        nominal_performance: Quantity::ABSENT,
        lowest_efficient_performance: Quantity::Number(7),
        ..expected
    };
    assert_eq!(performance, Ok(expected));
}

#[test]
fn elements_mean_nothing_before_their_revision() {
    let mut elements: Vec<_> = (0..24_u64).map(Object::from).collect();
    for (revision, last) in [(1_u8, 16), (2, 20), (3, 22), (4, 23), (5, 23)] {
        elements[1] = Object::Integer(revision.into());
        let performance = Object::from(elements.as_slice()).read();
        let performance: ContinuousPerformance<'_> = performance.unwrap();
        for (position, quantity) in [
            (2, performance.highest_performance),
            (16, performance.enable),
            (17, performance.autonomous_selection),
            (20, performance.reference_performance),
            (21, performance.lowest_megahertz),
            (22, performance.nominal_megahertz),
            (23, performance.system_nominal_performance),
        ] {
            let number = (position <= last).then_some(Quantity::Number(position));
            assert_eq!(
                quantity,
                number.unwrap_or(Quantity::ABSENT),
                "{revision} {position}"
            );
        }
    }
}

#[test]
fn counters_measure_delivered_performance() {
    let counters = |reference, delivered| PerformanceCounters {
        reference,
        delivered,
    };
    let earlier = counters(1_000, 2_000);
    assert_eq!(
        counters(2_000, 3_500).performance_since(&earlier, 100),
        Some(150)
    );
    assert_eq!(earlier.performance_since(&earlier, 100), None);
    let wrapped = counters(0xFFFF_FFFF, 0xFFFF_FF00);
    assert_eq!(
        counters(99, 0x0A).performance_since(&wrapped, 100),
        Some(266)
    );
    let wide = counters(u64::MAX, u64::MAX);
    assert_eq!(counters(9, 19).performance_since(&wide, 100), Some(200));
    let large = counters(1 << 33, 3 << 33);
    assert_eq!(large.performance_since(&counters(0, 0), 100), Some(300));
    let extreme = counters(1, u64::MAX);
    assert_eq!(extreme.performance_since(&counters(0, 0), u64::MAX), None);
}
